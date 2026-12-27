//! Small writes on disk, done one after the other away from the interface's thread.

use std::sync::mpsc::{Sender, channel};

type Job = Box<dyn FnOnce() + Send>;

pub(super) struct Disk(Sender<Job>);

impl Disk {
    pub(super) fn new() -> Self {
        let (queue, waiting) = channel::<Job>();
        let _ = std::thread::Builder::new().name("disk".into()).spawn(move || waiting.iter().for_each(|job| job()));
        Self(queue)
    }

    /// Returns at once; `job` runs after those asked before.
    pub(super) fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.0.send(Box::new(job));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_keep_their_order() {
        let disk = Disk::new();
        let (tx, done) = channel();
        for i in 0..20 {
            let tx = tx.clone();
            disk.run(move || tx.send(i).unwrap());
        }
        drop(tx);
        assert_eq!(done.iter().collect::<Vec<_>>(), (0..20).collect::<Vec<_>>());
    }
}
