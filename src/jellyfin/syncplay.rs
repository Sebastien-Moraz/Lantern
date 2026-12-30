//! SyncPlay (watching together): the requests sent about the group, the server's clock,
//! and the decisions that keep a player with its group. Nothing here touches the player:
//! see `player/syncplay.rs`.
//!
//! The server leads: a pause or a seek asked here is only sent to it, and applied when the
//! command comes back, as on the other players of the group. Its commands name a moment of
//! its own clock, which is measured (`Link`).
//!
//! What the members see of each other (who paused, reactions) is the matter of `Feed`. Names
//! and reactions go through the server's optional Lantern plugin (`SocialLink`): without it,
//! the news of the group are told without a name.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Client, SyncPlayAction, SyncPlayCommand, TICKS_PER_SEC, UtcTime};

pub fn to_ticks(secs: f64) -> i64 {
    (secs.max(0.) * TICKS_PER_SEC).round() as i64
}

/// Jellyfin writes the same identifier with or without dashes.
pub fn same_id(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.replace('-', "").to_ascii_lowercase();
    plain(a) == plain(b)
}

// ------------------------------------------------------------ requests

/// The requests of a group are sent one after the other: a stalled one must not hold the next
/// ones for as long as an ordinary request may take.
pub(super) const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
/// The same for a measure of the clock, which can be done again later.
pub(super) const CLOCK_TIMEOUT: Duration = Duration::from_secs(6);

/// State of this player, for `Ready` and `Buffering`.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// Moment of the measure (UTC, clock of the server).
    pub when: String,
    pub position_ticks: i64,
    pub is_playing: bool,
    pub playlist_item_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    New {
        name: String,
    },
    Join {
        group_id: String,
    },
    Leave,
    SetNewQueue {
        item_id: String,
        start_ticks: i64,
    },
    Pause,
    Unpause,
    Seek {
        ticks: i64,
    },
    Stop,
    Ready(Report),
    Buffering(Report),
    /// The group no longer waits for this player (it does not follow), or does again.
    SetIgnoreWait(bool),
    /// Travel time to the server, in ms.
    Ping(u64),
}

impl Request {
    pub fn path(&self) -> &'static str {
        match self {
            Request::New { .. } => "/SyncPlay/New",
            Request::Join { .. } => "/SyncPlay/Join",
            Request::Leave => "/SyncPlay/Leave",
            Request::SetNewQueue { .. } => "/SyncPlay/SetNewQueue",
            Request::Pause => "/SyncPlay/Pause",
            Request::Unpause => "/SyncPlay/Unpause",
            Request::Seek { .. } => "/SyncPlay/Seek",
            Request::Stop => "/SyncPlay/Stop",
            Request::Ready(_) => "/SyncPlay/Ready",
            Request::Buffering(_) => "/SyncPlay/Buffering",
            Request::SetIgnoreWait(_) => "/SyncPlay/SetIgnoreWait",
            Request::Ping(_) => "/SyncPlay/Ping",
        }
    }

    pub fn body(&self) -> Option<Value> {
        Some(match self {
            Request::New { name } => json!({ "GroupName": name }),
            Request::Join { group_id } => json!({ "GroupId": group_id }),
            Request::SetNewQueue { item_id, start_ticks } => json!({
                "PlayingQueue": [item_id],
                "PlayingItemPosition": 0,
                "StartPositionTicks": start_ticks,
            }),
            Request::Seek { ticks } => json!({ "PositionTicks": ticks }),
            Request::Ready(r) | Request::Buffering(r) => json!({
                "When": r.when,
                "PositionTicks": r.position_ticks,
                "IsPlaying": r.is_playing,
                "PlaylistItemId": r.playlist_item_id,
            }),
            Request::SetIgnoreWait(ignore) => json!({ "IgnoreWait": ignore }),
            Request::Ping(ms) => json!({ "Ping": ms }),
            Request::Leave | Request::Pause | Request::Unpause | Request::Stop => return None,
        })
    }
}

// ------------------------------------------------------------ clock

/// "2026-01-02T03:04:05.678Z" → milliseconds since 1970. The server writes up to seven
/// decimals; without an offset the time is taken as UTC.
pub fn parse_utc(text: &str) -> Option<i64> {
    let (date, time) = text.trim().split_once('T')?;
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (year, month, day) = (d.next()??, d.next()??, d.next()??);
    let (time, offset_min) = match time.find(['Z', '+', '-']) {
        None => (time, 0),
        Some(i) => {
            let (time, zone) = time.split_at(i);
            let digits = zone.get(1..)?;
            let two = |s: &str| {
                let number = s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
                if number { s.parse::<i64>().ok() } else { None }
            };
            // "Z", "+02:00", "+0200" or "+02"
            let minutes = match (zone.starts_with('Z'), digits.split_once(':')) {
                (true, _) if digits.is_empty() => 0,
                (true, _) => return None,
                (false, Some((h, m))) => two(h)? * 60 + two(m)?,
                (false, None) if digits.len() == 2 => two(digits)? * 60,
                (false, None) => two(digits.get(..2)?)? * 60 + two(digits.get(2..)?)?,
            };
            (time, if zone.starts_with('-') { -minutes } else { minutes })
        }
    };
    let mut t = time.splitn(3, ':');
    let (hour, minute) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let seconds = t.next()?.parse::<f64>().ok()?;
    // (`parse` also reads "NaN" and "inf")
    let date = (0..=9999).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day);
    let time = (0..24).contains(&hour) && (0..60).contains(&minute);
    let seconds_valid = seconds.is_finite() && (0.0..60.0).contains(&seconds);
    if !date || !time || !seconds_valid {
        return None;
    }
    // days since 1970 (years counted from March: the leap day comes last)
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let of_era = y.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    Some((days * 1440 + hour * 60 + minute - offset_min) * 60_000 + (seconds * 1000.).round() as i64)
}

