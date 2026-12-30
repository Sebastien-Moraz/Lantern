//! SyncPlay in the player: follows the group joined from the catalogue.
//!
//! What the user asks (pause, seek, stop, another title) is sent to the server, and done
//! here when its command comes back, at the same moment as on the other players. The
//! player tells the server when it is ready (file opened, seek finished) or has to wait
//! for the network: the group waits for it.

use std::sync::mpsc::Sender;

use super::*;
use crate::i18n::tr;
use crate::jellyfin::syncplay::{
    Correction, DEADBAND, EchoGuard, Feed, Link, Notice, Reaction, Report, Request, SocialKind, SocialLink,
    SocialRequest, SyncPlaySocialEvent, Timeline, correction, format_utc, plan, same_id, to_ticks,
};
use crate::jellyfin::{
    Client, Item, SyncPlayAction, SyncPlayCommand, SyncPlayGroup, SyncPlayGroupUpdate, SyncPlayQueue,
    SyncPlayUpdateType, TICKS_PER_SEC,
};

/// A network wait shorter than this does not stop the group: the player catches up. (longer than
/// the usual hiccups of a remote connection)
const STALL: Duration = Duration::from_millis(2500);
/// Seeks made to catch up with the group are at least this far apart.
const SEEK_EVERY: Duration = Duration::from_secs(8);
/// A seek not seen to finish (end of the file…) no longer holds the group.
const SEEK_TIMEOUT: Duration = Duration::from_secs(10);
/// Time given to the server to launch a title asked for the group (a remote one may be slow).
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(30);

fn launch_expired(asked: Instant, now: Instant) -> bool {
    now.saturating_duration_since(asked) > LAUNCH_TIMEOUT
}

/// Waits for the network, and whether the group was told of the current one.
#[derive(Debug, Default)]
struct Stall {
    since: Option<Instant>,
    told: bool,
}

/// What the group is to be told.
#[derive(Debug, Clone, Copy, PartialEq)]
enum StallNews {
    /// The wait lasts: the group stops for this player.
    Began,
    /// The wait the group was told of is over.
    Ended,
}

impl Stall {
    /// `waiting`: mpv waits for the network now. Short waits do not add up.
    fn observe(&mut self, waiting: bool, now: Instant) -> Option<StallNews> {
        if !waiting {
            return std::mem::take(self).told.then_some(StallNews::Ended);
        }
        let since = *self.since.get_or_insert(now);
        if self.told || now.saturating_duration_since(since) < STALL {
            return None;
        }
        self.told = true;
        Some(StallNews::Began)
    }
}

/// Speed that makes up for `drift` (seconds behind the group, negative: ahead), `speed` being
/// the current one. In steps, held until the drift is well below what started them: each
/// change costs a call to mpv, which adapts its sound to it. (5 % is not heard)
/// `deadband`: drift that starts it; the other thresholds follow in proportion.
fn catch_up_speed(drift: f64, speed: f64, deadband: f64) -> f64 {
    let drift = drift / (deadband / DEADBAND);
    let late = drift.abs();
    let current = if (speed - 1.) * drift > 0. { (speed - 1.).abs() } else { 0. };
    let step = if late > 0.4 || current > 0.03 && late > 0.15 {
        0.05
    } else if late > DEADBAND || current > 0. && late > 0.03 {
        0.02
    } else {
        return 1.;
    };
    if drift > 0. { 1. + step } else { 1. - step }
}

/// "01:12:30", "12:30".
fn clock(ticks: i64) -> String {
    let secs = ticks.max(0) as f64 / TICKS_PER_SEC;
    let time = fmt_time(secs);
    if (3600. ..36_000.).contains(&secs) { format!("0{time}") } else { time }
}

/// Wording of a news of the group.
pub(super) fn notice_text(notice: &Notice) -> String {
    match notice {
        Notice::Joined(user) => trf!("{user} a rejoint", "{user} joined"),
        Notice::Left(user) => trf!("{user} a quitté", "{user} left"),
        Notice::Waiting => tr("En attente du groupe…", "Waiting for group…").into(),
        Notice::Paused { by: Some(user) } => trf!("{user} a mis en pause", "{user} paused"),
        Notice::Paused { by: None } => tr("Pause du groupe", "Group paused").into(),
        Notice::Resumed { by: Some(user) } => trf!("{user} a repris", "{user} resumed"),
        Notice::Resumed { by: None } => tr("Reprise", "Resumed").into(),
        Notice::Sought { by: Some(user), ticks } => format!("{user} → {}", clock(*ticks)),
        Notice::Sought { by: None, ticks } => trf!("Saut → {}", "Jump → {}", clock(*ticks)),
    }
}

