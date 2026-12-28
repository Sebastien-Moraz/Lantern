use super::*;
use crate::jellyfin::Session;
use crate::mpv::headless::Headless;

/// 2 s of picture (B-frames) and sound, made by FFmpeg with Jellyfin's `-max_delay`: the first
/// picture is at 10 s.
const SEGMENT: &[u8] = include_bytes!("testdata/segment.ts");
const COUNT: usize = 30;
const TOKEN: &str = "api_key=se%2Bcret";

/// How the server writes the addresses of the segments.
#[derive(Clone, Copy)]
enum Style {
    Relative,
    FromRoot,
    Absolute,
}

/// Pretend Jellyfin: a stream of `COUNT` segments of 2 s, and the paths asked.
struct Server {
    address: String,
    asked: Arc<Mutex<Vec<String>>>,
    /// Every `User-Agent` seen.
    agents: Arc<Mutex<HashSet<String>>>,
}

impl Server {
    /// `origin`: seconds on top of the usual timestamps; `ended`: complete playlist.
    fn start(style: Style, origin: f64, ended: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let agents = Arc::new(Mutex::new(HashSet::new()));
        let (log, root, seen) = (asked.clone(), address.clone(), agents.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (log, root, seen) = (log.clone(), root.clone(), seen.clone());
                std::thread::spawn(move || {
                    let mut stream = stream.unwrap();
                    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(|l| l.ok());
                    let Some(first) = lines.next() else { return };
                    for line in lines.take_while(|l| !l.is_empty()) {
                        if let Some(agent) = line.to_lowercase().strip_prefix("user-agent:") {
                            seen.lock().unwrap().insert(agent.trim().to_string());
                        }
                    }
                    let target = first.split(' ').nth(1).unwrap().to_string();
                    log.lock().unwrap().push(target.clone());
                    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
                    let _ = if !query.contains(TOKEN) {
                        not_found(&mut stream)
                    } else if path.ends_with("master.m3u8") {
                        let text = format!("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nmain.m3u8?{TOKEN}&q=a/b\n");
                        reply(&mut stream, "application/vnd.apple.mpegurl", text.as_bytes())
                    } else if path.ends_with("main.m3u8") {
                        let text = media(style, &root, ended);
                        reply(&mut stream, "application/vnd.apple.mpegurl", text.as_bytes())
                    } else {
                        let i: usize = path.rsplit('/').next().unwrap().trim_end_matches(".ts").parse().unwrap();
                        reply(&mut stream, "video/mp2t", &segment(i, origin))
                    };
                });
            }
        });
        Self { address, asked, agents }
    }

    fn master(&self) -> String {
        format!("{}/jf/videos/f/master.m3u8?{TOKEN}&SegmentLength=2", self.address)
    }

    fn relay(&self, start: f64) -> Relay {
        let session = Session { server: self.address.clone(), ..Default::default() };
        Relay::new(&Client::new(session), &self.master(), "play", start, Some("mkv")).unwrap()
    }

    /// Ranks of the segments asked since the last call, in order.
    fn segments(&self) -> Vec<usize> {
        let asked = std::mem::take(&mut *self.asked.lock().unwrap());
        let rank = |p: &String| p.split('?').next()?.rsplit('/').next()?.strip_suffix(".ts")?.parse().ok();
        asked.iter().filter_map(rank).collect()
    }
}

/// (in HTTP/1.1, like Jellyfin: FFmpeg does not behave the same)
fn reply(stream: &mut TcpStream, kind: &str, body: &[u8]) -> std::io::Result<()> {
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n", body.len())?;
    write!(stream, "Connection: close\r\n\r\n")?;
    stream.write_all(body)
}

fn media(style: Style, root: &str, ended: bool) -> String {
    let mut text = "#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n\
                    #EXT-X-MEDIA-SEQUENCE:0\n"
        .to_string();
    for i in 0..COUNT {
        let folder = match style {
            Style::Relative => String::new(),
            Style::FromRoot => "/jf/videos/f/".into(),
            Style::Absolute => format!("{root}/jf/videos/f/"),
        };
        text += &format!("#EXTINF:2.000000, nodesc\n{folder}hls1/main/{i}.ts?{TOKEN}&runtimeTicks={}\n", i * 20000000);
    }
    if ended { text + "#EXT-X-ENDLIST\n" } else { text }
}

/// The segment of rank `i`, with its timestamps.
fn segment(i: usize, origin: f64) -> Vec<u8> {
    let mut data = SEGMENT.to_vec();
    let later = ((i as f64 * 2. + origin) * TS_CLOCK) as u64;
    data.as_chunks_mut::<PACKET>().0.iter_mut().for_each(|p| bring_back(p, TS_WRAP - later));
    data
}

fn stamps(data: &[u8], video: bool) -> Vec<f64> {
    data.as_chunks::<PACKET>()
        .0
        .iter()
        .filter_map(|p| pes(p))
        .filter(|p| p.video == video)
        .map(|p| p.pts as f64 / TS_CLOCK)
        .collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.11 // a frame of the test segment
}

