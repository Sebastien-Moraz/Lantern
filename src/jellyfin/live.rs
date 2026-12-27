//! Server news: Jellyfin's WebSocket (`/socket`) tells as soon as the library changes
//! (new series, episodes) or the user's data does (watched marks, resume points, from
//! this device or another one). The catalogue then catches up at once instead of at the
//! next minute. It also brings the commands of another Jellyfin client (web, phone) that
//! drives this one, and the ones of the SyncPlay group it is in: see `RemoteCommand`.
//!
//! A small WebSocket client of its own, on the TLS already used by `ureq`: one text
//! message from time to time does not justify another library. It runs in its own
//! thread, connects again after a cut, and only raises flags and queues commands, both read by
//! the interface.

use super::{Client, Session, SyncPlayCommand, SyncPlayGroupUpdate, TICKS_PER_SEC};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Messages that change what the catalogue shows.
const CHANGES: &[&str] = &["LibraryChanged", "UserDataChanged"];

/// What another Jellyfin client asks this one to do.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteCommand {
    PlayPause,
    Pause,
    Unpause,
    Stop,
    /// Position in seconds.
    Seek(f64),
    NextTrack,
    /// Plays an item of the server from `start_secs`.
    Play {
        item_id: String,
        start_secs: f64,
    },
    /// Command for every player of the SyncPlay group.
    SyncPlay(SyncPlayCommand),
    /// News of the SyncPlay group.
    SyncPlayUpdate(SyncPlayGroupUpdate),
    /// The connection is back after a cut: what the group did meanwhile is unknown.
    Reconnected,
}

pub struct Live {
    stop: Arc<AtomicBool>,
    changed: Arc<AtomicBool>,
    connected: Arc<AtomicBool>,
    commands: mpsc::Receiver<RemoteCommand>,
}

impl Live {
    pub fn start(session: &Session) -> Live {
        let (sender, commands) = mpsc::channel();
        let live = Live { stop: Arc::default(), changed: Arc::default(), connected: Arc::default(), commands };
        let (stop, changed, connected) = (live.stop.clone(), live.changed.clone(), live.connected.clone());
        let session = session.clone();
        let _ = std::thread::Builder::new().name("jellyfin-live".into()).spawn(move || {
            let mut wait = Duration::from_secs(2);
            let mut again = false;
            while !stop.load(Ordering::Relaxed) {
                let began = Instant::now();
                // (the reason of a cut does not matter: polling covers until the next connection)
                let _ = listen(&session, again, &stop, &changed, &connected, &sender);
                again |= connected.swap(false, Ordering::Relaxed);
                // (a connection that held a while: the next attempt comes quickly)
                if began.elapsed() > Duration::from_secs(60) {
                    wait = Duration::from_secs(2);
                }
                let until = Instant::now() + wait;
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(250));
                }
                wait = (wait * 2).min(Duration::from_secs(60));
            }
        });
        live
    }

    /// Something changed on the server since the last call.
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::Relaxed)
    }

    /// Commands received since the last call, in their order.
    pub fn take_commands(&self) -> Vec<RemoteCommand> {
        self.commands.try_iter().collect()
    }

    /// Connected: the server's news arrive (otherwise the catalogue is polled).
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