/// The reverse of `parse_utc`.
pub fn format_utc(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * of_year + 2) / 153;
    let day = of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let (h, min, s, milli) = (rest / 3_600_000, rest / 60_000 % 60, rest / 1000 % 60, rest % 1000);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{min:02}:{s:02}.{milli:03}Z")
}

/// One measure of the server's clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClockSample {
    /// Server's clock minus this computer's, in ms.
    pub offset: i64,
    /// Time spent on the network, both ways, in ms: the shorter, the more reliable the offset.
    pub delay: i64,
}

/// From the request's departure and the answer's arrival (this computer's clock, in ms).
pub fn clock_sample(sent: i64, received: i64, server: &UtcTime) -> Option<ClockSample> {
    let (arrived, left) = (parse_utc(&server.request_reception_time)?, parse_utc(&server.response_transmission_time)?);
    Some(ClockSample {
        offset: ((arrived - sent) + (left - received)) / 2,
        delay: ((received - sent) - (left - arrived)).max(0),
    })
}

/// Asks the server for its time. `twice`: the connection may have been closed since the last
/// measure, and opening it again (TCP, TLS) would count as travel time, one way only, which
/// shifts the offset; the second request finds it open.
fn measure(client: &Client, twice: bool) -> Option<ClockSample> {
    let once = || {
        let sent = local_ms();
        let answer = client.utc_time().ok()?;
        clock_sample(sent, local_ms(), &answer)
    };
    let first = once()?;
    let second = if twice { once() } else { None };
    Some(second.filter(|s| s.delay < first.delay).unwrap_or(first))
}

fn local_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64
}

// ------------------------------------------------------------ decisions

/// When and where to apply a command of the group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    /// Time left before the moment of the command (zero if it has passed).
    pub delay: Duration,
    /// Position to be at once `delay` has passed, in seconds.
    pub position: Option<f64>,
}

/// Furthest moment a command may name, in ms. The server takes the slowest member into account:
/// a few seconds on a poor connection. Beyond, the clocks disagree.
const MAX_LEAD: i64 = 15_000;

/// `now`: the server's clock, in ms. A playback that started a moment ago (late message) is
/// caught up with; a pause or a seek has one position, whatever the delay.
pub fn plan(command: &SyncPlayCommand, now: i64) -> Plan {
    let ahead = parse_utc(&command.when).unwrap_or(now) - now;
    let mut position = command.position_ticks.map(|t| t as f64 / TICKS_PER_SEC);
    if command.command == SyncPlayAction::Unpause && ahead < 0 {
        position = position.map(|p| p - ahead as f64 / 1000.);
    }
    // (too far ahead: better now than never)
    let delay = if (0..=MAX_LEAD).contains(&ahead) { ahead as u64 } else { 0 };
    Plan { delay: Duration::from_millis(delay), position }
}

/// Position of a group playing since `at` (server's clock, ms), in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timeline {
    pub position: f64,
    pub at: i64,
}