// ------------------------------------------------------------ with mpv

/// What the relay is for: if FFmpeg stopped doing this, it could go.
#[test]
fn alone_mpv_asks_for_the_first_segment_before_the_resume_point() {
    let server = Server::start(Style::Relative, 0., true);
    let m = Headless::open(&server.master(), 41.);
    assert!(near(m.number("time-pos"), 41.));
    let asked = server.segments();
    assert_eq!(asked[0], 0);
    assert!(asked.contains(&20));
}

#[test]
fn the_server_only_converts_from_the_resume_point() {
    for style in [Style::Relative, Style::FromRoot, Style::Absolute] {
        let server = Server::start(style, 0., true);
        let relay = server.relay(41.);
        let m = Headless::open(&relay.url(), 41.);
        assert!(near(m.number("time-pos"), 41.), "{}", m.number("time-pos"));
        assert!(near(m.number("duration"), 60.), "{}", m.number("duration"));
        let asked = server.segments();
        assert_eq!(asked[0], 20);
        assert!(asked.iter().all(|i| *i >= 20), "{asked:?}");
        assert_eq!(asked.iter().filter(|i| **i == 20).count(), 1, "downloaded once");
        // (one conversion per `User-Agent`)
        let agents = server.agents.lock().unwrap();
        assert_eq!(agents.len(), 1, "{agents:?}");
    }
}

#[test]
fn the_whole_timeline_stays_reachable() {
    let server = Server::start(Style::Relative, 0., true);
    let relay = server.relay(41.);
    let m = Headless::open(&relay.url(), 41.);
    server.segments();
    // backward, forward, back into the segment served from here, and to the very beginning
    for (to, segment) in [(13., 6), (55., 27), (41., 20), (0., 0)] {
        m.seek(to);
        assert!(near(m.number("time-pos"), to), "{to}: {}", m.number("time-pos"));
        let asked = server.segments();
        // (what was being read ahead may still come; what mpv has kept is not asked again)
        assert!(asked.is_empty() || asked.contains(&segment), "{to}: {asked:?}");
        assert!(to == 0. || !asked.contains(&0), "{to}: {asked:?}");
    }
}

#[test]
fn a_reload_at_another_position_starts_there() {
    for (start, segment) in [(24.5, 12), (51., 25)] {
        let server = Server::start(Style::Relative, 0., true);
        let relay = server.relay(start);
        let m = Headless::open(&relay.url(), start);
        assert!(near(m.number("time-pos"), start));
        assert_eq!(server.segments()[0], segment);
    }
}

#[test]
fn a_resume_point_on_a_boundary_never_goes_back() {
    let server = Server::start(Style::Relative, 0., true);
    let relay = server.relay(40.);
    let m = Headless::open(&relay.url(), 40.);
    assert!(near(m.number("time-pos"), 40.));
    let asked = server.segments();
    assert!(asked.is_sorted() && asked[0] == 19, "{asked:?}");
}

#[test]
fn an_unexpected_stream_is_left_to_the_server() {
    // timestamps from elsewhere, then the very first segment
    for (origin, start) in [(3., 41.), (0., 1.5)] {
        let server = Server::start(Style::Relative, origin, true);
        let relay = server.relay(start);
        let m = Headless::open(&relay.url(), start);
        assert!(near(m.number("time-pos"), start), "{}", m.number("time-pos"));
        assert!(server.segments().contains(&0));
    }
}

// ------------------------------------------------------------ without

#[test]
fn only_mpv_gets_the_address_of_the_stream() {
    let server = Server::start(Style::Relative, 0., false);
    let relay = server.relay(41.);
    let get = |url: &str| {
        let agent: ureq::Agent =
            ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).build().into();
        let resp = agent.get(url).call().unwrap();
        let location = resp.headers().get("location").map(|l| l.to_str().unwrap().to_string());
        (resp.status().as_u16(), location)
    };
    assert_eq!(get(&format!("http://{}/main.m3u8", relay.addr)), (404, None));
    assert_eq!(get(&format!("http://{}/other/main.m3u8", relay.addr)), (404, None));
    assert!(server.asked.lock().unwrap().is_empty(), "nothing asked before mpv does");
    // (a playlist still being written: the server's own stream)
    assert_eq!(get(&relay.url()), (302, Some(server.master())));
    let addr = relay.addr;
    drop(relay);
    std::thread::sleep(Duration::from_millis(100));
    assert!(TcpStream::connect(addr).is_err());
}

