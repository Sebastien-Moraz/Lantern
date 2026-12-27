//! SyncPlay (watching together): the requests sent about the group, the server's clock,
//! and the decisions that keep a player with its group. Nothing here touches the player:
//! see `player/syncplay.rs`.
//!
//! The server leads: a pause or a seek asked here is only sent to it, and applied when the
//! command comes back, as on the other players of the group. Its commands name a moment of
//! its own clock, which is measured (`Link`).

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

/// `now`: the server's clock, in ms. A playback that started a moment ago (late message) is
/// caught up with; a pause or a seek has one position, whatever the delay.
pub fn plan(command: &SyncPlayCommand, now: i64) -> Plan {
    let ahead = parse_utc(&command.when).unwrap_or(now) - now;
    let mut position = command.position_ticks.map(|t| t as f64 / TICKS_PER_SEC);
    if command.command == SyncPlayAction::Unpause && ahead < 0 {
        position = position.map(|p| p - ahead as f64 / 1000.);
    }
    // (more than a few seconds ahead: the clocks disagree, better now than never)
    let delay = if (0..=10_000).contains(&ahead) { ahead as u64 } else { 0 };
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

/// What keeps the player with its group; `drift`: seconds it is behind (negative: ahead).
/// `speed`: the current one, so that a correction goes on until the drift is gone.
pub fn correction(drift: f64, speed: f64) -> Correction {
    let correcting = (speed - 1.).abs() > 1e-3;
    if drift.abs() > 2. {
        Correction::Seek
    } else if drift.abs() > if correcting { 0.03 } else { 0.12 } {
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
}

/// The clock is measured several times in a row at first, then now and then.
const FIRST_SAMPLES: usize = 4;
const SAMPLE_EVERY: Duration = Duration::from_secs(60);

impl Link {
    pub fn new(client: Client) -> Link {
        let (requests, waiting) = channel::<Request>();
        let (failed, errors) = channel();
        let offset = Arc::new(AtomicI64::new(0));
        let shared = offset.clone();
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
                let sent = local_ms();
                let answer = client.utc_time();
                let sample = answer.ok().and_then(|t| clock_sample(sent, local_ms(), &t));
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
                shared.store(best.offset, Ordering::Relaxed);
                if samples.len() == FIRST_SAMPLES {
                    // (how far ahead the server gives its commands depends on it)
                    let _ = client.sync_play(&Request::Ping((best.delay / 2) as u64));
                }
            }
        });
        Link { requests, errors, offset }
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(correction(0.1, 1.), Correction::Speed(1.));
        assert_eq!(correction(0.1, 1.05), Correction::Speed(1.025)); // goes on once started
        assert_eq!(correction(0.02, 1.05), Correction::Speed(1.));
        assert_eq!(correction(1., 1.), Correction::Speed(1.05));
        assert_eq!(correction(-1., 1.), Correction::Speed(0.95));
        assert_eq!(correction(3., 1.), Correction::Seek);
        assert_eq!(correction(-3., 1.), Correction::Seek);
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
