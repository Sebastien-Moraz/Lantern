//! Playback reports sent to the server, in their order, from a single thread.
//!
//! Sent from several threads, the "stopped" of one stream could arrive after the "started"
//! of the next one (quality change, next episode), and wipe out what is kept on disk for it.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::jellyfin::{Client, PlaybackReport, pending};

/// Called once the server has answered; `true` if it knows about the end of the playback.
type Done = Box<dyn FnOnce(bool) + Send>;

enum Event {
    Started,
    Progress,
    /// `transcoded`: the server's conversion is stopped too.
    Stopped {
        transcoded: bool,
        done: Done,
    },
}

struct Job {
    client: Client,
    report: PlaybackReport,
    event: Event,
}

enum Message {
    Send(Job),
    /// Dropped when its turn comes: everything asked before has been sent.
    Flush(#[allow(dead_code)] Sender<()>),
}

/// Session (`play_session_id`) of the report kept on disk by `pending`.
#[derive(Default)]
struct Kept(Mutex<Option<String>>);

impl Kept {
    fn keep(&self, session: &str, save: impl FnOnce()) {
        let mut kept = self.0.lock().unwrap();
        *kept = Some(session.to_string());
        save();
    }

    /// The server knows how `session` ended: `clear` runs unless another one is kept by now.
    fn settle(&self, session: &str, clear: impl FnOnce()) {
        let mut kept = self.0.lock().unwrap();
        if kept.as_deref() == Some(session) {
            *kept = None;
            clear();
        }
    }
}

pub(super) struct Reports {
    queue: Sender<Message>,
    kept: Arc<Kept>,
}

impl Reports {
    pub(super) fn new() -> Self {
        let (queue, waiting) = channel();
        let kept = Arc::new(Kept::default());
        let k = kept.clone();
        let _ = std::thread::Builder::new().name("reports".into()).spawn(move || work(waiting, |job| send(job, &k)));
        Self { queue, kept }
    }

    /// Keeps the report on disk (or, without `on_disk`, nothing at all): sent at the next
    /// launch if the app is killed.
    pub(super) fn keep(&self, client: &Client, report: &PlaybackReport, on_disk: bool) {
        self.kept.keep(&report.play_session_id, || {
            if on_disk { pending::save(client.session(), report) } else { pending::clear() }
        });
    }

    pub(super) fn started(&self, client: &Client, report: &PlaybackReport) {
        self.push(client, report, Event::Started);
    }

    pub(super) fn progress(&self, client: &Client, report: &PlaybackReport) {
        self.push(client, report, Event::Progress);
    }

    pub(super) fn stopped(
        &self,
        client: &Client,
        report: &PlaybackReport,
        transcoded: bool,
        done: impl FnOnce(bool) + Send + 'static,
    ) {
        self.push(client, report, Event::Stopped { transcoded, done: Box::new(done) });
    }

    /// `done` is dropped once everything asked so far has been sent.
    pub(super) fn flush(&self, done: Sender<()>) {
        let _ = self.queue.send(Message::Flush(done));
    }

    fn push(&self, client: &Client, report: &PlaybackReport, event: Event) {
        let _ = self.queue.send(Message::Send(Job { client: client.clone(), report: report.clone(), event }));
    }
}

/// A progress report followed by a newer one of the same playback says nothing any more
/// (they pile up while the server does not answer).
fn outdated(job: &Job, next: &VecDeque<Message>) -> bool {
    let same = |m: &Message| matches!(m, Message::Send(j) if j.report.play_session_id == job.report.play_session_id);
    matches!(job.event, Event::Progress) && next.iter().any(same)
}

fn work(waiting: Receiver<Message>, send: impl Fn(Job)) {
    let mut queue = VecDeque::new();
    loop {
        queue.extend(waiting.try_iter());
        let Some(message) = queue.pop_front().or_else(|| waiting.recv().ok()) else { return };
        if let Message::Send(job) = message {
            queue.extend(waiting.try_iter());
            if !outdated(&job, &queue) {
                send(job);
            }
        }
    }
}

fn send(job: Job, kept: &Kept) {
    let Job { client, report, event } = job;
    match event {
        Event::Started => {
            if let Err(e) = client.report_start(&report) {
                eprintln!("Jellyfin: {e}");
            }
        }
        Event::Progress => {
            let _ = client.report_progress(&report);
        }
        Event::Stopped { transcoded, done } => {
            let known = client.report_stopped(&report).is_ok();
            if known {
                kept.settle(&report.play_session_id, pending::clear);
            }
            if transcoded {
                client.stop_transcoding(&report.play_session_id);
            }
            done(known);
        }
    }
}

/// Waits until every sender of `done` is gone, `deadline` at the latest. `false`: too late.
pub(super) fn wait_until(done: &Receiver<()>, deadline: Instant) -> bool {
    use std::sync::mpsc::RecvTimeoutError;
    loop {
        match done.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(()) => {}
            Err(RecvTimeoutError::Disconnected) => return true,
            Err(RecvTimeoutError::Timeout) => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn message(session: &str, ticks: i64, event: Event) -> Message {
        let report =
            PlaybackReport { play_session_id: session.into(), position_ticks: ticks, ..PlaybackReport::default() };
        Message::Send(Job { client: Client::new(Default::default()), report, event })
    }

    fn stop() -> Event {
        Event::Stopped { transcoded: false, done: Box::new(|_| {}) }
    }

    #[test]
    fn reports_are_sent_in_order_without_the_outdated_progress() {
        let (queue, waiting) = channel();
        for m in [
            message("a", 0, Event::Started),
            message("a", 1, Event::Progress),
            message("a", 2, Event::Progress),
            message("a", 3, stop()),
            message("b", 0, Event::Started),
            message("b", 1, Event::Progress),
            message("b", 2, Event::Progress),
        ] {
            queue.send(m).unwrap();
        }
        let (flushed, done) = channel();
        queue.send(Message::Flush(flushed)).unwrap();
        drop(queue);
        let sent = std::cell::RefCell::new(Vec::new());
        work(waiting, |j| {
            let kind = match j.event {
                Event::Started => "start",
                Event::Progress => "progress",
                Event::Stopped { .. } => "stop",
            };
            sent.borrow_mut().push((j.report.play_session_id, kind, j.report.position_ticks));
        });
        let expected = [("a", "start", 0), ("a", "stop", 3), ("b", "start", 0), ("b", "progress", 2)];
        assert_eq!(sent.into_inner(), expected.map(|(s, k, t)| (s.to_string(), k, t)));
        assert!(wait_until(&done, Instant::now()));
    }

    #[test]
    fn the_end_of_a_playback_does_not_clear_the_report_of_the_next_one() {
        let (kept, cleared) = (Kept::default(), std::cell::Cell::new(0));
        let clear = || cleared.set(cleared.get() + 1);
        kept.keep("a", || {});
        kept.keep("b", || {});
        kept.settle("a", clear);
        assert_eq!(cleared.get(), 0);
        kept.settle("b", clear);
        assert_eq!(cleared.get(), 1);
        kept.settle("b", clear); // already done
        assert_eq!(cleared.get(), 1);
    }

    #[test]
    fn quitting_waits_for_the_requests_but_not_past_the_deadline() {
        let (busy, done) = channel::<()>();
        let start = Instant::now();
        assert!(!wait_until(&done, start + Duration::from_millis(30)));
        assert!(start.elapsed() < Duration::from_secs(5));
        drop(busy);
        assert!(wait_until(&done, Instant::now() + Duration::from_secs(60)));
    }
}
