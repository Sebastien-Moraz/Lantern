//! Opening a transcoded stream (HLS) directly at the resume point.
//!
//! FFmpeg reads the first segment of a playlist to learn its tracks and its origin of time,
//! and only then goes to `start`. Jellyfin converts what it is asked for: it would start a
//! conversion at 0, throw it away and start another one at `start`.
//!
//! mpv is therefore given a playlist served from here. It is the server's own, whole (duration
//! and seeking are unchanged), preceded by a stand-in segment of 1 ms: the segment of the
//! resume point, brought back to the origin of time. FFmpeg learns what it needs from it, and
//! the first segment asked of the server is the right one. mpv gets the others from the
//! server, with their own timestamps: the position stays exact.
//!
//! Whenever something is not as expected, mpv is redirected to the server's stream.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use super::{Client, Result, random_id};

/// Timestamps per second in MPEG-TS, and the value they wrap at.
const TS_CLOCK: f64 = 90_000.;
const TS_WRAP: u64 = 1 << 33;
/// What Jellyfin's conversions add to every timestamp (twice FFmpeg's `-max_delay 5000000`).
const ORIGIN: f64 = 10.;
/// How far from its place in the playlist the first picture of a segment may be: it is
/// normally less than a frame late.
const TOLERANCE: f64 = 0.5;
/// Resume point this close to the start of a segment: FFmpeg could ask for the previous one.
const BOUNDARY: f64 = 0.05;
/// Length of the stand-in: FFmpeg reads up to 5 s or 5 MB of it. When it runs out, it goes on
/// with the real first segment.
const STAND_IN_SECS: f64 = 10.;
const STAND_IN_SIZE: usize = 8 << 20;
/// How much earlier than the origin of time the stand-in starts. FFmpeg counts the start of the
/// segments from its first timestamp, and drops a key frame that comes before the start of its
/// segment, were it by the 1 ms the stand-in lasts. (too little to be seen on the position)
const LEAD: f64 = 0.003;
const MAX_PLAYLIST: u64 = 32 << 20;
const MAX_SEGMENT: u64 = 128 << 20;

/// Serves the playlist of one stream to mpv, until it is dropped.
pub struct Relay {
    shared: Arc<Shared>,
    addr: SocketAddr,
}

struct Shared {
    client: Client,
    /// The server's stream.
    master: String,
    play_session: String,
    start: f64,
    /// The file being converted has an origin of time of its own (see `origin`).
    own_origin: bool,
    /// First part of every path: the other programs of this computer do not know it.
    secret: String,
    /// Prepared when mpv asks for the playlist. `None`: left to the server.
    opening: OnceLock<Option<Opening>>,
    stopped: AtomicBool,
}

/// What mpv is given to start at the resume point.
struct Opening {
    playlist: String,
    stand_in: Mutex<Option<Vec<u8>>>,
    /// The segment of the resume point, already here, and its address on the server.
    target: Mutex<Option<Vec<u8>>>,
    target_url: String,
}

impl Relay {
    /// `master`: address of the transcoded stream, to be opened at `start` seconds.
    /// `container`: that of the original file. Nothing is asked of the server yet.
    pub fn new(
        client: &Client,
        master: &str,
        play_session: &str,
        start: f64,
        container: Option<&str>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared {
            client: client.clone(),
            master: master.into(),
            play_session: play_session.into(),
            start,
            own_origin: container.is_some_and(|c| c.split(',').any(|c| matches!(c, "ts" | "m2ts" | "mts" | "mpegts"))),
            secret: random_id(),
            opening: OnceLock::new(),
            stopped: AtomicBool::new(false),
        });
        let server = shared.clone();
        std::thread::Builder::new().name("hls-relay".into()).spawn(move || {
            for stream in listener.incoming() {
                if server.stopped.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let server = server.clone();
                let _ = std::thread::Builder::new().name("hls-relay".into()).spawn(move || {
                    let _ = server.answer(stream); // (mpv may hang up: it was told to stop)
                });
            }
        })?;
        Ok(Self { shared, addr })
    }

    /// The address to give mpv.
    pub fn url(&self) -> String {
        format!("http://{}/{}/main.m3u8", self.addr, self.shared.secret)
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
        // wakes the thread up: it sees that it is over
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(200));
    }
}