/// "AM" for "Alice Martin", "A" for "alice".
pub(super) fn initials(name: &str) -> String {
    name.split_whitespace().take(2).filter_map(|w| w.chars().next()).flat_map(char::to_uppercase).collect()
}

/// Does this player play what the group plays?
#[derive(Clone, Copy, PartialEq)]
enum Follow {
    No,
    /// The group's title is being prepared.
    Loading,
    Yes,
}

/// The group waits for this player: `Ready` is sent once it is there.
struct Waiting {
    /// mpv's `restart_gen` when the file or the seek was asked.
    restart_gen: u64,
    since: Instant,
    /// A file is being opened (not only a seek).
    opening: bool,
}

pub(super) struct SyncPlay {
    client: Client,
    link: Link,
    social: SocialLink,
    /// News and reactions on screen.
    feed: Feed,
    group: SyncPlayGroup,
    /// Entry of the group's queue being played.
    playlist_item_id: String,
    follow: Follow,
    /// Title asked for the group from here, its version, and when.
    launched: Option<(String, Option<String>, Instant)>,
    /// The title playing was launched from here: this player goes on with the next episode
    /// and skips the intros, otherwise every player of the group would ask for it.
    leader: bool,
    /// The server was told not to wait for this player.
    ignored: bool,
    guard: EchoGuard,
    waiting: Option<Waiting>,
    /// Where the group is, while it plays.
    timeline: Option<Timeline>,
    stall: Stall,
    /// Last position asked for: pressing the key again before the group is there goes further.
    asked_seek: Option<(f64, Instant)>,
    caught_up: Instant,
    /// Speed mpv was given to catch up with the group. Kept here only: the interface and the
    /// desktop see 1× (see `Mpv::follow_group`).
    speed: f64,
    /// Number of the last command: one that waits for its moment is dropped by the next.
    command: u64,
}

/// In a group, only one player goes on by itself, otherwise each would ask the server for it.
fn drives(follows: bool, leads: bool) -> bool {
    !follows || leads
}

impl SyncPlay {
    fn new(client: Client, group: SyncPlayGroup) -> Self {
        Self {
            link: Link::new(client.clone()),
            social: SocialLink::new(client.clone()),
            feed: Feed::default(),
            client,
            group,
            playlist_item_id: String::new(),
            follow: Follow::No,
            launched: None,
            leader: false,
            ignored: false,
            guard: EchoGuard::default(),
            waiting: None,
            timeline: None,
            stall: Stall::default(),
            asked_seek: None,
            caught_up: Instant::now(),
            speed: 1.,
            command: 0,
        }
    }

    fn report(&self, pos: f64, is_playing: bool) -> Report {
        Report {
            when: format_utc(self.link.now()),
            position_ticks: to_ticks(pos),
            is_playing,
            playlist_item_id: self.playlist_item_id.clone(),
        }
    }

    /// Tells the others what the user has just done, through the server's plugin.
    fn tell(&self, kind: SocialKind, emoji: Option<&'static str>, pos: f64) {
        let group_id = self.group.group_id.clone();
        self.social.send(SocialRequest { group_id, kind, emoji, position_ticks: to_ticks(pos) });
    }

    fn tell_pause(&self, paused: bool, pos: f64) {
        self.tell(if paused { SocialKind::Pause } else { SocialKind::Unpause }, None, pos);
    }

    /// No longer plays the group's title.
    fn unfollow(&mut self) {
        self.follow = Follow::No;
        self.waiting = None;
        self.timeline = None;
        self.stall = Stall::default();
        self.asked_seek = None;
        self.speed = 1.;
        self.command += 1;
    }
}

