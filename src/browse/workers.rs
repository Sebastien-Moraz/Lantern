//! Threads for the blocking work of the catalogue (requests, search on the network, warm-up):
//! GPUI's own pool only has a few threads, that a server slow to answer would all hold while
//! the interface needs them.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use futures::channel::oneshot;

/// Threads at most: nearly always waiting for the server.
const MAX_THREADS: usize = 8;
/// A thread with nothing to do for this long ends.
const IDLE: Duration = Duration::from_secs(30);

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    threads: usize,
    /// Threads waiting for a job.
    idle: usize,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Clone, Default)]
pub struct Workers(Arc<Shared>);

impl Workers {
    /// Runs `job` on one of the threads, in the order of the calls. The receiver gives its
    /// result, an error if it panicked; dropping it does not stop the job.
    pub fn run<R: Send + 'static>(&self, job: impl FnOnce() -> R + Send + 'static) -> oneshot::Receiver<R> {
        let (sender, receiver) = oneshot::channel();
        let mut queue = self.0.queue();
        queue.jobs.push_back(Box::new(move || {
            let _ = sender.send(job());
        }));
        if queue.idle < queue.jobs.len() && queue.threads < MAX_THREADS {
            queue.threads += 1;
            let shared = self.0.clone();
            if std::thread::Builder::new().name("catalogue".into()).spawn(move || work(&shared)).is_err() {
                queue.threads -= 1;
            }
        }
        drop(queue);
        self.0.wake.notify_one();
        receiver
    }
}

fn work(shared: &Shared) {
    let mut queue = shared.queue();
    loop {
        if let Some(job) = queue.jobs.pop_front() {
            drop(queue);
            // (a panic only loses its own job, not the thread)
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            queue = shared.queue();
            continue;
        }
        queue.idle += 1;
        let (back, wait) = shared.wake.wait_timeout(queue, IDLE).unwrap_or_else(|e| e.into_inner());
        queue = back;
        queue.idle -= 1;
        if wait.timed_out() && queue.jobs.is_empty() {
            queue.threads -= 1;
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn jobs_all_run_on_a_bounded_number_of_threads() {
        let workers = Workers::default();
        let running = Arc::new((AtomicUsize::new(0), AtomicUsize::new(0)));
        let answers: Vec<_> = (0..40)
            .map(|i| {
                let running = running.clone();
                workers.run(move || {
                    let now = running.0.fetch_add(1, Ordering::SeqCst) + 1;
                    running.1.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(5));
                    running.0.fetch_sub(1, Ordering::SeqCst);
                    i
                })
            })
            .collect();
        let answers: Vec<i32> = answers.into_iter().map(|r| block_on(r).unwrap()).collect();
        assert_eq!(answers, (0..40).collect::<Vec<_>>());
        assert!((2..=MAX_THREADS).contains(&running.1.load(Ordering::SeqCst)));
        assert!(workers.0.queue().threads <= MAX_THREADS);
    }

    #[test]
    fn a_panic_only_loses_its_own_job() {
        let workers = Workers::default();
        for _ in 0..MAX_THREADS + 1 {
            assert!(block_on(workers.run(|| panic!("expected by the test"))).is_err());
        }
        assert_eq!(block_on(workers.run(|| 7)), Ok(7));
    }
}