impl Shared {
    fn answer(&self, mut stream: TcpStream) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        let mut head = BufReader::new(stream.try_clone()?.take(64 << 10));
        let mut request = String::new();
        head.read_line(&mut request)?;
        let (mut line, mut agent) = (String::new(), String::new());
        while head.read_line(&mut line)? > 2 {
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("user-agent")
            {
                agent = value.trim().into();
            }
            line.clear();
        }
        let path = request.split(' ').nth(1).unwrap_or_default();
        let Some(file) = path.strip_prefix('/').and_then(|p| p.strip_prefix(self.secret.as_str())) else {
            return not_found(&mut stream);
        };
        let opening = self.opening.get_or_init(|| self.open(&agent));
        match (file, opening) {
            ("/main.m3u8", Some(o)) => ok(&mut stream, "application/vnd.apple.mpegurl", o.playlist.as_bytes()),
            ("/main.m3u8", None) => redirect(&mut stream, &self.master),
            // Read once, on opening. Later (back to the very beginning), FFmpeg goes on to the
            // real first segment when this one is missing.
            ("/start.ts", Some(o)) => match take(&o.stand_in) {
                Some(data) => ok(&mut stream, "video/mp2t", &data),
                None => not_found(&mut stream),
            },
            ("/target.ts", Some(o)) => match take(&o.target) {
                Some(data) => ok(&mut stream, "video/mp2t", &data),
                None => redirect(&mut stream, &o.target_url),
            },
            _ => not_found(&mut stream),
        }
    }

    /// `agent`: mpv's `User-Agent`. Jellyfin tells conversions apart by it: under another one,
    /// it would start again as soon as mpv asks for the next segment.
    fn open(&self, agent: &str) -> Option<Opening> {
        let opening = self.prepare(agent);
        if self.stopped.load(Ordering::Relaxed) {
            // closed meanwhile: the conversion just started is for nobody
            self.client.stop_transcoding(&self.play_session);
        }
        opening.map_err(|e| eprintln!("hls: opened from the beginning — {e}")).ok()
    }

    fn prepare(&self, agent: &str) -> Result<Opening> {
        let (master, base) = self.text(&self.master, agent)?;
        let (media, base) = match best_variant(&master) {
            Some(uri) => self.text(&resolve(&base, uri), agent)?,
            None => (master, base),
        };
        let playlist = Playlist::parse(&media, &base)?;
        let (index, at) = playlist.segment_at(self.start - BOUNDARY).ok_or("start past the end")?;
        if index == 0 {
            return Err("already the first segment".into());
        }
        if self.stopped.load(Ordering::Relaxed) {
            return Err("closed".into());
        }
        let target_url = playlist.segments[index].1.clone();
        let (target, _) = self.client.fetch(&target_url, agent, MAX_SEGMENT)?;
        let duration = playlist.segments[index].0.1;
        let stand_in = stand_in(&target, at, duration, self.own_origin)?;
        Ok(Opening {
            playlist: playlist.render("start.ts", index, "target.ts"),
            stand_in: Mutex::new(Some(stand_in)),
            target: Mutex::new(Some(target)),
            target_url,
        })
    }

    fn text(&self, url: &str, agent: &str) -> Result<(String, String)> {
        let (data, url) = self.client.fetch(url, agent, MAX_PLAYLIST)?;
        Ok((String::from_utf8(data).map_err(|_| "unreadable playlist")?, url))
    }
}