impl Player {
    /// The group joined, if any.
    pub(super) fn group(&self) -> Option<&SyncPlayGroup> {
        self.sync.as_ref().map(|s| &s.group)
    }

    /// News and reactions of the group joined.
    pub(super) fn feed(&self) -> Option<&Feed> {
        self.sync.as_ref().map(|s| &s.feed)
    }

    pub(super) fn follows_group(&self) -> bool {
        self.sync.as_ref().is_some_and(|s| s.follow == Follow::Yes)
    }

    /// The stream about to be opened is the group's: it opens paused, until everyone is ready.
    pub(super) fn opens_for_group(&self) -> bool {
        self.sync.as_ref().is_some_and(|s| s.follow == Follow::Loading)
    }

    /// A stream reopened now (another quality or track) must stay paused.
    pub(super) fn held_by_group(&self) -> bool {
        self.sync.as_ref().is_some_and(|s| s.follow == Follow::Yes && s.waiting.is_some())
    }

    pub(super) fn leads_group(&self) -> bool {
        self.sync.as_ref().is_some_and(|s| s.leader)
    }

    /// What starts by itself (next episode, skipped intro) starts from here: alone, or for
    /// the group whose title was launched from here.
    pub(super) fn drives_playback(&self) -> bool {
        drives(self.follows_group(), self.leads_group())
    }

    // ------------------------------------------------------------ asked by the user

    /// Pause or resume. `false`: no group to ask, to be done here.
    pub(super) fn ask_pause(&mut self, paused: bool) -> bool {
        let Some(s) = self.sync.as_ref().filter(|s| s.follow != Follow::No) else { return false };
        s.link.send(if paused { Request::Pause } else { Request::Unpause });
        s.tell_pause(paused, self.st.pos);
        true
    }

    /// Seek, in seconds. `false`: no group to ask, to be done here.
    pub(super) fn ask_seek(&mut self, secs: f64) -> bool {
        let duration = self.st.duration;
        let Some(s) = self.sync.as_mut().filter(|s| s.follow != Follow::No) else { return false };
        let secs = if duration > 1. { secs.clamp(0., duration - 1.) } else { secs.max(0.) };
        s.asked_seek = Some((secs, Instant::now()));
        s.link.send(Request::Seek { ticks: to_ticks(secs) });
        s.tell(SocialKind::Seek, None, secs);
        true
    }

    /// Reaction for the group (one per second at most), shown here at once.
    pub(super) fn react(&mut self, reaction: Reaction, cx: &mut Context<Self>) {
        let pos = self.st.pos;
        let Some(s) = &mut self.sync else { return };
        if s.feed.react(reaction, &s.client.session().user_name, Instant::now()) {
            s.tell(SocialKind::Reaction, Some(reaction.emoji()), pos);
            cx.notify();
        }
    }

    /// Position a relative seek starts from.
    pub(super) fn seek_base(&self) -> f64 {
        let asked = self.sync.as_ref().and_then(|s| s.asked_seek);
        asked.filter(|(_, at)| at.elapsed() < Duration::from_millis(1500)).map_or(self.st.pos, |(secs, _)| secs)
    }

    /// Plays a title for the whole group. `false`: not in a group.
    pub(super) fn launch_for_group(
        &mut self,
        item: &Item,
        source: Option<String>,
        start: f64,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(s) = &mut self.sync else { return false };
        s.launched = Some((item.id.clone(), source, Instant::now()));
        s.link.send(Request::SetNewQueue { item_id: item.id.clone(), start_ticks: to_ticks(start) });
        self.osd(tr("Lancement pour le groupe…", "Starting for the group…"), cx);
        true
    }

    /// The user closes the video: it stops for the group.
    pub(super) fn stop_for_group(&mut self) {
        let Some(s) = self.sync.as_mut().filter(|s| s.follow != Follow::No) else { return };
        s.link.send(Request::Stop);
        s.unfollow();
        self.release_from_group();
    }

    pub(super) fn leave_group(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.sync.take() else { return };
        s.link.send(Request::Leave);
        self.release_from_group();
        self.show_group(cx);
        self.osd(tr("Tu as quitté le groupe", "You left the group"), cx);
    }

