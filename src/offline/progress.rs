//! What was watched: recorded here first, then settled with the server.

use super::{Download, Offline, Progress, now};
use crate::jellyfin::{Client, Item, PlaybackReport, Session, TICKS_PER_SEC};

/// Part of a title after which it counts as watched (Jellyfin's default).
const PLAYED_FROM: f64 = 0.9;
/// Titles asked of the server at once.
const SYNC_BATCH: usize = 100;

/// How far a title was watched, to be put in the list.
#[derive(Clone)]
pub(super) struct Mark {
    session: (String, String),
    item_id: String,
    progress: Progress,
}

impl Mark {
    pub(super) fn concerns(&self, d: &Download) -> bool {
        d.server == self.session.0 && d.user_id == self.session.1 && d.item.id == self.item_id
    }

    pub(super) fn apply(&self, list: &mut [Download]) {
        for d in list.iter_mut().filter(|d| self.concerns(d)) {
            (d.local_position_ticks, d.local_played, d.watched_at) =
                (self.progress.position_ticks, self.progress.played, self.progress.watched_at);
            d.dirty = true;
        }
    }
}

/// Position to keep and watched mark, for a playback stopped at `position` seconds.
fn progress_at(position: f64, duration: f64) -> (i64, bool) {
    if duration > 0. && position >= duration * PLAYED_FROM {
        (0, true)
    } else {
        ((position * TICKS_PER_SEC) as i64, false)
    }
}

/// Unix time of a date of the server ("2026-01-31T18:05:09.123Z", or with an offset).
pub(super) fn unix_time(date: &str) -> Option<u64> {
    u64::try_from(crate::jellyfin::syncplay::parse_utc(date)?.div_euclid(1000)).ok()
}

impl Offline {
    // ------------------------------------------------------------ what was watched

    /// Title being played from here (`None`: no longer).
    pub fn set_playing(&self, item_id: Option<&str>) {
        self.state().playing = item_id.map(str::to_string);
    }

    /// A playback of a downloaded title is at `position` (seconds, as `duration`). Written on
    /// disk at once, to be sent to the server until `mark_synced` is given what is returned.
    pub fn record(&self, session: &Session, item_id: &str, position: f64, duration: f64) -> Option<Progress> {
        // (not started: this says nothing, and must not erase what was known)
        if position < 1. {
            return None;
        }
        let (ticks, played) = progress_at(position, duration);
        self.set_progress(session, item_id, ticks, played)
    }

    /// Marks a downloaded title as watched or not, from the start. Shown at once, written on
    /// disk just after, by another thread (`shutdown` waits for it).
    pub fn record_played(&self, session: &Session, item_id: &str, played: bool) -> Option<Progress> {
        let mark = self.mark(session, item_id, 0, played)?;
        {
            let mut state = self.state();
            mark.apply(&mut state.downloads);
            state.pending.push(mark.clone());
        }
        let this = self.clone();
        if std::thread::Builder::new().name("offline-index".into()).spawn(move || this.flush()).is_err() {
            self.flush();
        }
        Some(mark.progress)
    }

    /// The mark to put on a title, if it is among the downloads.
    pub(super) fn mark(&self, session: &Session, item_id: &str, ticks: i64, played: bool) -> Option<Mark> {
        let mark = Mark {
            session: (session.server.clone(), session.user_id.clone()),
            item_id: item_id.into(),
            progress: Progress { position_ticks: ticks, played, watched_at: now() },
        };
        self.state().downloads.iter().any(|d| mark.concerns(d)).then_some(mark)
    }

    fn set_progress(&self, session: &Session, item_id: &str, ticks: i64, played: bool) -> Option<Progress> {
        let mark = self.mark(session, item_id, ticks, played)?;
        if let Err(e) = self.change(|list| mark.apply(list)) {
            eprintln!("Offline progress not saved: {e}");
        }
        Some(mark.progress)
    }

