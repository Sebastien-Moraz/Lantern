//! Download of a title's original file, going on where it was after a cut.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{Client, Result};
use crate::i18n::tr;

/// Longest wait for the next bytes of a download before looking at whether it was given up.
const DOWNLOAD_READ: Duration = Duration::from_secs(5);
/// A connection silent for that long is given up: the download goes on from where it was with
/// another request.
const DOWNLOAD_IDLE: Duration = Duration::from_secs(60);
/// Requests in a row that may bring nothing before a download is given up (about a minute).
const DOWNLOAD_ATTEMPTS: u32 = 9;

/// Why a request of a download ended before the end of the file.
enum Interrupted {
    /// Network or server trouble: worth another request.
    Cut(String),
    Fatal(String),
}

/// Is it only that nothing arrived during `DOWNLOAD_READ`? The answer can still be read.
fn is_read_timeout(e: &std::io::Error) -> bool {
    use std::io::ErrorKind;
    matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted)
        || matches!(
            e.get_ref().and_then(|e| e.downcast_ref::<ureq::Error>()),
            Some(ureq::Error::Timeout(ureq::Timeout::PerRead))
        )
}

/// Start and total size told by a `Content-Range` header ("bytes 100-199/200").
fn content_range(header: &str) -> Option<(u64, u64)> {
    let (range, total) = header.trim().strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.parse().ok()?, total.parse().ok()?))
}

impl Client {
    /// Downloads the original file of a version into `out` (empty) and returns its size. The
    /// server refuses a user who is not allowed to download. A version is an item of its own for
    /// the server, with the id of its source. Goes on where it was after a cut. `progress` is told the bytes received and the total, `stop`
    /// gives up. Blocking, for as long as it takes.
    pub fn download(
        &self,
        source_id: &str,
        out: &mut std::fs::File,
        progress: &dyn Fn(u64, Option<u64>),
        stop: &AtomicBool,
    ) -> Result<u64> {
        let url = self.url(&format!("/Items/{source_id}/Download"));
        let (mut done, mut total, mut failures) = (0, None, 0);
        loop {
            let before = done;
            match self.download_from(&url, out, &mut done, &mut total, progress, stop) {
                Ok(()) => return Ok(done),
                Err(Interrupted::Fatal(e)) => return Err(e),
                Err(Interrupted::Cut(e)) => {
                    failures = if done > before { 0 } else { failures + 1 };
                    if failures >= DOWNLOAD_ATTEMPTS {
                        return Err(e);
                    }
                    let until = std::time::Instant::now() + Duration::from_millis(100 << failures);
                    while std::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
    }

    /// One request of `download`, from the byte `done` on. `Ok` once the file is complete.
    fn download_from(
        &self,
        url: &str,
        out: &mut std::fs::File,
        done: &mut u64,
        total: &mut Option<u64>,
        progress: &dyn Fn(u64, Option<u64>),
        stop: &AtomicBool,
    ) -> std::result::Result<(), Interrupted> {
        use std::io::{Read, Seek, Write};
        let stopped = || match stop.load(Ordering::Relaxed) {
            true => Err(Interrupted::Fatal(tr("téléchargement annulé", "download canceled").into())),
            false => Ok(()),
        };
        let disk = |e: std::io::Error| Interrupted::Fatal(trf!("écriture impossible : {e}", "could not write: {e}"));
        stopped()?;
        let mut req = self
            .0
            .agent
            .get(url)
            .header("Authorization", self.auth_header())
            .header("Accept-Encoding", "identity")
            .config()
            .timeout_global(None)
            .timeout_per_read(Some(DOWNLOAD_READ))
            .build();
        if *done > 0 {
            req = req.header("Range", format!("bytes={done}-"));
        }
        let mut resp = req.call().map_err(|e| Interrupted::Cut(e.to_string()))?;
        let code = resp.status().as_u16();
        Self::check(&mut resp, tr("téléchargement", "download")).map_err(|e| match code {
            400..500 => Interrupted::Fatal(e),
            _ => Interrupted::Cut(e),
        })?;
        let header = |name: &str| resp.headers().get(name).and_then(|v| v.to_str().ok());
        let size = if code == 206 {
            let range = header("Content-Range").and_then(content_range).filter(|(start, _)| *start == *done);
            Some(
                range
                    .ok_or_else(|| {
                        Interrupted::Fatal(
                            tr("réponse inattendue du serveur", "unexpected answer from the server").into(),
                        )
                    })?
                    .1,
            )
        } else {
            // the whole file (also from a server that ignores the range): from the start
            *done = 0;
            out.set_len(0).and_then(|_| out.rewind()).map_err(disk)?;
            header("Content-Length").and_then(|v| v.parse().ok())
        };
        if total.is_some() && size.is_some() && *total != size {
            return Err(Interrupted::Fatal(
                tr("le fichier a changé sur le serveur", "the file has changed on the server").into(),
            ));
        }
        *total = size.or(*total);
        progress(*done, *total);
        let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
        let mut buf = vec![0; 256 << 10];
        let mut heard = std::time::Instant::now();
        loop {
            stopped()?;
            let n = match reader.read(&mut buf) {
                Ok(n) => n,
                Err(e) if is_read_timeout(&e) && heard.elapsed() < DOWNLOAD_IDLE => continue,
                Err(e) => return Err(Interrupted::Cut(e.to_string())),
            };
            heard = std::time::Instant::now();
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(disk)?;
            *done += n as u64;
            progress(*done, *total);
        }
        match *total {
            Some(t) if *done < t => {
                Err(Interrupted::Cut(tr("connexion au serveur interrompue", "connection to the server lost").into()))
            }
            Some(t) if *done > t => {
                Err(Interrupted::Fatal(tr("réponse inattendue du serveur", "unexpected answer from the server").into()))
            }
            _ => Ok(()),
        }
    }
}