/// One connection, until it is cut or `stop` is raised.
/// `again`: a connection held before this one (what changed in between is unknown).
fn listen(
    session: &Session,
    again: bool,
    stop: &AtomicBool,
    changed: &AtomicBool,
    connected: &AtomicBool,
    commands: &mpsc::Sender<RemoteCommand>,
) -> Result<(), String> {
    let (tls, rest) = if let Some(r) = session.server.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = session.server.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("adresse du serveur sans http(s)".into());
    };
    let (authority, base) = rest
        .split_once('/')
        .map(|(a, p)| (a, format!("/{}", p.trim_end_matches('/'))))
        .unwrap_or((rest, String::new()));
    let default_port = if tls { 443 } else { 80 };
    // "host", "host:port", "[v6]" or "[v6]:port"
    let (host, port) = match authority.strip_prefix('[').and_then(|a| a.split_once(']')) {
        Some((h, after)) => (h, after.strip_prefix(':').and_then(|p| p.parse().ok()).unwrap_or(default_port)),
        None => match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse().unwrap_or(default_port)),
            None => (authority, default_port),
        },
    };
    let addr = (host, port).to_socket_addrs().map_err(|e| e.to_string())?.next().ok_or("adresse introuvable")?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| e.to_string())?;
    tcp.set_nodelay(true).ok();
    // short reads: `stop` and the keep-alive are looked at between them
    tcp.set_read_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;
    let mut stream: Box<dyn Stream> = if tls {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
        let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
        Box::new(rustls::StreamOwned::new(conn, tcp))
    } else {
        Box::new(tcp)
    };

    let request = format!(
        "GET {base}/socket HTTP/1.1\r\nHost: {authority}\r\nAuthorization: {}\r\nUpgrade: websocket\r\n\
         Connection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n",
        super::authorization(session),
        base64(&nonce()),
    );
    stream.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    // the answer's head, then the frames (`buf` may already hold the first ones)
    let mut buf = Vec::new();
    let opened = Instant::now();
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if stop.load(Ordering::Relaxed) || opened.elapsed() > Duration::from_secs(10) || buf.len() > 16 * 1024 {
            return Err("pas de réponse du serveur".into());
        }
        read_some(&mut stream, &mut buf)?;
    };
    let status = String::from_utf8_lossy(&buf[..head_end]).lines().next().unwrap_or_default().to_string();
    if !status.contains(" 101") {
        return Err(format!("refusé: {status}"));
    }
    buf.drain(..head_end);
    connected.store(true, Ordering::Relaxed);
    if again {
        changed.store(true, Ordering::Relaxed);
        let _ = commands.send(RemoteCommand::Reconnected);
    }
    // the server now offers this session as a playback target. At each connection: it may
    // have restarted. In a thread of its own: the socket is read meanwhile.
    let client = Client::new(session.clone());
    let _ = std::thread::Builder::new().name("jellyfin-capabilities".into()).spawn(move || {
        if let Err(e) = client.report_capabilities() {
            eprintln!("Jellyfin: {e}");
        }
    });

    let mut keep_alive = Duration::from_secs(30);
    let mut last_sent = Instant::now();
    let mut message = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = send(&mut stream, 0x8, &[]);
            return Ok(());
        }
        while let Some((fin, opcode, payload, used)) = frame(&buf) {
            buf.drain(..used);
            match opcode {
                0x8 => return Err("fermé par le serveur".into()),
                0x9 => send(&mut stream, 0xA, &payload)?,
                0x0..=0x2 => {
                    message.extend_from_slice(&payload);
                    if fin {
                        if let Some(every) = handle(&message, changed, commands) {
                            keep_alive = every;
                        }
                        message.clear();
                    }
                }
                _ => {}
            }
        }
        if last_sent.elapsed() >= keep_alive {
            send(&mut stream, 0x1, br#"{"MessageType":"KeepAlive"}"#)?;
            last_sent = Instant::now();
        }
        read_some(&mut stream, &mut buf)?;
    }
}

/// A message of the server; returns the keep-alive interval when it gives one.
fn handle(message: &[u8], changed: &AtomicBool, commands: &mpsc::Sender<RemoteCommand>) -> Option<Duration> {
    #[derive(serde::Deserialize)]
    struct Message {
        #[serde(rename = "MessageType")]
        kind: String,
        #[serde(rename = "Data", default)]
        data: serde_json::Value,
    }
    let m: Message = serde_json::from_slice(message).ok()?;
    if CHANGES.contains(&m.kind.as_str()) {
        changed.store(true, Ordering::Relaxed);
    }
    if let Some(command) = remote_command(&m.kind, &m.data) {
        let _ = commands.send(command);
    }
    // "ForceKeepAlive": the server drops the connection after `Data` seconds of silence
    (m.kind == "ForceKeepAlive").then(|| Duration::from_secs((m.data.as_u64().unwrap_or(60) / 2).max(5)))
}

