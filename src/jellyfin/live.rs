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

use super::handoff::parse_rate;
use super::syncplay::SyncPlaySocialEvent;
use super::{Client, Session, SyncPlayCommand, SyncPlayGroupUpdate, TICKS_PER_SEC};
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

/// Longest message read: far above anything Jellyfin sends (the news of a whole library scan).
const MAX_MESSAGE: usize = 4 << 20;

/// What changed on the server and was not looked at yet.
#[derive(Default)]
struct Changes {
    /// Titles added, removed or modified.
    library: AtomicBool,
    /// Watched marks, resume points, favorites.
    user_data: AtomicBool,
}

impl Changes {
    fn all(&self) {
        self.library.store(true, Ordering::Relaxed);
        self.user_data.store(true, Ordering::Relaxed);
    }

    /// (library, user data)
    #[cfg(test)]
    fn take(&self) -> (bool, bool) {
        (self.library.swap(false, Ordering::Relaxed), self.user_data.swap(false, Ordering::Relaxed))
    }
}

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
    /// Plays an item of the server from `start_secs`: its version `media_source_id`, with these
    /// tracks (Jellyfin indices, `NO_SUBTITLE` for none). What is not given is chosen here.
    Play {
        item_id: String,
        start_secs: f64,
        media_source_id: Option<String>,
        audio_stream_index: Option<i32>,
        subtitle_stream_index: Option<i32>,
    },
    /// Playback speed, sent by another Lantern along with `Play`.
    SetPlaybackRate(f64),
    /// Command for every player of the SyncPlay group.
    SyncPlay(SyncPlayCommand),
    /// News of the SyncPlay group.
    SyncPlayUpdate(SyncPlayGroupUpdate),
    /// What a member of the SyncPlay group has just done (Lantern plugin of the server).
    SyncPlaySocial(SyncPlaySocialEvent),
    /// The connection is back after a cut: what the group did meanwhile is unknown.
    Reconnected,
}

pub struct Live {
    stop: Arc<AtomicBool>,
    changed: Arc<Changes>,
    connected: Arc<AtomicBool>,
    commands: mpsc::Receiver<RemoteCommand>,
}

impl Live {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn start(session: &Session) -> Live {
        Self::with_client(&Client::new(session.clone()))
    }