impl Timeline {
    pub fn position_at(&self, now: i64) -> f64 {
        self.position + (now - self.at).max(0) as f64 / 1000.
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Correction {
    /// Playback speed that brings the player back to its group without a jump (1: with it).
    Speed(f64),
    Seek,
}

/// Drift left alone on a nearby server, in seconds.
pub const DEADBAND: f64 = 0.12;

/// Drift left alone when an exchange with the server takes `rtt` ms. The two ways may not take
/// the same time, which the clock's measure cannot see: it is wrong by up to half of `rtt`, and
/// a drift within that error is not to be corrected.
pub fn deadband(rtt: i64) -> f64 {
    (0.10 + rtt.max(0) as f64 / 1000. * 0.5).clamp(DEADBAND, 0.35)
}

/// What keeps the player with its group; `drift`: seconds it is behind (negative: ahead).
/// `speed`: the current one, so that a correction goes on until the drift is gone.
/// `deadband`: see the function; what ends a correction follows it.
pub fn correction(drift: f64, speed: f64, deadband: f64) -> Correction {
    let correcting = (speed - 1.).abs() > 1e-3;
    if drift.abs() > 2. {
        return Correction::Seek;
    }
    let drift = drift / (deadband / DEADBAND);
    if drift.abs() > if correcting { 0.03 } else { DEADBAND } {
        // (5 % is not heard: the pitch is kept)
        Correction::Speed(1. + (drift / 4.).clamp(-0.05, 0.05))
    } else {
        Correction::Speed(1.)
    }
}

/// Tells a pause of the user, made out of the interface's sight (media keys, desktop's
/// menu), from the one a command of the group has just caused: only the first is to be sent
/// to the group, the second would come back forever.
#[derive(Debug, Default)]
pub struct EchoGuard {
    expected: bool,
    /// The change was asked of mpv and is not seen yet.
    settling: Option<Instant>,
}

impl EchoGuard {
    const SETTLE: Duration = Duration::from_millis(1500);

    /// mpv has just been told to pause (or go on) for the group.
    pub fn expect(&mut self, paused: bool, now: Instant) {
        self.expected = paused;
        self.settling = Some(now + Self::SETTLE);
    }

    /// What mpv does now; the new state if it is the user's doing.
    pub fn observe(&mut self, paused: bool, now: Instant) -> Option<bool> {
        if paused == self.expected {
            self.settling = None;
            return None;
        }
        if self.settling.is_some_and(|until| now < until) {
            return None;
        }
        self.settling = None;
        self.expected = paused;
        Some(paused)
    }
}

// ------------------------------------------------------------ link with the server

/// Sends the requests about the group in their order, from a thread of its own, which
/// also measures the server's clock. Dropped: what is waiting is sent, then it stops.
pub struct Link {
    requests: Sender<Request>,
    errors: Receiver<(Request, String)>,
    offset: Arc<AtomicI64>,
    /// Travel time to the server and back, in ms (0: not measured yet).
    rtt: Arc<AtomicI64>,
}

/// The clock is measured several times in a row at first, then now and then.
const FIRST_SAMPLES: usize = 4;
const SAMPLE_EVERY: Duration = Duration::from_secs(60);

impl Link {
    pub fn new(client: Client) -> Link {
        let (requests, waiting) = channel::<Request>();
        let (failed, errors) = channel();
        let offset = Arc::new(AtomicI64::new(0));
        let rtt = Arc::new(AtomicI64::new(0));
        let shared = (offset.clone(), rtt.clone());
        let _ = std::thread::Builder::new().name("syncplay".into()).spawn(move || {
            let mut samples: Vec<ClockSample> = Vec::new();
            let mut next = Instant::now();
            loop {
                match waiting.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok(request) => {
                        if let Err(e) = client.sync_play(&request) {
                            let _ = failed.send((request, e));
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                let sample = measure(&client, samples.len() == FIRST_SAMPLES);
                next = Instant::now()
                    + if samples.len() + 1 < FIRST_SAMPLES { Duration::from_millis(50) } else { SAMPLE_EVERY };
                let Some(sample) = sample else {
                    next = Instant::now() + Duration::from_secs(5);
                    continue;
                };
                if samples.len() == FIRST_SAMPLES {
                    samples.remove(0);
                }
                samples.push(sample);
                let best = samples.iter().min_by_key(|s| s.delay).copied().unwrap_or(sample);
                shared.0.store(best.offset, Ordering::Relaxed);
                shared.1.store(best.delay, Ordering::Relaxed);
                if samples.len() == FIRST_SAMPLES {
                    // (how far ahead the server gives its commands depends on it)
                    let _ = client.sync_play(&Request::Ping((best.delay / 2) as u64));
                }
            }
        });
        Link { requests, errors, offset, rtt }
    }

    pub fn send(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    /// Requests that failed since the last call.
    pub fn take_errors(&self) -> Vec<(Request, String)> {
        self.errors.try_iter().collect()
    }

    /// The server's clock, in ms since 1970.
    pub fn now(&self) -> i64 {
        local_ms() + self.offset.load(Ordering::Relaxed)
    }

    /// Drift left alone, given the distance to the server.
    pub fn deadband(&self) -> f64 {
        deadband(self.rtt.load(Ordering::Relaxed))
    }
}

// ------------------------------------------------------------ members of the group

/// Start of the text messages the Lantern plugin sends to the players of a group.
const SOCIAL_PREFIX: &str = "lantern:syncplay:";

/// The reactions offered, the only ones shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reaction {
    Laugh,
    Wow,
    Heart,
    Fire,
}

impl Reaction {
    pub const ALL: [Reaction; 4] = [Reaction::Laugh, Reaction::Wow, Reaction::Heart, Reaction::Fire];

    pub fn emoji(self) -> &'static str {
        match self {
            Reaction::Laugh => "😂",
            Reaction::Wow => "😮",
            Reaction::Heart => "❤️",
            Reaction::Fire => "🔥",
        }
    }

    /// (the heart may come without its variation selector)
    fn from_emoji(text: &str) -> Option<Reaction> {
        let plain = |s: &str| s.replace('\u{FE0F}', "");
        Self::ALL.into_iter().find(|r| plain(r.emoji()) == plain(text))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SocialKind {
    Reaction,
    Pause,
    Unpause,
    Seek,
}

/// What a member of the group has just done, told by the plugin.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPlaySocialEvent {
    pub group_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub user_name: String,
    pub kind: SocialKind,
    #[serde(default)]
    pub emoji: Option<String>,
    #[serde(default)]
    pub position_ticks: Option<i64>,
}

impl SyncPlaySocialEvent {
    /// From the text of a `SendString` command; `None` if it is not one of the plugin's.
    pub fn parse(text: &str) -> Option<Self> {
        serde_json::from_str(text.strip_prefix(SOCIAL_PREFIX)?).ok()
    }
}

/// The same, sent by this player.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SocialRequest {
    pub group_id: String,
    pub kind: SocialKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emoji: Option<&'static str>,
    pub position_ticks: i64,
}

impl Client {
    /// Tells the plugin what this player's user did (404 without the plugin).
    fn sync_play_event(&self, event: &SocialRequest) -> super::Result<()> {
        self.post("/Lantern/SyncPlay/Event", Some(&json!(event)))
    }
}

/// Sends the events in their order, from a thread of its own: a plugin slow to answer must
/// not hold the requests of `Link`. Failures are ignored, the plugin being optional.
pub struct SocialLink(Sender<SocialRequest>);

impl SocialLink {
    pub fn new(client: Client) -> SocialLink {
        let (events, waiting) = channel::<SocialRequest>();
        let _ = std::thread::Builder::new().name("syncplay-social".into()).spawn(move || {
            for event in waiting {
                let _ = client.sync_play_event(&event);
            }
        });
        SocialLink(events)
    }

    pub fn send(&self, event: SocialRequest) {
        let _ = self.0.send(event);
    }
}

/// News of the group, shown for a moment. `by`: who did it, if known.
#[derive(Debug, Clone, PartialEq)]
pub enum Notice {
    Joined(String),
    Left(String),
    Waiting,
    Paused { by: Option<String> },
    Resumed { by: Option<String> },
    Sought { by: Option<String>, ticks: i64 },
}

impl Notice {
    /// For a command: its kind, who did it, where to.
    fn command(&mut self) -> Option<(SocialKind, &mut Option<String>, Option<i64>)> {
        match self {
            Notice::Paused { by } => Some((SocialKind::Pause, by, None)),
            Notice::Resumed { by } => Some((SocialKind::Unpause, by, None)),
            Notice::Sought { by, ticks } => Some((SocialKind::Seek, by, Some(*ticks))),
            Notice::Joined(_) | Notice::Left(_) | Notice::Waiting => None,
        }
    }
}

/// Something shown until its time is over.
#[derive(Debug, Clone, PartialEq)]
pub struct Fading<T> {
    /// Never used twice: identifies its animations.
    pub id: u64,
    pub value: T,
    until: Instant,
    /// Fading out.
    pub leaving: bool,
}

/// What the members of the group see of each other: news and reactions.
#[derive(Debug, Default)]
pub struct Feed {
    pub notices: Vec<Fading<Notice>>,
    /// With the name of the sender.
    pub reactions: Vec<Fading<(Reaction, String)>>,
    last_id: u64,
    /// Names received before the command they are about.
    authors: Vec<(SyncPlaySocialEvent, Instant)>,
    /// Does the group play? A seek changes nothing to it, although the server then has
    /// everyone pause and resume.
    playing: Option<bool>,
    last_seek: Option<(i64, Instant)>,
    /// Reactions sent from here: the plugin may send them back.
    sent: Vec<(Reaction, Instant)>,
}

impl Feed {
    /// Time a news or a reaction stays, fading out included.
    pub const SHOWN: Duration = Duration::from_secs(3);
    pub const FADE: Duration = Duration::from_millis(400);
    /// Longest time between a command and the name of who asked for it, in either order.
    const AUTHOR_WINDOW: Duration = Duration::from_millis(1500);
    const REACT_EVERY: Duration = Duration::from_secs(1);
    const ECHO_WINDOW: Duration = Duration::from_secs(5);
    /// The server repeats a seek to a player that is not there yet.
    const SEEK_REPEATED: Duration = Duration::from_secs(10);
    const MAX_NOTICES: usize = 4;
    const MAX_REACTIONS: usize = 5;

    fn show<T>(list: &mut Vec<Fading<T>>, max: usize, last_id: &mut u64, value: T, now: Instant) {
        *last_id += 1;
        list.push(Fading { id: *last_id, value, until: now + Self::SHOWN, leaving: false });
        let extra = list.len().saturating_sub(max);
        list.drain(..extra);
    }

    pub fn notice(&mut self, notice: Notice, now: Instant) {
        Self::show(&mut self.notices, Self::MAX_NOTICES, &mut self.last_id, notice, now);
    }

    /// The group waits for somebody, or no longer does.
    pub fn waiting(&mut self, waiting: bool, now: Instant) {
        if waiting {
            self.notices.retain(|n| n.value != Notice::Waiting);
            return self.notice(Notice::Waiting, now);
        }
        for n in self.notices.iter_mut().filter(|n| n.value == Notice::Waiting) {
            n.until = n.until.min(now + Self::FADE);
        }
    }

    /// Another title is starting.
    pub fn restarted(&mut self) {
        self.playing = None;
        self.last_seek = None;
    }

    /// Is `event` about a command of this kind, leading there?
    fn matches(event: &SyncPlaySocialEvent, kind: SocialKind, ticks: Option<i64>) -> bool {
        let near = match (event.position_ticks, ticks) {
            (Some(a), Some(b)) => a.abs_diff(b) <= TICKS_PER_SEC as u64,
            _ => true,
        };
        event.kind == kind && near
    }

    /// A command of the group arrived. One that only repeats what the group does already is
    /// not shown, unless somebody has just asked for it.
    pub fn command(&mut self, action: SyncPlayAction, ticks: i64, now: Instant) {
        let (kind, sought) = match action {
            SyncPlayAction::Pause => (SocialKind::Pause, None),
            SyncPlayAction::Unpause => (SocialKind::Unpause, None),
            SyncPlayAction::Seek => (SocialKind::Seek, Some(ticks)),
            SyncPlayAction::Stop => return,
        };
        self.authors.retain(|(_, at)| now.saturating_duration_since(*at) <= Self::AUTHOR_WINDOW);
        let author = self.authors.iter().rposition(|(e, _)| Self::matches(e, kind, sought));
        let by = author.map(|i| self.authors.remove(i).0.user_name);
        let repeated = match action {
            SyncPlayAction::Seek => {
                let last = self.last_seek.replace((ticks, now));
                last.is_some_and(|(t, at)| t == ticks && now.saturating_duration_since(at) < Self::SEEK_REPEATED)
            }
            _ => {
                let playing = action == SyncPlayAction::Unpause;
                self.playing.replace(playing) == Some(playing)
            }
        };
        if repeated && by.is_none() {
            return;
        }
        // (seeking step by step: only the last position)
        self.notices.retain_mut(|n| n.value.command().is_none_or(|(k, ..)| k != kind));
        let notice = match action {
            SyncPlayAction::Pause => Notice::Paused { by },
            SyncPlayAction::Unpause => Notice::Resumed { by },
            _ => Notice::Sought { by, ticks },
        };
        self.notice(notice, now);
    }

    /// The plugin tells who asked for a command: completes the news if it is already shown.
    pub fn author(&mut self, event: &SyncPlaySocialEvent, now: Instant) {
        if event.kind == SocialKind::Reaction || event.user_name.is_empty() {
            return;
        }
        for n in self.notices.iter_mut().rev() {
            // (shown since `until - SHOWN`)
            let recent = n.until + Self::AUTHOR_WINDOW >= now + Self::SHOWN;
            if recent
                && let Some((kind, by, ticks)) = n.value.command()
                && by.is_none()
                && Self::matches(event, kind, ticks)
            {
                *by = Some(event.user_name.clone());
                return;
            }
        }
        self.authors.push((event.clone(), now));
    }

    /// Reaction of this player's user, shown at once. `false`: too soon after the last one.
    pub fn react(&mut self, reaction: Reaction, name: &str, now: Instant) -> bool {
        if self.sent.last().is_some_and(|(_, at)| now.saturating_duration_since(*at) < Self::REACT_EVERY) {
            return false;
        }
        self.sent.retain(|(_, at)| now.saturating_duration_since(*at) < Self::ECHO_WINDOW);
        self.sent.push((reaction, now));
        self.show_reaction(reaction, name, now);
        true
    }

    /// Reaction received; `me`: identifier of this player's user.
    pub fn reaction(&mut self, event: &SyncPlaySocialEvent, me: &str, now: Instant) {
        let Some(reaction) = event.emoji.as_deref().and_then(Reaction::from_emoji) else { return };
        if same_id(&event.user_id, me) {
            // sent from here, and already shown (another device of the same user is not)
            let echo = |(r, at): &(Reaction, Instant)| {
                *r == reaction && now.saturating_duration_since(*at) < Self::ECHO_WINDOW
            };
            if self.sent.iter().any(echo) {
                return;
            }
        }
        self.show_reaction(reaction, &event.user_name, now);
    }

    fn show_reaction(&mut self, reaction: Reaction, name: &str, now: Instant) {
        let value = (reaction, name.to_string());
        Self::show(&mut self.reactions, Self::MAX_REACTIONS, &mut self.last_id, value, now);
    }

    /// Removes what has been shown long enough; `true` if something changes on screen.
    pub fn tick(&mut self, now: Instant) -> bool {
        fn pass<T>(list: &mut Vec<Fading<T>>, now: Instant) -> bool {
            let before = list.len();
            list.retain(|f| now < f.until);
            let mut changed = list.len() != before;
            for f in list.iter_mut().filter(|f| !f.leaving && now + Feed::FADE >= f.until) {
                f.leaving = true;
                changed = true;
            }
            changed
        }
        pass(&mut self.notices, now) | pass(&mut self.reactions, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 36_000_000_000;

    fn social(kind: SocialKind, user: &str) -> SyncPlaySocialEvent {
        SyncPlaySocialEvent {
            group_id: "g".into(),
            user_id: user.to_lowercase(),
            user_name: user.into(),
            kind,
            emoji: None,
            position_ticks: None,
        }
    }

    fn shown(feed: &Feed) -> Vec<Notice> {
        feed.notices.iter().map(|n| n.value.clone()).collect()
    }

    #[test]
    fn social_messages_are_read() {
        let text = r#"lantern:syncplay:{"groupId":"g","userId":"u","userName":"Alice","kind":"reaction","emoji":"😂","positionTicks":68520000000}"#;
        let expected = SyncPlaySocialEvent {
            user_id: "u".into(),
            emoji: Some("😂".into()),
            position_ticks: Some(68_520_000_000),
            ..social(SocialKind::Reaction, "Alice")
        };
        assert_eq!(SyncPlaySocialEvent::parse(text), Some(expected));
        for (name, kind) in [("pause", SocialKind::Pause), ("unpause", SocialKind::Unpause), ("seek", SocialKind::Seek)]
        {
            let text = format!(r#"lantern:syncplay:{{"groupId":"g","kind":"{name}","emoji":null}}"#);
            assert_eq!(SyncPlaySocialEvent::parse(&text).unwrap().kind, kind);
        }
        for bad in [
            "hello",
            "lantern:syncplay:",
            "lantern:syncplay:{}",
            r#"lantern:syncplay:{"groupId":"g","kind":"dance"}"#,
            r#"{"groupId":"g","kind":"pause"}"#,
        ] {
            assert_eq!(SyncPlaySocialEvent::parse(bad), None, "{bad}");
        }
    }

    /// Sends an event to a pretend server that answers with `status`: (request line, body).
    fn posted(event: &SocialRequest, status: &str) -> (String, Value, super::super::Result<()>) {
        use std::io::{BufRead, BufReader, Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let received = std::thread::spawn(move || {
            let mut stream = server.accept().unwrap().0;
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut first, mut line, mut length) = (String::new(), String::new(), 0);
            reader.read_line(&mut first).unwrap();
            while reader.read_line(&mut line).unwrap() > 2 {
                if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                line.clear();
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            stream.write_all(answer.as_bytes()).unwrap();
            (first.trim().to_string(), serde_json::from_slice(&body).unwrap())
        });
        let session = crate::jellyfin::Session { server: address, ..Default::default() };
        let result = Client::new(session).sync_play_event(event);
        let (line, body) = received.join().unwrap();
        (line, body, result)
    }

    #[test]
    fn social_events_are_posted() {
        let reaction = SocialRequest {
            group_id: "g".into(),
            kind: SocialKind::Reaction,
            emoji: Some(Reaction::Laugh.emoji()),
            position_ticks: 68_520_000_000,
        };
        let (line, body, result) = posted(&reaction, "204 No Content");
        assert_eq!(line, "POST /Lantern/SyncPlay/Event HTTP/1.1");
        assert_eq!(
            body,
            json!({ "groupId": "g", "kind": "reaction", "emoji": "😂", "positionTicks": 68_520_000_000i64 })
        );
        assert!(result.is_ok());
        let seek = SocialRequest { kind: SocialKind::Seek, emoji: None, ..reaction };
        // (without the plugin: an error that `SocialLink` ignores)
        let (_, body, result) = posted(&seek, "404 Not Found");
        assert_eq!(body, json!({ "groupId": "g", "kind": "seek", "positionTicks": 68_520_000_000i64 }));
        assert!(result.is_err());
    }

    #[test]
    fn a_command_takes_the_name_of_its_author() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let alice = |by: bool| by.then(|| "Alice".to_string());
        // told before the command
        let mut feed = Feed::default();
        feed.author(&social(SocialKind::Pause, "Alice"), t);
        feed.command(SyncPlayAction::Pause, 0, t + ms(1400));
        assert_eq!(shown(&feed), [Notice::Paused { by: alice(true) }]);
        // told after it: the news is completed, once
        feed.command(SyncPlayAction::Unpause, 0, t + ms(2000));
        assert_eq!(shown(&feed)[1], Notice::Resumed { by: None });
        feed.author(&social(SocialKind::Unpause, "Alice"), t + ms(3000));
        assert_eq!(shown(&feed)[1], Notice::Resumed { by: alice(true) });
        feed.author(&social(SocialKind::Unpause, "Bob"), t + ms(3100));
        assert_eq!(shown(&feed)[1], Notice::Resumed { by: alice(true) });
        // too early, too late, or about something else
        let mut feed = Feed::default();
        feed.author(&social(SocialKind::Pause, "Alice"), t);
        feed.author(&social(SocialKind::Seek, "Alice"), t + ms(1500));
        feed.command(SyncPlayAction::Pause, 0, t + ms(1600));
        assert_eq!(shown(&feed), [Notice::Paused { by: None }]);
        feed.author(&social(SocialKind::Pause, "Alice"), t + ms(3200));
        assert_eq!(shown(&feed), [Notice::Paused { by: None }]);
    }

    #[test]
    fn a_seek_is_attributed_by_its_position() {
        let t = Instant::now();
        let mut feed = Feed::default();
        let seek =
            |user: &str, ticks| SyncPlaySocialEvent { position_ticks: Some(ticks), ..social(SocialKind::Seek, user) };
        feed.author(&seek("Alice", HOUR), t);
        feed.author(&seek("Bob", 2 * HOUR), t);
        feed.command(SyncPlayAction::Seek, HOUR, t);
        assert_eq!(shown(&feed), [Notice::Sought { by: Some("Alice".into()), ticks: HOUR }]);
        feed.command(SyncPlayAction::Seek, 2 * HOUR, t);
        assert_eq!(shown(&feed), [Notice::Sought { by: Some("Bob".into()), ticks: 2 * HOUR }]);
    }

    #[test]
    fn repeated_commands_are_not_shown() {
        let t = Instant::now();
        let mut feed = Feed::default();
        feed.command(SyncPlayAction::Unpause, 0, t);
        feed.command(SyncPlayAction::Seek, HOUR, t);
        // the server repeats itself, then everyone resumes
        feed.command(SyncPlayAction::Seek, HOUR, t);
        feed.command(SyncPlayAction::Unpause, HOUR, t);
        let ids: Vec<u64> = feed.notices.iter().map(|n| n.id).collect();
        assert_eq!(ids, [1, 2]);
        feed.command(SyncPlayAction::Pause, HOUR, t);
        assert_eq!(shown(&feed).last(), Some(&Notice::Paused { by: None }));
        feed.restarted();
        feed.command(SyncPlayAction::Pause, HOUR, t);
        assert_eq!(feed.notices.last().unwrap().id, 4);
    }

    #[test]
    fn news_fade_out_then_go() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut feed = Feed::default();
        feed.notice(Notice::Joined("Alice".into()), t);
        assert!(!feed.tick(t + ms(2500)));
        assert!(feed.tick(t + ms(2600)) && feed.notices[0].leaving);
        assert!(!feed.tick(t + ms(2900)));
        assert!(feed.tick(t + ms(3000)) && feed.notices.is_empty());
        assert!(!feed.tick(t + ms(3100)));
        // the wait is over: it goes sooner
        feed.waiting(true, t);
        feed.waiting(true, t);
        assert_eq!(shown(&feed), [Notice::Waiting]);
        feed.waiting(false, t + ms(100));
        assert!(feed.tick(t + ms(100)) && feed.notices[0].leaving);
        assert!(feed.tick(t + ms(500)) && feed.notices.is_empty());
        for i in 0..6 {
            feed.notice(Notice::Left(i.to_string()), t);
        }
        assert_eq!(shown(&feed)[0], Notice::Left("2".into()));
        assert_eq!(feed.notices.len(), Feed::MAX_NOTICES);
    }

    #[test]
    fn reactions_are_limited_and_not_shown_twice() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut feed = Feed::default();
        let from = |user: &str, emoji: &str| SyncPlaySocialEvent {
            emoji: Some(emoji.into()),
            ..social(SocialKind::Reaction, user)
        };
        assert!(feed.react(Reaction::Heart, "Me", t));
        assert!(!feed.react(Reaction::Fire, "Me", t + ms(999)));
        // sent back by the plugin, without its variation selector
        feed.reaction(&from("Me", "\u{2764}"), "me", t + ms(50));
        assert_eq!(feed.reactions.len(), 1);
        assert!(feed.react(Reaction::Fire, "Me", t + ms(1000)));
        feed.reaction(&from("Alice", "🔥"), "me", t + ms(1000));
        feed.reaction(&from("Me", "😮"), "me", t + ms(1000)); // from another device
        feed.reaction(&from("Alice", "<b>"), "me", t + ms(1000));
        assert_eq!(feed.reactions.len(), 4);
        assert_eq!(feed.reactions[2].value, (Reaction::Fire, "Alice".to_string()));
        for _ in 0..5 {
            feed.reaction(&from("Bob", "😂"), "me", t + ms(1000));
        }
        assert_eq!(feed.reactions.len(), 5);
        assert!(feed.reactions.iter().all(|r| r.value.1 == "Bob"));
        assert!(feed.tick(t + ms(4000)) && feed.reactions.is_empty());
    }

    #[test]
    fn requests_have_their_path_and_body() {
        let report = Report {
            when: "2026-01-02T03:04:05.678Z".into(),
            position_ticks: 42,
            is_playing: true,
            playlist_item_id: "p".into(),
        };
        let reported = json!({
            "When": "2026-01-02T03:04:05.678Z", "PositionTicks": 42, "IsPlaying": true, "PlaylistItemId": "p"
        });
        for (request, path, body) in [
            (Request::New { name: "Soirée".into() }, "New", Some(json!({ "GroupName": "Soirée" }))),
            (Request::Join { group_id: "g".into() }, "Join", Some(json!({ "GroupId": "g" }))),
            (Request::Leave, "Leave", None),
            (
                Request::SetNewQueue { item_id: "i".into(), start_ticks: 600_000_000 },
                "SetNewQueue",
                Some(json!({ "PlayingQueue": ["i"], "PlayingItemPosition": 0, "StartPositionTicks": 600_000_000 })),
            ),
            (Request::Pause, "Pause", None),
            (Request::Unpause, "Unpause", None),
            (Request::Seek { ticks: 7 }, "Seek", Some(json!({ "PositionTicks": 7 }))),
            (Request::Stop, "Stop", None),
            (Request::Ready(report.clone()), "Ready", Some(reported.clone())),
            (Request::Buffering(report), "Buffering", Some(reported)),
            (Request::SetIgnoreWait(true), "SetIgnoreWait", Some(json!({ "IgnoreWait": true }))),
            (Request::Ping(12), "Ping", Some(json!({ "Ping": 12 }))),
        ] {
            assert_eq!(request.path(), format!("/SyncPlay/{path}"));
            assert_eq!(request.body(), body);
        }
    }

    #[test]
    fn times_are_read_and_written() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2024-02-29T12:00:00.1234567Z"), Some(1_709_208_000_123));
        assert_eq!(parse_utc("2024-02-29T14:00:00.123+02:00"), Some(1_709_208_000_123));
        assert_eq!(parse_utc("2024-02-29T12:00:00.123"), Some(1_709_208_000_123));
        for bad in ["", "2024-02-29", "2024-13-01T00:00:00Z", "yesterday", "2024-02-29T12"] {
            assert_eq!(parse_utc(bad), None, "{bad}");
        }
        // offsets without a colon, behind UTC, hours only
        assert_eq!(parse_utc("2024-02-29T14:00:00.123+0200"), Some(1_709_208_000_123));
        assert_eq!(parse_utc("2024-02-29T08:30:00.123-0330"), Some(1_709_208_000_123));
        assert_eq!(parse_utc("2024-02-29T14:00:00.123+02"), Some(1_709_208_000_123));
        for seconds in ["NaN", "inf", "-1", "60", "1e9"] {
            assert_eq!(parse_utc(&format!("2024-02-29T12:00:{seconds}Z")), None, "{seconds}");
        }
        for bad in ["25:00:00Z", "12:60:00Z", "12:00:00+2", "12:00:00+02h0", "12:00:00+é0", "12:00:00Zx"] {
            assert_eq!(parse_utc(&format!("2024-02-29T{bad}")), None, "{bad}");
        }
        assert_eq!(format_utc(1_709_208_000_123), "2024-02-29T12:00:00.123Z");
        for ms in [0, 951_827_696_789, 1_735_689_599_999, 1_798_761_600_000] {
            assert_eq!(parse_utc(&format_utc(ms)), Some(ms));
        }
    }

    #[test]
    fn the_clock_of_the_server_is_measured() {
        // the server is 5 s ahead, 20 ms away, and takes 10 ms to answer
        let server = UtcTime {
            request_reception_time: format_utc(1_000_000 + 5_000 + 20),
            response_transmission_time: format_utc(1_000_000 + 5_000 + 30),
        };
        assert_eq!(clock_sample(1_000_000, 1_000_050, &server), Some(ClockSample { offset: 5_000, delay: 40 }));
        assert_eq!(clock_sample(0, 1, &UtcTime::default()), None);
    }

    fn command(command: SyncPlayAction, when: i64, secs: f64) -> SyncPlayCommand {
        SyncPlayCommand {
            group_id: "g".into(),
            playlist_item_id: "p".into(),
            when: format_utc(when),
            position_ticks: Some(to_ticks(secs)),
            command,
        }
    }

    #[test]
    fn a_command_waits_for_its_moment_or_is_caught_up_with() {
        const NOW: i64 = 1_709_208_000_000;
        // ahead: started on time, from the position given
        let p = plan(&command(SyncPlayAction::Unpause, NOW + 500, 60.), NOW);
        assert_eq!(p, Plan { delay: Duration::from_millis(500), position: Some(60.) });
        // late: the others have been playing for 1.5 s
        let p = plan(&command(SyncPlayAction::Unpause, NOW - 1500, 60.), NOW);
        assert_eq!(p, Plan { delay: Duration::ZERO, position: Some(61.5) });
        // a pause or a seek stays where it was asked
        for action in [SyncPlayAction::Pause, SyncPlayAction::Seek] {
            assert_eq!(plan(&command(action, NOW - 1500, 60.), NOW).position, Some(60.));
        }
        // a slow member: the server leaves everyone more time, within reason
        let lead = |ms| plan(&command(SyncPlayAction::Unpause, NOW + ms, 1.), NOW).delay;
        assert_eq!(lead(12_000), Duration::from_secs(12));
        assert_eq!(lead(MAX_LEAD), Duration::from_secs(15));
        assert_eq!(lead(MAX_LEAD + 1), Duration::ZERO);
        // clocks that disagree, no position
        assert_eq!(plan(&command(SyncPlayAction::Pause, NOW + 3_600_000, 1.), NOW).delay, Duration::ZERO);
        let none = SyncPlayCommand { position_ticks: None, ..command(SyncPlayAction::Unpause, NOW - 10, 0.) };
        assert_eq!(plan(&none, NOW).position, None);
    }

    #[test]
    fn the_group_moves_on_from_the_start_of_its_playback() {
        let t = Timeline { position: 10., at: 1000 };
        assert_eq!(t.position_at(3500), 12.5);
        assert_eq!(t.position_at(500), 10.); // not started yet
    }

    #[test]
    fn a_small_drift_changes_the_speed_and_a_large_one_seeks() {
        assert_eq!(correction(0.1, 1., DEADBAND), Correction::Speed(1.));
        assert_eq!(correction(0.1, 1.05, DEADBAND), Correction::Speed(1.025)); // goes on once started
        assert_eq!(correction(0.02, 1.05, DEADBAND), Correction::Speed(1.));
        assert_eq!(correction(1., 1., DEADBAND), Correction::Speed(1.05));
        assert_eq!(correction(-1., 1., DEADBAND), Correction::Speed(0.95));
        assert_eq!(correction(3., 1., DEADBAND), Correction::Seek);
        assert_eq!(correction(-3., 1., DEADBAND), Correction::Seek);
    }

    #[test]
    fn the_deadband_follows_the_distance_to_the_server() {
        for (rtt, expected) in [(-5, 0.12), (0, 0.12), (40, 0.12), (80, 0.14), (200, 0.2), (300, 0.25), (5000, 0.35)] {
            assert!((deadband(rtt) - expected).abs() < 1e-9, "{rtt}");
        }
        let far = deadband(300);
        assert_eq!(correction(0.24, 1., far), Correction::Speed(1.));
        assert_ne!(correction(0.26, 1., far), Correction::Speed(1.));
        // ends in proportion, still seeks from the same distance
        assert_ne!(correction(0.07, 1.02, far), Correction::Speed(1.));
        assert_eq!(correction(0.06, 1.02, far), Correction::Speed(1.));
        assert_eq!(correction(2.1, 1., far), Correction::Seek);
    }

    #[test]
    fn the_error_of_an_asymmetric_connection_is_not_corrected() {
        const SENT: i64 = 1_000_000;
        // (there, back) in ms: the server's clock is the same as this one
        for (there, back) in [(10, 70), (70, 10), (20, 180), (180, 20), (0, 300), (300, 0), (150, 150)] {
            let reception = format_utc(SENT + there);
            let server = UtcTime { request_reception_time: reception.clone(), response_transmission_time: reception };
            let sample = clock_sample(SENT, SENT + there + back, &server).unwrap();
            assert_eq!(sample, ClockSample { offset: (there - back) / 2, delay: there + back });
            // a player exactly with its group seems to be off by the error of the clock
            let seen = sample.offset as f64 / 1000.;
            for jitter in [-0.02, 0., 0.02] {
                assert_eq!(correction(seen + jitter, 1., deadband(sample.delay)), Correction::Speed(1.));
            }
        }
    }

    /// Pretend server far away: opening a connection to it takes `OPENING`.
    #[test]
    fn opening_the_connection_does_not_count_in_the_clock() {
        use std::io::{BufRead, BufReader, Write};
        const OPENING: Duration = Duration::from_millis(400);
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut stream = server.accept().unwrap().0;
            std::thread::sleep(OPENING);
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                if line == "\r\n" {
                    let now = format_utc(local_ms());
                    let body = json!({ "RequestReceptionTime": now, "ResponseTransmissionTime": now }).to_string();
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
                }
                line.clear();
            }
        });
        let client = Client::new(crate::jellyfin::Session { server: address, ..Default::default() });
        let sample = measure(&client, true).unwrap();
        assert!(sample.delay < 200 && sample.offset.abs() < 100, "{sample:?}");
    }