/// The command carried by a message, `None` if it holds none that Lantern follows.
fn remote_command(kind: &str, data: &serde_json::Value) -> Option<RemoteCommand> {
    let secs = |name: &str| data[name].as_i64().map(|t| (t as f64 / TICKS_PER_SEC).max(0.));
    match kind {
        "Playstate" => Some(match data["Command"].as_str()? {
            "PlayPause" => RemoteCommand::PlayPause,
            "Pause" => RemoteCommand::Pause,
            "Unpause" => RemoteCommand::Unpause,
            "Stop" => RemoteCommand::Stop,
            "NextTrack" => RemoteCommand::NextTrack,
            "Seek" => RemoteCommand::Seek(secs("SeekPositionTicks")?),
            _ => return None,
        }),
        // (no queue here: "PlayNext" and "PlayLast" are left out)
        "Play" if data["PlayCommand"] == "PlayNow" => {
            let ids = data["ItemIds"].as_array()?;
            // a list may be sent whole, with the place to start from
            let index = data["StartIndex"].as_u64().unwrap_or(0) as usize;
            Some(RemoteCommand::Play {
                item_id: ids.get(index).or(ids.first())?.as_str()?.to_string(),
                // (clients leave the position out to play from the beginning)
                start_secs: secs("StartPositionTicks").unwrap_or(0.),
            })
        }
        // (one this version does not know is left out)
        "SyncPlayCommand" => serde_json::from_value(data.clone()).ok().map(RemoteCommand::SyncPlay),
        "SyncPlayGroupUpdate" => serde_json::from_value(data.clone()).ok().map(RemoteCommand::SyncPlayUpdate),
        _ => None,
    }
}