    /// The server knows `progress`; what was watched since still has to be sent.
    pub fn mark_synced(&self, session: &Session, item_id: &str, progress: &Progress) {
        self.settle(session, item_id, progress, None);
    }

    /// `progress` is settled with the server, whose own state replaces it if it is given.
    fn settle(&self, session: &Session, item_id: &str, progress: &Progress, server: Option<(i64, bool)>) {
        let concerned = |d: &Download| {
            d.of(session)
                && d.item.id == item_id
                && d.progress() == *progress
                && (d.dirty || server.is_some_and(|s| s != (d.local_position_ticks, d.local_played)))
        };
        if !self.state().downloads.iter().any(concerned) {
            return;
        }
        let r = self.change(|list| {
            for d in list.iter_mut().filter(|d| concerned(d)) {
                d.dirty = false;
                if let Some((ticks, played)) = server {
                    (d.local_position_ticks, d.local_played) = (ticks, played);
                }
            }
            list.retain(|d| !d.deleted || d.dirty);
        });
        if let Err(e) = r {
            eprintln!("Offline progress not saved: {e}");
        }
    }

    /// Something watched here is still to be sent for this account.
    pub fn has_unsent(&self, session: &Session) -> bool {
        self.state().downloads.iter().any(|d| d.of(session) && d.dirty)
    }

    /// Shows in `item` what was watched here and the server does not know yet.
    pub fn overlay(&self, session: &Session, item: &mut Item) {
        let state = self.state();
        if let Some(d) = state.downloads.iter().find(|d| d.dirty && d.of(session) && d.item.id == item.id) {
            d.show_progress(item);
        }
    }

    /// Sends the server what was watched without it, and learns what was watched elsewhere.
    /// Of the two, the last playback wins. Fails if the server cannot be reached: everything
    /// not sent is kept for the next time.
    pub fn sync(&self, client: &Client) -> Result<(), String> {
        let session = client.session();
        let mut known: Vec<(String, String, Progress, bool)> = Vec::new();
        {
            let state = self.state();
            for d in state.downloads.iter().filter(|d| d.of(session) && state.playing.as_ref() != Some(&d.item.id)) {
                if !known.iter().any(|k| k.0 == d.item.id) {
                    known.push((d.item.id.clone(), d.source_id.clone(), d.progress(), d.dirty));
                }
            }
        }
        let mut failed = Ok(());
        for batch in known.chunks(SYNC_BATCH) {
            let ids: Vec<String> = batch.iter().map(|k| k.0.clone()).collect();
            let items = client.items(&ids)?;
            for (id, source_id, progress, dirty) in batch {
                // (gone from the library, perhaps only for a moment)
                let Some(item) = items.iter().find(|i| i.id == *id) else { continue };
                let data = item.user_data.clone().unwrap_or_default();
                let elsewhere = data.last_played_date.as_deref().and_then(unix_time);
                if *dirty && elsewhere.is_none_or(|t| t <= progress.watched_at) {
                    match send(client, id, source_id, progress) {
                        Ok(()) => self.mark_synced(session, id, progress),
                        Err(e) => failed = Err(e), // (perhaps only this one)
                    }
                } else {
                    self.settle(session, id, progress, Some((data.playback_position_ticks, data.played)));
                }
            }
        }
        failed
    }
}

/// Tells the server how far a title was watched.
fn send(client: &Client, item_id: &str, source_id: &str, progress: &Progress) -> Result<(), String> {
    if progress.played || progress.position_ticks == 0 {
        return client.set_played(item_id, progress.played);
    }
    client.report_stopped(&PlaybackReport {
        item_id: item_id.into(),
        media_source_id: source_id.into(),
        play_session_id: Client::new_play_session_id(),
        position_ticks: progress.position_ticks,
        can_seek: true,
        play_method: "DirectPlay".into(),
        ..Default::default()
    })
}
