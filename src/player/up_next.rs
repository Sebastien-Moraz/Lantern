//! "Épisode suivant" card at the end of an episode: when it shows and its countdown.

use crate::jellyfin::MediaSegment;

/// Seconds counted down before the next episode starts.
pub(super) const COUNTDOWN: f64 = 10.;

/// When the card shows, and what its countdown leads to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Trigger {
    /// Credits run to the end of the file from this position: the next episode replaces them.
    Credits(f64),
    /// Nothing says where the episode ends: the last seconds before this position (the end of
    /// the file) are counted down but played, the end itself starts the next episode.
    End(f64),
}

impl Trigger {
    /// Credits followed by a scene do not count: the next episode would cut it off ("Passer
    /// le générique" leads to it).
    pub(super) fn new(duration: f64, segments: &[MediaSegment]) -> Option<Self> {
        if duration <= 0. {
            return None;
        }
        let credits = segments.iter().find(|s| s.kind == "Outro" && s.start() < duration && s.end() >= duration - 3.);
        Some(credits.map_or(Self::End(duration), |s| Self::Credits(s.start())))
    }

    /// Position from which the card shows.
    fn start(self) -> f64 {
        match self {
            Self::Credits(start) => start,
            Self::End(end) => (end - COUNTDOWN).max(0.),
        }
    }
}

/// State of the card for the episode being played (a new one for each playback).
#[derive(Debug, Default)]
pub(super) struct UpNext {
    visible: bool,
    elapsed: f64,
    /// "Annuler": nothing starts by itself for this episode.
    cancelled: bool,
    /// The next episode has been asked for.
    started: bool,
}

impl UpNext {
    /// `trigger`: `None` when nothing may follow (no next episode,
    /// preference off). `running`: the video is playing, the countdown advances by `dt`.
    /// Returns `true` once, when the next episode must start.
    pub(super) fn tick(&mut self, pos: f64, trigger: Option<Trigger>, dt: f64, running: bool) -> bool {
        let trigger = trigger.filter(|t| !self.cancelled && !self.started && pos >= t.start());
        self.visible = trigger.is_some();
        let Some(trigger) = trigger else {
            self.elapsed = 0.; // seeking back: the countdown starts over
            return false;
        };
        if let Trigger::End(end) = trigger {
            // (time of the video, whatever the speed: 0 is shown when it ends)
            self.elapsed = (COUNTDOWN - (end - pos)).clamp(0., COUNTDOWN);
            return false;
        }
        if running {
            self.elapsed += dt;
        }
        if self.elapsed < COUNTDOWN {
            return false;
        }
        self.start();
        true
    }

    pub(super) fn visible(&self) -> bool {
        self.visible
    }

    /// Whole seconds left, as displayed (10 → 0).
    pub(super) fn seconds_left(&self) -> u32 {
        (COUNTDOWN - self.elapsed).ceil().max(0.) as u32
    }

    /// Part of the countdown gone by (0..1).
    pub(super) fn fraction(&self) -> f32 {
        (self.elapsed / COUNTDOWN).clamp(0., 1.) as f32
    }

    pub(super) fn cancel(&mut self) {
        self.cancelled = true;
        self.visible = false;
    }

    /// The next episode is asked for (card, button or remote control).
    pub(super) fn start(&mut self) {
        self.started = true;
        self.visible = false;
    }

    /// The file has ended: may the next episode follow?
    pub(super) fn follows_end(&self) -> bool {
        !self.cancelled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::TICKS_PER_SEC;

    fn segment(kind: &str, start: f64, end: f64) -> MediaSegment {
        MediaSegment {
            kind: kind.into(),
            start_ticks: (start * TICKS_PER_SEC) as i64,
            end_ticks: (end * TICKS_PER_SEC) as i64,
        }
    }

    #[test]
    fn shows_at_the_final_credits_otherwise_in_the_last_seconds() {
        let trigger_start = |duration, segments: &[_]| Trigger::new(duration, segments).map(Trigger::start);
        assert_eq!(trigger_start(1200., &[segment("Outro", 1100., 1199.)]), Some(1100.));
        assert_eq!(trigger_start(1200., &[]), Some(1190.));
        // a scene follows the credits: not cut off
        assert_eq!(trigger_start(1200., &[segment("Outro", 1100., 1150.)]), Some(1190.));
        assert_eq!(trigger_start(1200., &[segment("Intro", 10., 1200.)]), Some(1190.));
        assert_eq!(trigger_start(8., &[]), Some(0.));
        assert_eq!(trigger_start(0., &[]), None);
    }

    const CREDITS: Option<Trigger> = Some(Trigger::Credits(100.));

    #[test]
    fn without_credits_the_last_seconds_are_played_to_the_end() {
        let end = Trigger::new(1200., &[]);
        let mut u = UpNext::default();
        assert!(!u.tick(1189.9, end, 0.15, true));
        assert!(!u.visible());
        assert!(!u.tick(1190., end, 0.15, true));
        assert_eq!((u.visible(), u.seconds_left()), (true, 10));
        // slowed down, or a long wait: only the position counts
        assert!(!u.tick(1195., end, 60., true));
        assert_eq!(u.seconds_left(), 5);
        assert!(!u.tick(1200., end, 60., true));
        assert_eq!((u.visible(), u.seconds_left()), (true, 0));
        assert!(u.follows_end());
        u.cancel();
        assert!(!u.tick(1199., end, 0.15, true));
        assert!(!u.visible() && !u.follows_end());
    }

    #[test]
    fn counts_down_while_playing_and_starts_once() {
        let mut u = UpNext::default();
        assert!(!u.tick(100., CREDITS, 0., true));
        assert!(u.visible());
        assert_eq!(u.seconds_left(), 10);
        assert!(!u.tick(101., CREDITS, 4., true));
        assert!(!u.tick(101., CREDITS, 60., false)); // paused
        assert_eq!(u.seconds_left(), 6);
        assert!(u.tick(107., CREDITS, 6., true));
        assert!(!u.visible());
        assert!(!u.tick(108., CREDITS, 20., true));
    }

    #[test]
    fn seeking_back_hides_the_card_and_restarts_the_countdown() {
        let mut u = UpNext::default();
        u.tick(105., CREDITS, 7., true);
        u.tick(50., CREDITS, 1., true);
        assert!(!u.visible());
        u.tick(100., CREDITS, 0., true);
        assert_eq!(u.seconds_left(), 10);
    }

    #[test]
    fn cancelling_lasts_for_the_whole_episode() {
        let mut u = UpNext::default();
        u.tick(105., CREDITS, 1., true);
        assert!(u.follows_end());
        u.cancel();
        assert!(!u.visible() && !u.follows_end());
        u.tick(50., CREDITS, 1., true);
        assert!(!u.tick(105., CREDITS, 30., true));
        assert!(!u.visible());
    }

    #[test]
    fn nothing_without_a_trigger_and_the_end_still_follows() {
        let mut u = UpNext::default();
        assert!(!u.tick(105., None, 30., true));
        assert!(!u.visible());
        assert!(u.follows_end()); // the preference is checked by the player
    }
}