/// Reads what arrived (nothing in half a second is not an error).
fn read_some(stream: &mut Box<dyn Stream>, buf: &mut Vec<u8>) -> Result<(), String> {
    let mut chunk = [0u8; 8192];
    match stream.read(&mut chunk) {
        Ok(0) => Err("connexion fermée".into()),
        Ok(n) => {
            buf.extend_from_slice(&chunk[..n]);
            Ok(())
        }
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// A whole frame at the start of `buf`: (last of its message, opcode, payload, bytes used).
fn frame(buf: &[u8]) -> Option<(bool, u8, Vec<u8>, usize)> {
    let (&b0, &b1) = (buf.first()?, buf.get(1)?);
    let masked = b1 & 0x80 != 0;
    let (len, mut at) = match b1 & 0x7F {
        126 => (u16::from_be_bytes(buf.get(2..4)?.try_into().ok()?) as usize, 4),
        127 => (u64::from_be_bytes(buf.get(2..10)?.try_into().ok()?) as usize, 10),
        n => (n as usize, 2),
    };
    let mask = if masked {
        let m: [u8; 4] = buf.get(at..at + 4)?.try_into().ok()?;
        at += 4;
        Some(m)
    } else {
        None
    };
    let mut payload = buf.get(at..at.checked_add(len)?)?.to_vec();
    if let Some(m) = mask {
        payload.iter_mut().enumerate().for_each(|(i, b)| *b ^= m[i % 4]);
    }
    Some((b0 & 0x80 != 0, b0 & 0x0F, payload, at + len))
}

/// Sends a frame (a client masks what it sends).
fn send(stream: &mut Box<dyn Stream>, opcode: u8, payload: &[u8]) -> Result<(), String> {
    let mut out = vec![0x80 | opcode];
    match payload.len() {
        n if n < 126 => out.push(0x80 | n as u8),
        n if n <= u16::MAX as usize => {
            out.push(0x80 | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    let mask: [u8; 4] = nonce()[..4].try_into().unwrap();
    out.extend_from_slice(&mask);
    out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    stream.write_all(&out).and_then(|_| stream.flush()).map_err(|e| e.to_string())
}

/// 16 bytes that change from one call to the next (handshake key, masks).
fn nonce() -> [u8; 16] {
    use std::hash::{BuildHasher, Hasher};
    let mut out = [0u8; 16];
    for half in out.chunks_mut(8) {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        half.copy_from_slice(&h.finish().to_le_bytes());
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b"the sample nonce"), "dGhlIHNhbXBsZSBub25jZQ==");
        assert_eq!(base64(b"ab"), "YWI=");
    }

    #[test]
    fn frames_are_read_whole_only() {
        let text = [0x81, 0x03, b'a', b'b', b'c'];
        assert_eq!(frame(&text), Some((true, 1, b"abc".to_vec(), 5)));
        assert_eq!(frame(&text[..4]), None);
        let mut long = vec![0x81, 126, 0x01, 0x00];
        long.extend(std::iter::repeat_n(b'x', 256));
        assert_eq!(frame(&long).map(|f| f.3), Some(260));
    }

    #[test]
    fn keep_alive_and_changes() {
        let changed = AtomicBool::new(false);
        let (tx, rx) = mpsc::channel();
        assert_eq!(
            handle(br#"{"MessageType":"ForceKeepAlive","Data":60}"#, &changed, &tx),
            Some(Duration::from_secs(30))
        );
        assert!(!changed.load(Ordering::Relaxed));
        handle(br#"{"MessageType":"UserDataChanged","Data":{}}"#, &changed, &tx);
        assert!(changed.load(Ordering::Relaxed));
        assert!(rx.try_recv().is_err());
    }

    /// The commands a message gives; it must not pass for a change of the catalogue.
    fn commands(message: &str) -> Vec<RemoteCommand> {
        let changed = AtomicBool::new(false);
        let (tx, rx) = mpsc::channel();
        assert_eq!(handle(message.as_bytes(), &changed, &tx), None);
        assert!(!changed.load(Ordering::Relaxed));
        rx.try_iter().collect()
    }

    #[test]
    fn playstate_commands() {
        for (name, expected) in [
            ("PlayPause", RemoteCommand::PlayPause),
            ("Pause", RemoteCommand::Pause),
            ("Unpause", RemoteCommand::Unpause),
            ("Stop", RemoteCommand::Stop),
            ("NextTrack", RemoteCommand::NextTrack),
        ] {
            let message = format!(r#"{{"MessageType":"Playstate","Data":{{"Command":"{name}"}}}}"#);
            assert_eq!(commands(&message), [expected]);
        }
        assert_eq!(
            commands(r#"{"MessageType":"Playstate","Data":{"Command":"Seek","SeekPositionTicks":905000000}}"#),
            [RemoteCommand::Seek(90.5)]
        );
        // no position, unknown command, no data
        assert_eq!(commands(r#"{"MessageType":"Playstate","Data":{"Command":"Seek"}}"#), []);
        assert_eq!(commands(r#"{"MessageType":"Playstate","Data":{"Command":"Rewind"}}"#), []);
        assert_eq!(commands(r#"{"MessageType":"Playstate"}"#), []);
    }

    #[test]
    fn sync_play_commands() {
        use crate::jellyfin::SyncPlayAction;
        for (name, action) in [
            ("Unpause", SyncPlayAction::Unpause),
            ("Pause", SyncPlayAction::Pause),
            ("Stop", SyncPlayAction::Stop),
            ("Seek", SyncPlayAction::Seek),
        ] {
            let message = format!(
                r#"{{"MessageType":"SyncPlayCommand","MessageId":"m","Data":{{"GroupId":"g","PlaylistItemId":"p",
                "When":"2026-01-02T03:04:05.6789012Z","PositionTicks":905000000,"Command":"{name}",
                "EmittedAt":"2026-01-02T03:04:05Z"}}}}"#
            );
            assert_eq!(
                commands(&message),
                [RemoteCommand::SyncPlay(SyncPlayCommand {
                    group_id: "g".into(),
                    playlist_item_id: "p".into(),
                    when: "2026-01-02T03:04:05.6789012Z".into(),
                    position_ticks: Some(905_000_000),
                    command: action,
                })]
            );
        }
        // no position (it may be null), unknown command, no data
        let null = r#"{"MessageType":"SyncPlayCommand","Data":{"GroupId":"g","When":"x","PositionTicks":null,"Command":"Stop"}}"#;
        assert!(matches!(&commands(null)[..], [RemoteCommand::SyncPlay(c)] if c.position_ticks.is_none()));
        let unknown = r#"{"MessageType":"SyncPlayCommand","Data":{"GroupId":"g","When":"x","Command":"Dance"}}"#;
        assert_eq!(commands(unknown), []);
        assert_eq!(commands(r#"{"MessageType":"SyncPlayCommand"}"#), []);
    }

    #[test]
    fn sync_play_group_updates() {
        use crate::jellyfin::{SyncPlayGroup, SyncPlayQueue, SyncPlayUpdateType as T};
        let update = |kind: &str, data: &str| {
            let message = format!(
                r#"{{"MessageType":"SyncPlayGroupUpdate","Data":{{"GroupId":"g","Type":"{kind}","Data":{data}}}}}"#
            );
            match commands(&message).pop() {
                Some(RemoteCommand::SyncPlayUpdate(u)) => u,
                other => panic!("{other:?}"),
            }
        };
        for (name, kind) in [
            ("UserJoined", T::UserJoined),
            ("UserLeft", T::UserLeft),
            ("GroupLeft", T::GroupLeft),
            ("StateUpdate", T::StateUpdate),
            ("NotInGroup", T::NotInGroup),
            ("GroupDoesNotExist", T::GroupDoesNotExist),
            ("SomethingNew", T::Unknown),
        ] {
            assert_eq!(update(name, r#""Ana""#).update_type, kind);
        }
        assert_eq!(update("UserJoined", r#""Ana""#).data, "Ana");

        let joined =
            update("GroupJoined", r#"{"GroupId":"g","GroupName":"Soirée","State":"Idle","Participants":["Ana"]}"#);
        let group: SyncPlayGroup = serde_json::from_value(joined.data).unwrap();
        assert_eq!((group.group_name.as_str(), group.state.as_str(), group.participants.len()), ("Soirée", "Idle", 1));

        let queue = r#"{"Reason":"NewPlaylist","LastUpdate":"2026-01-02T03:04:05Z","Playlist":[
            {"ItemId":"i1","PlaylistItemId":"p1"},{"ItemId":"i2","PlaylistItemId":"p2"}],
            "PlayingItemIndex":1,"StartPositionTicks":600000000,"IsPlaying":false,"ShuffleMode":"Sorted"}"#;
        let queue: SyncPlayQueue = serde_json::from_value(update("PlayQueue", queue).data).unwrap();
        assert_eq!(queue.current().unwrap().item_id, "i2");
        assert_eq!(queue.start_position_ticks, 600_000_000);
        assert!(queue.restarts());
        let empty: SyncPlayQueue =
            serde_json::from_str(r#"{"Reason":"Queue","Playlist":[],"PlayingItemIndex":-1}"#).unwrap();
        assert!(empty.current().is_none() && !empty.restarts());
    }

    #[test]
    fn play_command() {
        let play = |id: &str, start_secs| [RemoteCommand::Play { item_id: id.into(), start_secs }];
        assert_eq!(
            commands(
                r#"{"MessageType":"Play","Data":{"PlayCommand":"PlayNow","ItemIds":["a","b"],"StartPositionTicks":600000000}}"#
            ),
            play("a", 60.)
        );
        assert_eq!(
            commands(r#"{"MessageType":"Play","Data":{"PlayCommand":"PlayNow","ItemIds":["a","b"],"StartIndex":1}}"#),
            play("b", 0.)
        );
        assert_eq!(commands(r#"{"MessageType":"Play","Data":{"PlayCommand":"PlayNow","ItemIds":[]}}"#), []);
        assert_eq!(commands(r#"{"MessageType":"Play","Data":{"PlayCommand":"PlayLast","ItemIds":["a"]}}"#), []);
    }
}

#[cfg(test)]
mod server {
    use super::*;

    /// Against the saved session's server: `cargo test live_server -- --ignored`.
    #[test]
    #[ignore]
    fn live_server() {
        let live = Live::start(&Session::load());
        let t = Instant::now();
        while !live.connected() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(live.connected(), "not connected");
        println!("connected after {:?}", t.elapsed());
        let t = Instant::now();
        while !live.take_changed() && t.elapsed() < Duration::from_secs(40) {
            std::thread::sleep(Duration::from_millis(100));
        }
        println!("change seen after {:?} (limit 40 s)", t.elapsed());
        assert!(live.connected(), "cut meanwhile");
        // held past the server's keep-alive delay
        if let Some(secs) = std::env::var("LIVE_HOLD").ok().and_then(|v| v.parse().ok()) {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(secs) {
                assert!(live.connected(), "cut after {:?}", t.elapsed());
                std::thread::sleep(Duration::from_millis(500));
            }
            println!("held {secs} s");
        }
    }
}