    /// On app shutdown: the others must not wait for a player that is gone. `busy` is held
    /// until the server has answered.
    pub(super) fn leave_group_at_exit(&mut self, busy: &Sender<()>) {
        let Some(s) = self.sync.take() else { return };
        let (client, busy) = (s.client.clone(), busy.clone());
        std::thread::spawn(move || {
            let _ = client.sync_play(&Request::Leave);
            drop(busy);
        });
    }

    // ------------------------------------------------------------ playback

    /// The group's title was given to mpv (`restart_gen`: from before).
    pub(super) fn opened_for_group(&mut self, restart_gen: u64) {
        let Some(m) = self.mpv.clone() else { return };
        let Some(s) = &mut self.sync else { return };
        s.follow = Follow::Yes;
        s.feed.restarted();
        s.timeline = None;
        s.stall = Stall::default();
        s.guard.expect(true, Instant::now());
        s.waiting = Some(Waiting { restart_gen, since: Instant::now(), opening: true });
        self.st.paused = true;
        // (everyone at the same speed, changed only to catch up)
        s.speed = 1.;
        m.set_f64("speed", 1.);
        m.follow_group(true);
    }

    /// The stream is being reopened (another quality or track): the group waits.
    pub(super) fn reopened_in_group(&mut self, restart_gen: u64, pos: f64) {
        let paused = self.st.paused;
        let Some(s) = self.sync.as_mut().filter(|s| s.follow == Follow::Yes) else { return };
        s.link.send(Request::Buffering(s.report(pos, !paused)));
        s.timeline = None;
        s.stall = Stall::default();
        s.waiting = Some(Waiting { restart_gen, since: Instant::now(), opening: true });
    }

    /// The title could not be played here: the others go on without this player.
    pub(super) fn lost_group(&mut self) {
        let Some(s) = self.sync.as_mut().filter(|s| s.follow != Follow::No) else { return };
        s.link.send(Request::SetIgnoreWait(true));
        s.ignored = true;
        s.unfollow();
        self.release_from_group();
    }

    /// The video is over (`finished`: played to its end).
    pub(super) fn ended_in_group(&mut self, finished: bool) {
        let Some(s) = self.sync.as_mut().filter(|s| s.follow == Follow::Yes) else { return };
        // (unless the next episode was just asked for)
        if finished && s.leader && s.launched.is_none() {
            s.link.send(Request::Stop);
        }
        s.unfollow();
        self.release_from_group();
    }

    /// mpv is on its own again.
    fn release_from_group(&mut self) {
        if let Some(m) = &self.mpv {
            m.set_f64("speed", 1.);
            m.follow_group(false);
        }
    }

    fn show_group(&self, cx: &mut Context<Self>) {
        let group = self.group().cloned();
        self.browser.update(cx, |b, cx| b.set_group(group, cx));
        cx.notify();
    }

    // ------------------------------------------------------------ news of the group

    /// The connection was cut: joining again gives back the state of the group.
    pub(super) fn rejoin_group(&mut self) {
        if let Some(s) = &self.sync {
            s.link.send(Request::Join { group_id: s.group.group_id.clone() });
        }
    }