    /// Follows the server of `client`, whose connections are used for the requests.
    pub fn with_client(client: &Client) -> Live {
        let (sender, commands) = mpsc::channel();
        let live = Live { stop: Arc::default(), changed: Arc::default(), connected: Arc::default(), commands };
        let (stop, changed, connected) = (live.stop.clone(), live.changed.clone(), live.connected.clone());
        let client = client.clone();
        let _ = std::thread::Builder::new().name("jellyfin-live".into()).spawn(move || {
            let mut wait = Duration::from_secs(2);
            let mut again = false;
            while !stop.load(Ordering::Relaxed) {
                let began = Instant::now();
                // (the reason of a cut does not matter: polling covers until the next connection)
                let _ = listen(&client, again, &stop, &changed, &connected, &sender);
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
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn take_changed(&self) -> bool {
        // (both are taken, whatever the first one says)
        self.take_library_changed() | self.take_user_data_changed()
    }

    /// Titles were added, removed or modified since the last call.
    pub fn take_library_changed(&self) -> bool {
        self.changed.library.swap(false, Ordering::Relaxed)
    }

    /// Watched marks, resume points or favorites changed since the last call (also those this
    /// app has just changed itself).
    pub fn take_user_data_changed(&self) -> bool {
        self.changed.user_data.swap(false, Ordering::Relaxed)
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

/// Settings of the TLS connections, the same for all of them.
fn tls_config() -> Result<Arc<rustls::ClientConfig>, String> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(CONFIG.get_or_init(|| Arc::new(config)).clone())
}

/// Connection to the first of the addresses that accepts one (a name often has an IPv6 address
/// first, that the network may not reach).
fn connect(addresses: impl Iterator<Item = SocketAddr>, stop: &AtomicBool) -> Result<TcpStream, String> {
    let mut error = "address not found".to_string();
    for address in addresses {
        if stop.load(Ordering::Relaxed) {
            return Err("stopped".into());
        }
        match TcpStream::connect_timeout(&address, Duration::from_secs(5)) {
            Ok(tcp) => return Ok(tcp),
            Err(e) => error = e.to_string(),
        }
    }
    Err(error)
}

/// One connection, until it is cut or `stop` is raised.
/// `again`: a connection held before this one (what changed in between is unknown).
fn listen(
    client: &Client,
    again: bool,
    stop: &Arc<AtomicBool>,
    changed: &Changes,
    connected: &AtomicBool,
    commands: &mpsc::Sender<RemoteCommand>,
) -> Result<(), String> {
    let session = client.session();
    let (tls, rest) = if let Some(r) = session.server.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = session.server.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("server address without http(s)".into());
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
    let tcp = connect((host, port).to_socket_addrs().map_err(|e| e.to_string())?, stop)?;
    tcp.set_nodelay(true).ok();
    // a server gone silent must not hold the thread; the TLS handshake reads during a write
    tcp.set_write_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    tcp.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
    let socket = tcp.try_clone().map_err(|e| e.to_string())?;
    let mut stream: Box<dyn Stream> = if tls {
        let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
        let conn = rustls::ClientConnection::new(tls_config()?, name).map_err(|e| e.to_string())?;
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
    // short reads: `stop` and the keep-alive are looked at between them
    socket.set_read_timeout(Some(Duration::from_millis(500))).map_err(|e| e.to_string())?;

    // the answer's head, then the frames (`buf` may already hold the first ones)
    let mut buf = Vec::new();
    let opened = Instant::now();
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if stop.load(Ordering::Relaxed) || opened.elapsed() > Duration::from_secs(10) || buf.len() > 16 * 1024 {
            return Err("no answer from the server".into());
        }
        read_some(&mut stream, &mut buf)?;
    };
    let status = String::from_utf8_lossy(&buf[..head_end]).lines().next().unwrap_or_default().to_string();
    if !status.contains(" 101") {
        return Err(format!("refused: {status}"));
    }
    buf.drain(..head_end);
    connected.store(true, Ordering::Relaxed);
    if again {
        changed.all();
        let _ = commands.send(RemoteCommand::Reconnected);
    }
    // the server now offers this session as a playback target. At each connection: it may
    // have restarted. In a thread of its own: the socket is read meanwhile.
    // (not once the account was left: its session would show up again)
    if !stop.load(Ordering::Relaxed) {
        let (client, stop) = (client.clone(), stop.clone());
        let _ = std::thread::Builder::new().name("jellyfin-capabilities".into()).spawn(move || {
            if !stop.load(Ordering::Relaxed)
                && let Err(e) = client.report_capabilities()
            {
                eprintln!("Jellyfin: {e}");
            }
        });
    }

    let mut keep_alive = Duration::from_secs(30);
    let mut last_sent = Instant::now();
    // the server answers the keep-alives: its silence means that the connection is dead
    let (mut last_heard, mut answers) = (Instant::now(), false);
    let mut message = Vec::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = send(&mut stream, 0x8, &[]);
            return Ok(());
        }
        while let Some((fin, opcode, payload, used)) = frame(&buf) {
            buf.drain(..used);
            match opcode {
                0x8 => return Err("closed by the server".into()),
                0x9 => send(&mut stream, 0xA, &payload)?,
                0x0..=0x2 => {
                    if message.len() + payload.len() > MAX_MESSAGE {
                        return Err("message too long".into());
                    }
                    message.extend_from_slice(&payload);
                    if fin {
                        answers |= message.windows(ANSWER.len()).any(|w| w == ANSWER);
                        if let Some(every) = handle(&message, changed, commands) {
                            keep_alive = every;
                        }
                        message.clear();
                    }
                }
                _ => {}
            }
        }
        if payload_len(&buf).is_some_and(|len| len > MAX_MESSAGE as u64) {
            return Err("message too long".into());
        }
        if answers && last_heard.elapsed() > keep_alive.saturating_mul(3) {
            return Err("the server went silent".into());
        }
        if last_sent.elapsed() >= keep_alive {
            send(&mut stream, 0x1, br#"{"MessageType":"KeepAlive"}"#)?;
            last_sent = Instant::now();
        }
        let before = buf.len();
        read_some(&mut stream, &mut buf)?;
        if buf.len() > before {
            last_heard = Instant::now();
        }
    }
}

/// Type of the server's answer to a keep-alive ("ForceKeepAlive" is another message).
const ANSWER: &[u8] = br#""KeepAlive""#;

/// Limits of the keep-alive interval, whatever the server asks for.
const KEEP_ALIVE_SECS: std::ops::RangeInclusive<u64> = 5..=300;

/// A message of the server; returns the keep-alive interval when it gives one.
fn handle(message: &[u8], changed: &Changes, commands: &mpsc::Sender<RemoteCommand>) -> Option<Duration> {
    #[derive(serde::Deserialize)]
    struct Message {
        #[serde(rename = "MessageType")]
        kind: String,
        #[serde(rename = "Data", default)]
        data: serde_json::Value,
    }
    let m: Message = serde_json::from_slice(message).ok()?;
    match m.kind.as_str() {
        "LibraryChanged" => changed.library.store(true, Ordering::Relaxed),
        "UserDataChanged" => changed.user_data.store(true, Ordering::Relaxed),
        _ => {}
    }
    if let Some(command) = remote_command(&m.kind, &m.data) {
        let _ = commands.send(command);
    }
    // "ForceKeepAlive": the server drops the connection after `Data` seconds of silence
    (m.kind == "ForceKeepAlive").then(|| {
        let secs = m.data.as_u64().unwrap_or(60) / 2;
        Duration::from_secs(secs.clamp(*KEEP_ALIVE_SECS.start(), *KEEP_ALIVE_SECS.end()))
    })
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
            let stream = |name: &str| data[name].as_i64().and_then(|i| i32::try_from(i).ok());
            Some(RemoteCommand::Play {
                item_id: ids.get(index).or(ids.first())?.as_str()?.to_string(),
                // (clients leave the position out to play from the beginning)
                start_secs: secs("StartPositionTicks").unwrap_or(0.),
                media_source_id: data["MediaSourceId"].as_str().filter(|id| !id.is_empty()).map(Into::into),
                audio_stream_index: stream("AudioStreamIndex"),
                subtitle_stream_index: stream("SubtitleStreamIndex"),
            })
        }
        // (one this version does not know is left out)
        "SyncPlayCommand" => serde_json::from_value(data.clone()).ok().map(RemoteCommand::SyncPlay),
        "SyncPlayGroupUpdate" => serde_json::from_value(data.clone()).ok().map(RemoteCommand::SyncPlayUpdate),
        // (the text typed on another client is not followed, only the messages of the plugin
        // and of other Lanterns)
        "GeneralCommand" if data["Name"] == "SendString" => {
            let text = data["Arguments"]["String"].as_str()?;
            let rate = || parse_rate(text).map(RemoteCommand::SetPlaybackRate);
            SyncPlaySocialEvent::parse(text).map(RemoteCommand::SyncPlaySocial).or_else(rate)
        }
        _ => None,
    }
}

/// Reads what arrived (nothing in half a second is not an error).
fn read_some(stream: &mut Box<dyn Stream>, buf: &mut Vec<u8>) -> Result<(), String> {
    let mut chunk = [0u8; 8192];
    match stream.read(&mut chunk) {
        Ok(0) => Err("connection closed".into()),
        Ok(n) => {
            buf.extend_from_slice(&chunk[..n]);
            Ok(())
        }
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Size of the content announced by the frame at the start of `buf`, once its header is there.
fn payload_len(buf: &[u8]) -> Option<u64> {
    Some(match buf.get(1)? & 0x7F {
        126 => u16::from_be_bytes(buf.get(2..4)?.try_into().ok()?).into(),
        127 => u64::from_be_bytes(buf.get(2..10)?.try_into().ok()?),
        n => n.into(),
    })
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
    fn a_frame_too_long_is_known_from_its_header() {
        assert_eq!(payload_len(&[0x81]), None);
        assert_eq!(payload_len(&[0x81, 3]), Some(3));
        assert_eq!(payload_len(&[0x81, 126, 1, 0]), Some(256));
        let mut huge = vec![0x81, 127];
        huge.extend(u64::MAX.to_be_bytes());
        assert_eq!(payload_len(&huge[..9]), None);
        assert_eq!(payload_len(&huge), Some(u64::MAX));
        assert_eq!(frame(&huge), None);
    }

    /// Pretend server: accepts the WebSocket of a `Live`, sends it `frames`, then waits.
    fn serve(frames: Vec<Vec<u8>>) -> Live {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, frames) = (stream.unwrap(), frames.clone());
                std::thread::spawn(move || {
                    let mut head = Vec::new();
                    let mut byte = [0];
                    while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).is_ok_and(|n| n > 0) {
                        head.push(byte[0]);
                    }
                    if head.starts_with(b"GET /socket") {
                        let _ = stream.write_all(b"HTTP/1.1 101 Switching Protocols\r\n\r\n");
                        frames.iter().for_each(|f| drop(stream.write_all(f)));
                        while stream.read(&mut byte).is_ok_and(|n| n > 0) {}
                    }
                });
            }
        });
        Live::start(&Session { server, ..Default::default() })
    }

    #[track_caller]
    fn wait_until(what: impl Fn() -> bool) {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(10), "waited too long");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn text(message: &str) -> Vec<u8> {
        [&[0x81, message.len() as u8], message.as_bytes()].concat()
    }

    #[test]
    fn each_kind_of_news_has_its_own_flag() {
        let live = serve(vec![text(r#"{"MessageType":"UserDataChanged"}"#)]);
        wait_until(|| live.take_user_data_changed());
        assert!(live.connected() && !live.take_library_changed() && !live.take_changed());
        let live = serve(vec![text(r#"{"MessageType":"LibraryChanged"}"#)]);
        wait_until(|| live.changed.library.load(Ordering::Relaxed));
        assert!(!live.take_user_data_changed());
        assert!(live.take_changed() && !live.take_library_changed());
    }

    #[test]
    fn a_message_too_long_ends_the_connection() {
        let mut huge = vec![0x81, 127];
        huge.extend((MAX_MESSAGE as u64 + 1).to_be_bytes());
        let live = serve(vec![text(r#"{"MessageType":"LibraryChanged"}"#), huge]);
        wait_until(|| live.take_library_changed());
        wait_until(|| !live.connected());
    }

    #[test]
    fn every_address_is_tried() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap();
        // (nobody listens to that one any more)
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let stop = AtomicBool::new(false);
        assert_eq!(connect([closed, open].into_iter(), &stop).unwrap().peer_addr().unwrap(), open);
        assert!(connect([closed].into_iter(), &stop).is_err());
        assert!(connect(std::iter::empty(), &stop).is_err());
        stop.store(true, Ordering::Relaxed);
        assert!(connect([open].into_iter(), &stop).is_err());
    }

    #[test]
    fn keep_alive_and_changes() {
        let changed = Changes::default();
        let (tx, rx) = mpsc::channel();
        assert_eq!(
            handle(br#"{"MessageType":"ForceKeepAlive","Data":60}"#, &changed, &tx),
            Some(Duration::from_secs(30))
        );
        assert_eq!(changed.take(), (false, false));
        handle(br#"{"MessageType":"UserDataChanged","Data":{}}"#, &changed, &tx);
        assert_eq!(changed.take(), (false, true));
        assert_eq!(changed.take(), (false, false)); // (told once)
        handle(br#"{"MessageType":"LibraryChanged","Data":{}}"#, &changed, &tx);
        assert_eq!(changed.take(), (true, false));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn the_keep_alive_interval_stays_within_limits() {
        for (data, secs) in [(0, 5), (9, 5), (60, 30), (600, 300), (601, 300), (u64::MAX, 300)] {
            let message = format!(r#"{{"MessageType":"ForceKeepAlive","Data":{data}}}"#);
            let every = handle(message.as_bytes(), &Changes::default(), &mpsc::channel().0);
            assert_eq!(every, Some(Duration::from_secs(secs)), "{data}");
        }
    }

    /// The commands a message gives; it must not pass for a change of the catalogue.
    fn commands(message: &str) -> Vec<RemoteCommand> {
        let changed = Changes::default();
        let (tx, rx) = mpsc::channel();
        assert_eq!(handle(message.as_bytes(), &changed, &tx), None);
        assert_eq!(changed.take(), (false, false));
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
    fn sync_play_social_events() {
        use crate::jellyfin::syncplay::SocialKind;
        let send = |name: &str, text: &str| {
            let data = serde_json::json!({ "Name": name, "ControllingUserId": "x", "Arguments": { "String": text } });
            commands(
                &serde_json::json!({ "MessageType": "GeneralCommand", "MessageId": "m", "Data": data }).to_string(),
            )
        };
        let text = r#"lantern:syncplay:{"groupId":"g","userId":"u","userName":"Alice","kind":"reaction","emoji":"😂","positionTicks":68520000000}"#;
        assert_eq!(
            send("SendString", text),
            [RemoteCommand::SyncPlaySocial(SyncPlaySocialEvent {
                group_id: "g".into(),
                user_id: "u".into(),
                user_name: "Alice".into(),
                kind: SocialKind::Reaction,
                emoji: Some("😂".into()),
                position_ticks: Some(68_520_000_000),
            })]
        );
        // another command, ordinary text, unreadable event, no argument
        assert_eq!(send("DisplayMessage", text), []);
        assert_eq!(send("SendString", "hello"), []);
        assert_eq!(send("SendString", "lantern:syncplay:{"), []);
        assert_eq!(commands(r#"{"MessageType":"GeneralCommand","Data":{"Name":"SendString"}}"#), []);
    }

    #[test]
    fn play_command() {
        let play = |id: &str, start_secs| {
            [RemoteCommand::Play {
                item_id: id.into(),
                start_secs,
                media_source_id: None,
                audio_stream_index: None,
                subtitle_stream_index: None,
            }]
        };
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
        // what the server leaves out may also be null
        assert_eq!(
            commands(
                r#"{"MessageType":"Play","Data":{"PlayCommand":"PlayNow","ItemIds":["a"],"MediaSourceId":null,
                "AudioStreamIndex":null,"SubtitleStreamIndex":null}}"#
            ),
            play("a", 0.)
        );
    }

    #[test]
    fn play_command_with_a_version_and_its_tracks() {
        let play = |subtitle: i32| {
            commands(&format!(
                r#"{{"MessageType":"Play","Data":{{"PlayCommand":"PlayNow","ItemIds":["a"],"StartPositionTicks":905000000,
                "MediaSourceId":"v2","AudioStreamIndex":2,"SubtitleStreamIndex":{subtitle}}}}}"#
            ))
        };
        for subtitle in [4, crate::jellyfin::NO_SUBTITLE] {
            let expected = RemoteCommand::Play {
                item_id: "a".into(),
                start_secs: 90.5,
                media_source_id: Some("v2".into()),
                audio_stream_index: Some(2),
                subtitle_stream_index: Some(subtitle),
            };
            assert_eq!(play(subtitle), [expected]);
        }
    }

    #[test]
    fn playback_rate_command() {
        let send = |name: &str, text: &str| {
            commands(&format!(
                r#"{{"MessageType":"GeneralCommand","Data":{{"Name":"{name}","Arguments":{{"String":"{text}"}}}}}}"#
            ))
        };
        assert_eq!(send("SendString", "lantern:rate:1.5"), [RemoteCommand::SetPlaybackRate(1.5)]);
        assert_eq!(send("SendString", "lantern:rate:50"), [RemoteCommand::SetPlaybackRate(2.)]);
        assert_eq!(send("SendString", "lantern:rate:NaN"), []);
        assert_eq!(send("DisplayMessage", "lantern:rate:1.5"), []);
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