    #[test]
    fn a_stalled_request_gives_up_soon() {
        // (accepts the connections, never answers)
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let session = crate::jellyfin::Session {
            server: format!("http://{}", server.local_addr().unwrap()),
            ..Default::default()
        };
        let client = Client::new(session);
        let (limit, began) = (Duration::from_millis(200), Instant::now());
        assert!(client.post_within(limit, "/SyncPlay/Pause", None).is_err());
        assert!(client.get_json_within::<UtcTime>(limit, 1 << 10, "/GetUtcTime", &[]).is_err());
        assert!(began.elapsed() >= limit * 2 && began.elapsed() < Duration::from_secs(5));
        for timeout in [REQUEST_TIMEOUT, CLOCK_TIMEOUT] {
            assert!((6..=8).contains(&timeout.as_secs()));
        }
    }

    #[test]
    fn a_command_of_the_group_is_not_sent_back() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut guard = EchoGuard::default();
        // the group pauses: mpv still plays for a moment, then pauses
        guard.expect(true, t);
        assert_eq!(guard.observe(false, t + ms(100)), None);
        assert_eq!(guard.observe(true, t + ms(200)), None);
        assert_eq!(guard.observe(true, t + ms(300)), None);
        // the user resumes from the desktop's menu: sent, once
        assert_eq!(guard.observe(false, t + ms(400)), Some(false));
        assert_eq!(guard.observe(false, t + ms(500)), None);
        // the group's answer changes nothing
        guard.expect(false, t + ms(600));
        assert_eq!(guard.observe(false, t + ms(700)), None);
        // mpv never followed: seen in the end
        guard.expect(true, t);
        assert_eq!(guard.observe(false, t + ms(1600)), Some(false));
    }

    #[test]
    fn identifiers_are_compared_without_their_dashes() {
        assert!(same_id("0f8fad5b-d9cb-469f-a165-70867728950e", "0F8FAD5BD9CB469FA16570867728950E"));
        assert!(!same_id("a", "b"));
    }
}