impl Client {
    /// Contents of an address of a stream, and where it was in the end (redirections).
    /// Errors never show the address: it holds the token.
    fn fetch(&self, url: &str, agent: &str, limit: u64) -> Result<(Vec<u8>, String)> {
        let mut resp = self.0.agent.get(url).header("User-Agent", agent).call().map_err(|e| match e {
            ureq::Error::BadUri(_) => "unreadable address".into(),
            e => e.to_string(),
        })?;
        Self::check(&mut resp, "stream")?;
        let at = ureq::ResponseExt::get_uri(&resp).to_string();
        let data = resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| e.to_string())?;
        Ok((data, at))
    }
}

fn take(slot: &Mutex<Option<Vec<u8>>>) -> Option<Vec<u8>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

// (HTTP/1.0: from a server in 1.1, FFmpeg asks for the segment after the stand-in, the very
// first one, before it is done with it)

fn ok(stream: &mut TcpStream, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let length = body.len();
    write!(stream, "HTTP/1.0 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n")?;
    stream.write_all(body)
}

fn redirect(stream: &mut TcpStream, url: &str) -> std::io::Result<()> {
    write!(stream, "HTTP/1.0 302 Found\r\nLocation: {url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

fn not_found(stream: &mut TcpStream) -> std::io::Result<()> {
    write!(stream, "HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
}

// ------------------------------------------------------------ playlists

/// Address of the best stream of a master playlist (the one mpv would choose), `None` if it
/// is not one.
fn best_variant(text: &str) -> Option<&str> {
    let mut best = None;
    let mut lines = text.lines().map(str::trim);
    while let Some(line) = lines.next() {
        let Some(attributes) = line.strip_prefix("#EXT-X-STREAM-INF:") else { continue };
        let bandwidth = attributes.split(',').find_map(|a| a.trim().strip_prefix("BANDWIDTH=")?.parse().ok());
        let bandwidth: u64 = bandwidth.unwrap_or(0);
        let Some(uri) = lines.by_ref().find(|l| !l.is_empty() && !l.starts_with('#')) else { break };
        if best.is_none_or(|(b, _)| bandwidth > b) {
            best = Some((bandwidth, uri));
        }
    }
    best.map(|(_, uri)| uri)
}

/// Full address of `uri`, found in the playlist at the address `base`.
fn resolve(base: &str, uri: &str) -> String {
    let scheme_end = base.find("://").map_or(0, |i| i + 3);
    let is_absolute = uri.split(['?', '#', '/']).next().is_some_and(|s| s.ends_with(':'));
    if is_absolute {
        return uri.into();
    }
    if uri.starts_with("//") {
        return format!("{}{uri}", &base[..scheme_end.saturating_sub(2)]);
    }
    let page = &base[..base.find(['?', '#']).unwrap_or(base.len())];
    let host_end = page[scheme_end..].find('/').map_or(page.len(), |i| scheme_end + i);
    if uri.starts_with('/') {
        return format!("{}{uri}", &page[..host_end]);
    }
    if uri.starts_with('?') {
        return format!("{page}{uri}");
    }
    let folder = page[host_end..].rfind('/').map_or(host_end, |i| host_end + i);
    format!("{}/{uri}", &page[..folder])
}

/// A complete list of MPEG-TS segments.
struct Playlist {
    /// Lines before the first segment.
    head: Vec<String>,
    /// Duration (as written, and in seconds) and full address.
    segments: Vec<((String, f64), String)>,
}

impl Playlist {
    /// Anything but the plain list Jellyfin makes for a conversion is refused.
    fn parse(text: &str, base: &str) -> Result<Self> {
        let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
        if lines.next() != Some("#EXTM3U") {
            return Err("not a playlist".into());
        }
        let mut list = Self { head: vec!["#EXTM3U".into()], segments: Vec::new() };
        let (mut duration, mut ended) = (None, false);
        for line in lines {
            if let Some(info) = line.strip_prefix("#EXTINF:") {
                let written = info.split(',').next().unwrap_or_default().trim();
                let secs = written.parse().ok().filter(|d: &f64| d.is_finite() && *d >= 0.);
                duration = Some((written.to_string(), secs.ok_or("unreadable duration")?));
            } else if line == "#EXT-X-ENDLIST" {
                ended = true;
            } else if !line.starts_with('#') {
                list.segments.push((duration.take().ok_or("segment without a duration")?, resolve(base, line)));
            } else if ["#EXT-X-MAP", "#EXT-X-KEY", "#EXT-X-BYTERANGE", "#EXT-X-DISCONTINUITY"]
                .iter()
                .any(|tag| line.starts_with(tag))
            {
                return Err("unexpected kind of playlist".into());
            } else if list.segments.is_empty() && duration.is_none() {
                list.head.push(line.into());
            }
        }
        if ended { Ok(list) } else { Err("incomplete playlist".into()) }
    }

    /// The segment being played at `secs`: its rank, and when it starts.
    fn segment_at(&self, secs: f64) -> Option<(usize, f64)> {
        let mut at = 0.;
        for (i, ((_, duration), _)) in self.segments.iter().enumerate() {
            if secs < at + duration {
                return Some((i, at));
            }
            at += duration;
        }
        None
    }

    /// The same list after the segment `first`, with the address `target` for the segment of
    /// rank `index`.
    fn render(&self, first: &str, index: usize, target: &str) -> String {
        let mut out = self.head.join("\n");
        // (1 ms: the least FFmpeg accepts)
        out += &format!("\n#EXTINF:0.001,\n{first}\n");
        for (i, ((duration, _), url)) in self.segments.iter().enumerate() {
            let url = if i == index { target } else { url };
            out += &format!("#EXTINF:{duration},\n{url}\n");
        }
        out + "#EXT-X-ENDLIST\n"
    }
}

// ------------------------------------------------------------ MPEG-TS

const PACKET: usize = 188;

/// Start of a PES packet found in a TS packet.
struct Pes {
    video: bool,
    pts: u64,
    /// Where its timestamps are written.
    stamps: Vec<usize>,
}

fn pid(packet: &[u8]) -> usize {
    (packet[1] as usize & 0x1f) << 8 | packet[2] as usize
}

/// Where the data of a TS packet starts.
fn payload(packet: &[u8]) -> Option<usize> {
    let at = if packet[3] & 0x20 != 0 { 5 + packet[4] as usize } else { 4 };
    (packet[3] & 0x10 != 0 && at < PACKET).then_some(at)
}

fn read_stamp(b: &[u8]) -> u64 {
    let [a, b, c, d, e] = [b[0], b[1], b[2], b[3], b[4]].map(u64::from);
    (a >> 1 & 7) << 30 | b << 22 | (c >> 1) << 15 | d << 7 | e >> 1
}

fn write_stamp(b: &mut [u8], v: u64) {
    b[0] = b[0] & 0xf1 | (v >> 29) as u8 & 0x0e;
    b[1] = (v >> 22) as u8;
    b[2] = (v >> 14) as u8 | 1;
    b[3] = (v >> 7) as u8;
    b[4] = (v << 1) as u8 | 1;
}

fn pes(packet: &[u8]) -> Option<Pes> {
    let at = payload(packet).filter(|_| packet[1] & 0x40 != 0)?;
    let data = &packet[at..];
    if data.len() < 14 || data[..3] != [0, 0, 1] || data[6] & 0xc0 != 0x80 || data[7] & 0x80 == 0 {
        return None; // tables, or no timestamp
    }
    let mut stamps = vec![at + 9];
    if data[7] & 0x40 != 0 && data.len() >= 19 {
        stamps.push(at + 14);
    }
    Some(Pes { video: data[3] & 0xf0 == 0xe0, pts: read_stamp(&data[9..]), stamps })
}

/// Origin of time of a conversion, in seconds: what the timestamps of the pictures have on top
/// of their time in the playlist. `found` is measured on a segment. `own`: the original file
/// (a TV recording) does not start at 0, and its own origin is added.
fn origin(found: f64, own: bool) -> Option<f64> {
    if (found - ORIGIN).abs() <= TOLERANCE {
        Some(ORIGIN)
    } else {
        // elsewhere, the position shown would be wrong
        own.then_some(found).filter(|f| *f >= 0.)
    }
}

/// Takes `shift` off the timestamps of a TS packet.
fn bring_back(packet: &mut [u8], shift: u64) {
    let moved = |v: u64| (v + TS_WRAP - shift) % TS_WRAP;
    // clock reference: 33 bits, then its extension
    if packet[3] & 0x20 != 0 && packet[4] >= 7 && packet[5] & 0x10 != 0 {
        let b = [packet[6], packet[7], packet[8], packet[9], packet[10]].map(u64::from);
        let v = moved(b[0] << 25 | b[1] << 17 | b[2] << 9 | b[3] << 1 | b[4] >> 7);
        packet[6..10].copy_from_slice(&((v >> 1) as u32).to_be_bytes());
        packet[10] = packet[10] & 0x7f | ((v & 1) as u8) << 7;
    }
    for at in pes(packet).into_iter().flat_map(|p| p.stamps) {
        let v = moved(read_stamp(&packet[at..]));
        write_stamp(&mut packet[at..], v);
    }
}

/// The segment `data`, which starts at `at` seconds in the playlist and lasts `duration`, as if
/// it were the first. It is repeated: only its tracks and its first timestamp matter.
fn stand_in(data: &[u8], at: f64, duration: f64, own_origin: bool) -> Result<Vec<u8>> {
    let (packets, rest) = data.as_chunks::<PACKET>();
    if data.is_empty() || !rest.is_empty() || packets.iter().any(|p| p[0] != 0x47) {
        return Err("not an MPEG-TS segment".into());
    }
    let stamps = packets.iter().filter_map(|p| pes(p));
    let picture = stamps.clone().filter(|p| p.video).map(|p| p.pts).min().ok_or("segment without a picture")?;
    // (sound copied from the file may start well before the picture: left out)
    let earliest = stamps.map(|p| p.pts).filter(|pts| *pts >= picture).min().unwrap_or(picture);
    let origin = origin(picture as f64 / TS_CLOCK - at, own_origin).ok_or("unexpected timestamps")?;
    let shift = (earliest + TS_WRAP - ((origin - LEAD) * TS_CLOCK).round() as u64) % TS_WRAP;

    let mut kept = Vec::with_capacity(data.len());
    let mut left_out = HashSet::new();
    let mut pictures = 0;
    for packet in packets {
        if let Some(p) = pes(packet) {
            pictures += usize::from(p.video);
            // FFmpeg must come out with the first picture first (complete once the next starts)
            if p.pts < picture || !p.video && pictures < 2 {
                left_out.insert(pid(packet));
            } else {
                left_out.remove(&pid(packet));
            }
        }
        if !left_out.contains(&pid(packet)) {
            kept.extend_from_slice(packet);
        }
    }

    let duration = duration.max(1.);
    let mut out = Vec::new();
    let mut counters = HashMap::new();
    let mut time = 0.;
    while time < STAND_IN_SECS && (out.is_empty() || out.len() < STAND_IN_SIZE) {
        let shift = (shift + TS_WRAP - (time * TS_CLOCK) as u64) % TS_WRAP;
        let from = out.len();
        out.extend_from_slice(&kept);
        for packet in out[from..].as_chunks_mut::<PACKET>().0.iter_mut() {
            bring_back(packet, shift);
            // packets of a track are numbered (those with data): without a gap
            let counter = counters.entry(pid(packet)).or_insert(15);
            if packet[3] & 0x10 != 0 {
                *counter = (*counter + 1) & 15;
            }
            packet[3] = packet[3] & 0xf0 | *counter;
        }
        time += duration;
    }
    Ok(out)
}

#[cfg(test)]
#[path = "hls_tests.rs"]
mod tests;