#[test]
fn addresses_are_resolved_like_a_browser_does() {
    let base = "https://h:8920/jf/videos/f/main.m3u8?api_key=a/b&x=1";
    for (uri, full) in [
        ("hls1/0.ts?k=http://x/y", "https://h:8920/jf/videos/f/hls1/0.ts?k=http://x/y"),
        ("/jf/0.ts?a=1", "https://h:8920/jf/0.ts?a=1"),
        ("//cdn/0.ts", "https://cdn/0.ts"),
        ("http://o/0.ts?a", "http://o/0.ts?a"),
        ("?b", "https://h:8920/jf/videos/f/main.m3u8?b"),
    ] {
        assert_eq!(resolve(base, uri), full);
    }
    assert_eq!(resolve("http://h", "a.ts"), "http://h/a.ts");
}

#[test]
fn the_best_variant_is_kept() {
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=9,BANDWIDTH=5,CODECS=\"a,b\"\nlow\n\
                  #EXT-X-STREAM-INF:BANDWIDTH=7\n\nhigh?a=1\n#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=99,URI=\"i\"\n";
    assert_eq!(best_variant(master), Some("high?a=1"));
    assert_eq!(best_variant(&media(Style::Relative, "", true)), None);
}

#[test]
fn the_playlist_is_kept_whole_after_the_stand_in() {
    let list = Playlist::parse(&media(Style::Relative, "", true), "http://h/f/main.m3u8").unwrap();
    assert_eq!(list.segment_at(0.), Some((0, 0.)));
    assert_eq!(list.segment_at(41.), Some((20, 40.)));
    assert_eq!(list.segment_at(60.), None);
    let out = list.render("first", 20, "target");
    let again = Playlist::parse(&out, "http://h/f/x").unwrap();
    assert_eq!(again.segments.len(), COUNT + 1);
    assert_eq!(again.segments[0].1, "http://h/f/first");
    assert_eq!(again.segments[1].1, format!("http://h/f/hls1/main/0.ts?{TOKEN}&runtimeTicks=0"));
    assert_eq!(again.segments[21].1, "http://h/f/target");
    assert!(out.starts_with("#EXTM3U\n#EXT-X-PLAYLIST-TYPE:VOD\n"));
}

#[test]
fn other_kinds_of_playlists_are_refused() {
    let plain = media(Style::Relative, "", true);
    assert!(Playlist::parse(&media(Style::Relative, "", false), "http://h/").is_err());
    assert!(Playlist::parse("<html>", "http://h/").is_err());
    for tag in ["#EXT-X-MAP:URI=\"i.mp4\"", "#EXT-X-KEY:METHOD=AES-128", "#EXT-X-DISCONTINUITY"] {
        assert!(Playlist::parse(&plain.replacen("#EXTINF", &format!("{tag}\n#EXTINF"), 1), "http://h/").is_err());
    }
}

#[test]
fn the_stand_in_is_at_the_origin_of_time() {
    let first = stand_in(&segment(20, 0.), 40., 2., false).unwrap();
    let last = stamps(&first, true).into_iter().fold(0., f64::max);
    assert!(last > ORIGIN + 9., "{last}"); // enough for FFmpeg not to go on
    let start = stamps(&first, true).into_iter().chain(stamps(&first, false)).fold(f64::MAX, f64::min);
    assert!((start - ORIGIN + LEAD).abs() < 1e-4, "{start}");
    assert!(stand_in(&segment(20, 3.), 40., 2., false).is_err());
    // a TV recording, with its own origin
    let own = stand_in(&segment(20, 3.), 40., 2., true).unwrap();
    assert!(near(stamps(&own, true).into_iter().fold(f64::MAX, f64::min), ORIGIN + 3.));
    assert!(stand_in(b"", 40., 2., false).is_err());
    assert!(stand_in(&[0; PACKET], 40., 2., false).is_err());
    assert!(stand_in(&SEGMENT[..PACKET + 5], 40., 2., false).is_err());
}

#[test]
fn sound_from_before_the_picture_is_left_out() {
    // sound copied by the server from the key frame before: 5 s earlier
    let mut data = segment(20, 0.);
    let audio =
        data.as_chunks::<PACKET>().0.iter().find(|p| pes(&p[..]).is_some_and(|p| !p.video)).map(|p| pid(p)).unwrap();
    data.as_chunks_mut::<PACKET>()
        .0
        .iter_mut()
        .filter(|p| pid(&p[..]) == audio)
        .for_each(|p| bring_back(p, 5 * TS_CLOCK as u64));
    let first = stand_in(&data, 40., 2., false).unwrap();
    assert!(stamps(&first, false).is_empty() && !stamps(&data, false).is_empty());
    assert!((stamps(&first, true).into_iter().fold(f64::MAX, f64::min) - ORIGIN + LEAD).abs() < 1e-4);
}

#[test]
fn timestamps_wrap_and_keep_their_marker_bits() {
    let mut b = [0x21, 0, 1, 0, 1];
    for v in [0, 1, 0x1_2345_6789, TS_WRAP - 1] {
        write_stamp(&mut b, v);
        assert_eq!((read_stamp(&b), b[0] & 0xf1, b[2] & 1, b[4] & 1), (v, 0x21, 1, 1));
    }
}