    pub(super) fn sync_update(&mut self, u: &SyncPlayGroupUpdate, window: &mut Window, cx: &mut Context<Self>) {
        use SyncPlayUpdateType as T;
        if u.update_type == T::GroupJoined {
            let Ok(group) = serde_json::from_value::<SyncPlayGroup>(u.data.clone()) else { return };
            match &mut self.sync {
                Some(s) if same_id(&s.group.group_id, &group.group_id) => s.group = group,
                _ => {
                    let Some(client) = self.browser.read(cx).client_for_playback() else { return };
                    self.osd(trf!("Groupe « {} » rejoint", "Joined the group “{}”", group.group_name), cx);
                    self.sync = Some(SyncPlay::new(client, group));
                }
            }
            return self.show_group(cx);
        }
        let refused = match u.update_type {
            T::GroupDoesNotExist => Some(tr("Ce groupe n'existe plus", "This group no longer exists")),
            T::LibraryAccessDenied => Some(tr(
                "Ton compte n'a pas accès à ce que regarde ce groupe",
                "Your account does not have access to what this group is watching",
            )),
            _ => None,
        };
        if let Some(message) = refused {
            self.browser.update(cx, |b, cx| b.group_refused(message, cx));
            self.osd(message, cx);
        }
        let Some(s) = &mut self.sync else { return };
        // (a refusal names no group)
        let ours = same_id(&s.group.group_id, &u.group_id);
        let user = u.data.as_str().unwrap_or_default().to_string();
        match u.update_type {
            T::NotInGroup | T::GroupDoesNotExist => {
                self.sync = None;
                self.release_from_group();
            }
            _ if !ours => return,
            T::GroupLeft => {
                self.sync = None;
                self.release_from_group();
                self.osd(tr("Tu as quitté le groupe", "You left the group"), cx);
            }
            T::UserJoined => {
                if !s.group.participants.contains(&user) {
                    s.group.participants.push(user.clone());
                }
                s.feed.notice(Notice::Joined(user), Instant::now());
            }
            T::UserLeft => {
                s.group.participants.retain(|p| *p != user);
                s.feed.notice(Notice::Left(user), Instant::now());
            }
            T::StateUpdate => {
                if let Some(state) = u.data["State"].as_str() {
                    let (before, waits) = (s.group.state == "Waiting", state == "Waiting");
                    // (a video watched alone is left in peace)
                    if before != waits && (s.follow != Follow::No || !waits) {
                        s.feed.waiting(waits, Instant::now());
                    }
                    s.group.state = state.into();
                }
            }
            T::PlayQueue => {
                if let Ok(queue) = serde_json::from_value::<SyncPlayQueue>(u.data.clone()) {
                    self.sync_queue(&queue, window, cx);
                }
                return;
            }
            _ => return,
        }
        self.show_group(cx);
    }

    /// The group plays another title, or waits for this player on the current one.
    fn sync_queue(&mut self, queue: &SyncPlayQueue, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = queue.current().cloned() else { return };
        let Some(s) = &mut self.sync else { return };
        if !queue.restarts() {
            return;
        }
        if s.follow != Follow::No && same_id(&s.playlist_item_id, &current.playlist_item_id) {
            // already on it (group joined again): ready at once, the server corrects the position
            if s.follow == Follow::Yes && s.waiting.is_none() {
                self.pause_for_group(true, cx);
                let pos = self.st.pos;
                if let Some(s) = &mut self.sync {
                    s.timeline = None;
                    s.link.send(Request::Ready(s.report(pos, false)));
                }
            }
            return;
        }
        s.unfollow();
        s.follow = Follow::Loading;
        s.playlist_item_id = current.playlist_item_id;
        let launched = s.launched.take().filter(|(id, ..)| same_id(id, &current.item_id));
        s.leader = launched.is_some();
        if std::mem::take(&mut s.ignored) {
            s.link.send(Request::SetIgnoreWait(false));
        }
        let source = launched.and_then(|(_, source, _)| source);
        let item = Item { id: current.item_id, ..Default::default() };
        self.error = None;
        self.retry = None;
        let start = queue.start_position_ticks as f64 / TICKS_PER_SEC;
        self.open_jellyfin(item, source, start, Default::default(), window, cx);
    }

    /// What a member of the group has just done.
    pub(super) fn sync_social(&mut self, e: &SyncPlaySocialEvent, cx: &mut Context<Self>) {
        let Some(s) = self.sync.as_mut().filter(|s| same_id(&s.group.group_id, &e.group_id)) else { return };
        if e.kind == SocialKind::Reaction {
            s.feed.reaction(e, &s.client.session().user_id, Instant::now());
        } else {
            s.feed.author(e, Instant::now());
        }
        cx.notify();
    }

    /// Command for every player of the group, to be done at the moment it names.
    pub(super) fn sync_command(&mut self, c: &SyncPlayCommand, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.sync.as_mut().filter(|s| same_id(&s.group.group_id, &c.group_id)) else { return };
        // (a video watched alone is left in peace)
        if s.follow == Follow::No {
            return;
        }
        if c.command == SyncPlayAction::Stop {
            s.unfollow();
            self.release_from_group();
            self.stop_playback(window, cx);
            self.osd(tr("Lecture arrêtée pour le groupe", "Playback stopped for the group"), cx);
            return;
        }
        // file not opened yet: the server gives the state of the group again after `Ready`
        let opening = s.follow == Follow::Loading || s.waiting.as_ref().is_some_and(|w| w.opening);
        if opening || !same_id(&s.playlist_item_id, &c.playlist_item_id) {
            return;
        }
        s.feed.command(c.command, c.position_ticks.unwrap_or_else(|| to_ticks(self.st.pos)), Instant::now());
        cx.notify();
        s.command += 1;
        let (command, seq) = (c.command, s.command);
        let now = s.link.now();
        let p = plan(c, now);
        let position = p.position.unwrap_or(self.st.pos);
        s.timeline =
            (command == SyncPlayAction::Unpause).then_some(Timeline { position, at: now + p.delay.as_millis() as i64 });
        if p.delay.is_zero() {
            return self.apply_command(command, position, cx);
        }
        // the time left serves to get to the right place
        if command == SyncPlayAction::Unpause && self.st.paused && (self.st.pos - position).abs() > 0.3 {
            self.seek_for_group(position, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(p.delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.sync.as_ref().is_some_and(|s| s.command == seq && s.follow == Follow::Yes) {
                    this.apply_command(command, position, cx);
                }
            });
        })
        .detach();
    }

    fn apply_command(&mut self, command: SyncPlayAction, position: f64, cx: &mut Context<Self>) {
        let Some(m) = self.mpv.clone() else { return };
        let state = m.state();
        match command {
            SyncPlayAction::Unpause => {
                self.pause_for_group(false, cx);
                // (smaller differences are made up for by the speed: see `sync_tick`)
                if (state.pos - position).abs() > 0.5 {
                    self.seek_for_group(position, cx);
                }
            }
            SyncPlayAction::Pause => {
                self.pause_for_group(true, cx);
                if (state.pos - position).abs() > 0.3 {
                    self.seek_for_group(position, cx);
                }
            }
            SyncPlayAction::Seek => {
                self.pause_for_group(true, cx);
                if let Some(s) = &mut self.sync {
                    s.asked_seek = None;
                    s.stall = Stall::default();
                    s.waiting = Some(Waiting { restart_gen: state.restart_gen, since: Instant::now(), opening: false });
                }
                self.seek_for_group(position, cx);
            }
            SyncPlayAction::Stop => {}
        }
    }

    fn pause_for_group(&mut self, paused: bool, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.sync {
            s.guard.expect(paused, Instant::now());
            if paused {
                s.speed = 1.;
            }
        }
        if paused && let Some(m) = &self.mpv {
            m.set_f64("speed", 1.);
        }
        self.set_paused(paused, cx);
    }

    fn seek_for_group(&mut self, secs: f64, cx: &mut Context<Self>) {
        let Some(m) = self.mpv.clone() else { return };
        self.hold_seek(secs);
        // exact: the server sends back a player that is half a second away
        let _ = m.command_async(&["seek", &format!("{secs:.3}"), "absolute+exact"]);
        if let Some(s) = &mut self.sync {
            s.caught_up = Instant::now();
        }
        self.poke(cx);
    }

    // ------------------------------------------------------------ every tick

    pub(super) fn sync_tick(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.sync else { return };
        // signed out, or another account: the group belonged to the previous one
        if !self.browser.read(cx).client_for_playback().is_some_and(|c| c.is(&s.client)) {
            return self.leave_group(cx);
        }
        if s.feed.tick(Instant::now()) {
            cx.notify();
        }
        let mut message = None;
        for (request, e) in s.link.take_errors() {
            if matches!(request, Request::SetNewQueue { .. }) {
                s.launched = None;
                if let Some(j) = &mut self.jellyfin {
                    j.unfreeze_position();
                }
            }
            message = Some(trf!("SyncPlay : {e}", "SyncPlay: {e}"));
        }
        if s.launched.as_ref().is_some_and(|(.., at)| launch_expired(*at, Instant::now())) {
            s.launched = None;
            if let Some(j) = &mut self.jellyfin {
                j.unfreeze_position();
            }
            message =
                Some(tr("Le groupe n'a pas pu lancer cette vidéo", "The group could not start this video").into());
        }
        self.follow_tick(cx);
        if let Some(message) = message {
            self.osd(message, cx);
        }
    }

    fn follow_tick(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.mpv.clone() else { return };
        let asked = m.take_asked_seek();
        if self.st.idle || !self.follows_group() {
            return;
        }
        if let Some(secs) = asked {
            self.ask_seek(secs);
        }
        let state = m.state();
        let opened = self.jellyfin.as_ref().is_some_and(|j| j.opened());
        let Some(s) = &mut self.sync else { return };
        let now = Instant::now();

        if let Some(w) = &s.waiting {
            let there = state.restart_gen > w.restart_gen && !state.seeking && !state.paused_for_cache;
            let ready = if w.opening { there && opened } else { there || w.since.elapsed() > SEEK_TIMEOUT };
            if ready {
                s.waiting = None;
                s.link.send(Request::Ready(s.report(state.pos, !state.paused)));
            }
            return;
        }

        // paused or resumed by the media keys or the desktop's menu, which talk to mpv
        if let Some(paused) = s.guard.observe(state.paused, now) {
            s.link.send(if paused { Request::Pause } else { Request::Unpause });
            s.tell_pause(paused, state.pos);
            if !paused {
                // (the group resumes together, a moment later)
                self.pause_for_group(true, cx);
            }
            return;
        }

        if state.paused_for_cache && !state.paused {
            if s.stall.observe(true, now) == Some(StallNews::Began) {
                // (the group stops where it is: the server tells when it goes on)
                s.timeline = None;
                s.link.send(Request::Buffering(s.report(state.pos, true)));
            }
            return;
        }
        if s.stall.observe(false, now) == Some(StallNews::Ended) {
            s.link.send(Request::Ready(s.report(state.pos, !state.paused)));
        }

        // playing: stays with the group
        let Some(t) = s.timeline.filter(|_| !state.paused && !state.seeking) else { return };
        let (clock, target) = (s.link.now(), t.position_at(s.link.now()));
        if clock < t.at + 500 || (state.duration > 0. && target > state.duration - 2.) {
            return;
        }
        let (drift, deadband) = (target - state.pos, s.link.deadband());
        match correction(drift, s.speed, deadband) {
            Correction::Speed(_) => {
                let speed = catch_up_speed(drift, s.speed, deadband);
                if speed != s.speed {
                    s.speed = speed;
                    m.set_f64("speed", speed);
                }
            }
            Correction::Seek if s.caught_up.elapsed() > SEEK_EVERY => self.seek_for_group(target, cx),
            Correction::Seek => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::syncplay::deadband;

    #[test]
    fn catching_up_goes_by_steps_that_are_held() {
        // starts beyond 0.12 s, and faster when far
        assert_eq!(catch_up_speed(0.1, 1., DEADBAND), 1.);
        assert_eq!(catch_up_speed(0.2, 1., DEADBAND), 1.02);
        assert_eq!(catch_up_speed(-0.2, 1., DEADBAND), 0.98);
        assert_eq!(catch_up_speed(1., 1., DEADBAND), 1.05);
        assert_eq!(catch_up_speed(-1., 1., DEADBAND), 0.95);
        // held below what started it
        assert_eq!(catch_up_speed(0.3, 1.05, DEADBAND), 1.05);
        assert_eq!(catch_up_speed(0.1, 1.05, DEADBAND), 1.02);
        assert_eq!(catch_up_speed(0.05, 1.02, DEADBAND), 1.02);
        assert_eq!(catch_up_speed(0.02, 1.02, DEADBAND), 1.);
        // past the group: not dragged on in the wrong direction
        assert_eq!(catch_up_speed(-0.05, 1.02, DEADBAND), 1.);
        assert_eq!(catch_up_speed(-0.2, 1.02, DEADBAND), 0.98);
    }

    #[test]
    fn a_drift_is_made_up_for_with_few_changes_of_speed() {
        let (mut drift, mut speed, mut changes) = (0.8f64, 1f64, 0);
        for i in 0..400 {
            // (the position is measured to a frame or so)
            let measured = drift + if i % 2 == 0 { 0.02 } else { -0.02 };
            let next = catch_up_speed(measured, speed, DEADBAND);
            changes += (next != speed) as u32;
            speed = next;
            drift -= (speed - 1.) * 0.15;
        }
        assert_eq!((speed, changes), (1., 3)); // 1.05, 1.02, 1
        assert!(drift.abs() < 0.12);
    }

    #[test]
    fn a_distant_server_does_not_make_the_speed_flutter() {
        for rtt in [80, 150, 300] {
            let band = deadband(rtt);
            // the clock is wrong by all it can be, and the measures move around it
            let error = rtt as f64 / 2000.;
            for i in 0..400 {
                let measured = error + if i % 2 == 0 { 0.03 } else { -0.03 };
                assert_eq!(catch_up_speed(measured, 1., band), 1., "{rtt}");
            }
            // a real drift is still made up for, in few steps
            let (mut drift, mut speed, mut changes) = (1.5f64, 1f64, 0);
            for i in 0..800 {
                let measured = drift + if i % 2 == 0 { 0.02 } else { -0.02 };
                let next = catch_up_speed(measured, speed, band);
                changes += (next != speed) as u32;
                speed = next;
                drift -= (speed - 1.) * 0.15;
            }
            assert_eq!((speed, changes), (1., 3), "{rtt}");
            assert!(drift.abs() < band / 2., "{rtt}: {drift}");
        }
    }

    #[test]
    fn only_a_wait_that_lasts_stops_the_group() {
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut stall = Stall::default();
        // hiccups of a remote connection: they do not add up
        for i in 0..5 {
            let began = t + ms(i * 2500);
            assert_eq!(stall.observe(true, began), None);
            assert_eq!(stall.observe(true, began + ms(2300)), None);
            assert_eq!(stall.observe(false, began + ms(2400)), None);
        }
        // a real one: told once, then over once
        let t = t + ms(20_000);
        assert_eq!(stall.observe(true, t), None);
        assert_eq!(stall.observe(true, t + STALL), Some(StallNews::Began));
        assert_eq!(stall.observe(true, t + ms(9000)), None);
        assert_eq!(stall.observe(false, t + ms(9100)), Some(StallNews::Ended));
        assert_eq!(stall.observe(false, t + ms(9200)), None);
    }

    #[test]
    fn a_slow_launch_is_given_time() {
        let t = Instant::now();
        for secs in [0, 11, 25, 30] {
            assert!(!launch_expired(t, t + Duration::from_secs(secs)), "{secs}");
        }
        assert!(launch_expired(t, t + Duration::from_secs(31)));
    }

    #[test]
    fn news_of_the_group_are_worded() {
        use crate::i18n::{UiLang, tests::with_lang};
        let alice = || Some("Alice".to_string());
        let ticks = to_ticks(4350.);
        for (notice, fr, en) in [
            (Notice::Joined("Alice".into()), "Alice a rejoint", "Alice joined"),
            (Notice::Left("Bob".into()), "Bob a quitté", "Bob left"),
            (Notice::Waiting, "En attente du groupe…", "Waiting for group…"),
            (Notice::Paused { by: alice() }, "Alice a mis en pause", "Alice paused"),
            (Notice::Paused { by: None }, "Pause du groupe", "Group paused"),
            (Notice::Resumed { by: alice() }, "Alice a repris", "Alice resumed"),
            (Notice::Resumed { by: None }, "Reprise", "Resumed"),
            (Notice::Sought { by: alice(), ticks }, "Alice → 01:12:30", "Alice → 01:12:30"),
            (Notice::Sought { by: None, ticks }, "Saut → 01:12:30", "Jump → 01:12:30"),
        ] {
            with_lang(UiLang::French, || assert_eq!(notice_text(&notice), fr));
            with_lang(UiLang::English, || assert_eq!(notice_text(&notice), en));
        }
        assert_eq!(clock(to_ticks(750.)), "12:30");
    }

    #[test]
    fn avatars_show_initials() {
        assert_eq!(["alice", "Alice Martin", "élo d'arc x", ""].map(initials), ["A", "AM", "ÉD", ""]);
    }

    #[test]
    fn only_the_leader_of_a_group_goes_on_by_itself() {
        assert!(drives(false, false)); // alone
        assert!(drives(false, true)); // left the title of the group
        assert!(drives(true, true));
        assert!(!drives(true, false));
    }
}
