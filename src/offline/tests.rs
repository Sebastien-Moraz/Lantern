use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use super::download::{PARALLEL, extension, safe};
use super::index::write_index;
use super::progress::unix_time;
use super::*;
use crate::jellyfin::{Client, Item, MediaSource, Session};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

/// Folder of a test, deleted at its end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lantern-offline-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn files(&self) -> Vec<String> {
        let mut names: Vec<_> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SIZE: usize = 300_000;

fn film() -> Vec<u8> {
    (0..SIZE).map(|i| (i % 251) as u8).collect()
}

/// Pretend server of the film "film", in two versions "v1" and "v2".
#[derive(Default)]
struct Server {
    /// Requests received: "GET /path?query", with "@start" for a range, then the body.
    asked: Mutex<Vec<String>>,
    /// The film is cut there by the first request of it.
    cut_at: Option<usize>,
    /// The film stops there, the connection staying open.
    stall_at: Option<usize>,
    /// The film is refused.
    refuse: bool,
    /// `UserData` of the film.
    user_data: &'static str,
}

impl Server {
    fn start(self) -> (Arc<Self>, Client) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let session = Session {
            server: format!("http://{}", listener.local_addr().unwrap()),
            user_id: "user".into(),
            token: "top-secret".into(),
            ..Default::default()
        };
        let this = Arc::new(self);
        let server = this.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let server = server.clone();
                std::thread::spawn(move || server.answer(stream.unwrap()));
            }
        });
        (this, Client::new(session))
    }

    fn asked(&self, what: &str) -> Vec<String> {
        lock(&self.asked).iter().filter(|a| a.contains(what)).cloned().collect()
    }

    fn answer(&self, stream: TcpStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let head: Vec<String> = reader.by_ref().lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
        let Some(request) = head.first() else { return };
        let header =
            |name: &str| head.iter().find_map(|l| l.to_lowercase().strip_prefix(name).map(|v| v.trim().to_string()));
        let mut body = vec![0; header("content-length:").map_or(0, |l| l.parse().unwrap())];
        reader.read_exact(&mut body).unwrap();
        let start = header("range:").map(|r| r["bytes=".len()..].trim_end_matches('-').parse::<usize>().unwrap());
        let target = request.rsplit_once(' ').unwrap().0;
        let films = {
            let mut asked = lock(&self.asked);
            let at = start.map_or(String::new(), |s| format!("@{s}"));
            asked.push(format!("{target}{at} {}", String::from_utf8_lossy(&body)));
            asked.iter().filter(|a| a.contains("/Download")).count()
        };
        if target.ends_with("/Download") {
            return self.send_film(stream, start, films);
        }
        let item = format!(
            r#"{{"Id":"film","Name":"Film","Type":"Movie","RunTimeTicks":10000000000,"UserData":{},
            "ImageTags":{{"Primary":"t"}},"MediaSources":[
            {{"Id":"v1","Container":"mkv","Size":{SIZE},"TranscodingUrl":"/x?api_key=top-secret","MediaStreams":[
              {{"Type":"Subtitle","Index":3,"IsExternal":true,"Codec":"ass","DeliveryUrl":"/s?api_key=top-secret"}},
              {{"Type":"Subtitle","Index":4,"Codec":"subrip"}}]}},
            {{"Id":"v2","Path":"/films/Film.MP4"}}]}}"#,
            if self.user_data.is_empty() { "{}" } else { self.user_data }
        );
        let body = match target {
            t if t.starts_with("GET /Items/film?") => item,
            t if t.starts_with("GET /Items?") => format!(r#"{{"Items":[{item}]}}"#),
            t if t.contains("/Subtitles/3/0/Stream.ass") => "subtitle".into(),
            t if t.contains("/Images/Primary") => "poster".into(),
            t if t.contains("/MediaSegments/") => r#"{"Items":[{"Type":"Intro","StartTicks":1,"EndTicks":2}]}"#.into(),
            t if t.contains("/Ancestors") => "[]".into(),
            _ => String::new(),
        };
        let mut stream = stream;
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    }

    fn send_film(&self, mut stream: TcpStream, start: Option<usize>, count: usize) {
        if self.refuse {
            let _ = write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return;
        }
        let film = film();
        let from = start.unwrap_or(0);
        let head = match start {
            Some(s) => format!("206 Partial Content\r\nContent-Range: bytes {s}-{}/{SIZE}", SIZE - 1),
            None => "200 OK".into(),
        };
        let _ = write!(stream, "HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", SIZE - from);
        let end = self.stall_at.or(self.cut_at.filter(|_| count == 1)).unwrap_or(SIZE);
        let _ = stream.write_all(&film[from..end]);
        if self.stall_at.is_some() {
            // until the client leaves
            let _ = stream.read(&mut [0]);
        }
    }
}

#[track_caller]
fn wait_until(what: impl Fn() -> bool) {
    let start = std::time::Instant::now();
    while !what() {
        assert!(start.elapsed() < Duration::from_secs(20), "waited too long");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn film_item() -> Item {
    Item { id: "film".into(), name: "Film".into(), can_download: true, ..Default::default() }
}

/// Entry of the list, with its files, without any server.
fn add(offline: &Offline, session: &Session, item: Item, size: u64) -> Key {
    let dir = &offline.0.dir;
    let file = |name: String| {
        std::fs::write(dir.join(&name), "x").unwrap();
        dir.join(name)
    };
    let d = Download {
        source_id: "v1".into(),
        server: session.server.clone(),
        user_id: session.user_id.clone(),
        file_path: file(format!("{}.mkv", item.id)),
        subtitles: vec![(3, "ass".into(), file(format!("{}.sub.3.ass", item.id)))],
        poster_path: Some(file(format!("{}.jpg", item.id))),
        size_bytes: size,
        item,
        ..Default::default()
    };
    let key = d.key();
    offline.change(|list| list.push(d)).unwrap();
    key
}

fn account(user: &str) -> Session {
    Session { server: "http://127.0.0.1:9".into(), user_id: user.into(), ..Default::default() }
}

#[test]
fn a_download_is_complete_listed_and_holds_no_token() {
    let folder = Folder::new("complete");
    let (server, client) = Server { user_data: r#"{"PlaybackPositionTicks":50000000}"#, ..Default::default() }.start();
    let offline = Offline::open(folder.0.clone());
    offline.start(&client, &film_item(), "v1");
    wait_until(|| !offline.busy());
    assert_eq!(folder.files(), ["film.jpg", "film.mkv", "film.sub.3.ass", "index.json"]);
    assert_eq!(std::fs::read(folder.0.join("film.mkv")).unwrap(), film());
    assert!(!std::fs::read_to_string(folder.0.join("index.json")).unwrap().contains("top-secret"));
    assert!(server.asked("api_key").is_empty());

    // still there after a restart
    let d = Offline::open(folder.0.clone()).find(client.session(), "film", Some("v1")).unwrap();
    assert_eq!((d.item.name.as_str(), d.source().unwrap().media_streams.len()), ("Film", 2));
    assert_eq!(d.subtitles, [(3, "ass".to_string(), folder.0.join("film.sub.3.ass"))]);
    assert_eq!(d.size_bytes, SIZE as u64 + 8 + 6);
    assert_eq!((d.local_position_ticks, d.dirty, d.segments.len()), (50_000_000, false, 1));
    assert_eq!(d.watched_item().progress(), Some(0.005));
}

#[test]
fn a_download_goes_on_where_the_connection_was_cut() {
    let folder = Folder::new("cut");
    let (server, client) = Server { cut_at: Some(100_000), ..Default::default() }.start();
    let offline = Offline::open(folder.0.clone());
    offline.start(&client, &film_item(), "v1");
    wait_until(|| !offline.busy());
    assert_eq!(std::fs::read(folder.0.join("film.mkv")).unwrap(), film());
    // the permission-checked endpoint, range included
    let asked = server.asked("/Download");
    assert_eq!(asked.len(), 2);
    assert!(asked.iter().all(|a| a.starts_with("GET /Items/v1/Download")), "{asked:?}");
    assert!(asked[1].contains("@100000"), "{asked:?}");
}

#[test]
fn two_versions_have_their_own_files() {
    let folder = Folder::new("versions");
    let (server, client) = Server::default().start();
    let offline = Offline::open(folder.0.clone());
    offline.start(&client, &film_item(), "v1");
    wait_until(|| !offline.busy());
    offline.start(&client, &film_item(), "v2");
    wait_until(|| !offline.busy());
    // each version is downloaded as the item it is for the server
    assert_eq!(server.asked("GET /Items/v2/Download").len(), 1);
    let file = |v| offline.find(client.session(), "film", Some(v)).unwrap().file_path;
    assert_eq!((file("v1"), file("v2")), (folder.0.join("film.mkv"), folder.0.join("film-2.mp4")));
}

#[test]
fn a_cancelled_download_leaves_nothing() {
    let folder = Folder::new("cancel");
    let (_, client) = Server { stall_at: Some(100_000), ..Default::default() }.start();
    let offline = Offline::open(folder.0.clone());
    offline.start(&client, &film_item(), "v1");
    let key = Key::new(client.session(), "film", "v1");
    let active = offline.active_one(&key).unwrap();
    wait_until(|| active.bytes().0 >= 100_000);
    assert!(folder.files().contains(&"film.part".to_string()));
    assert_eq!(active.bytes().1, SIZE as u64);
    offline.cancel(&key);
    assert!(offline.active(client.session()).is_empty() && !offline.busy());
    // (the thread notices it with the next bytes, or within a few seconds: here, the end
    // of the app)
    offline.shutdown();
    assert!(!folder.files().contains(&"film.part".to_string()));
    assert_eq!(offline.count(client.session()), 0);
}

#[test]
fn a_cancelled_thread_deletes_what_it_wrote() {
    let folder = Folder::new("cancelled-thread");
    let (server, client) = Server::default().start();
    let offline = Offline::open(folder.0.clone());
    let key = Key::new(client.session(), "film", "v1");
    let active = Active {
        key,
        item: film_item(),
        received: Default::default(),
        total: Default::default(),
        waiting: Default::default(),
        cancel: Arc::new(AtomicBool::new(true)),
        error: Default::default(),
    };
    assert!(offline.download(&client, &active, "film").is_err());
    assert!(folder.files().is_empty(), "{:?}", folder.files());
    assert!(server.asked("/Download").is_empty());
}

#[test]
fn a_failed_download_leaves_no_file_and_can_be_forgotten() {
    let folder = Folder::new("failed");
    let (server, client) = Server { refuse: true, ..Default::default() }.start();
    let offline = Offline::open(folder.0.clone());
    offline.start(&client, &film_item(), "v1");
    wait_until(|| !offline.busy());
    let failed = &offline.active(client.session())[0];
    assert!(failed.error().unwrap().contains("403"));
    // refused for good: not asked again
    assert_eq!(server.asked("/Download").len(), 1);
    assert!(folder.files().is_empty(), "{:?}", folder.files());
    offline.cancel(&failed.key);
    assert!(offline.active(client.session()).is_empty());
}

#[test]
fn nothing_is_downloaded_without_the_permission() {
    let folder = Folder::new("not-allowed");
    let (server, client) = Server::default().start();
    let offline = Offline::open(folder.0.clone());
    offline.start(&client, &Item { can_download: false, ..film_item() }, "v1");
    assert!(!offline.busy() && offline.active(client.session()).is_empty());
    assert!(server.asked("").is_empty());
}

#[test]
fn abandoned_parts_are_deleted_at_startup() {
    let folder = Folder::new("parts");
    for (name, age) in [("old.part", 3600), ("recent.part", 0), ("old.mkv", 3600)] {
        let file = std::fs::File::create(folder.0.join(name)).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
    }
    Offline::open(folder.0.clone());
    assert_eq!(folder.files(), ["old.mkv", "recent.part"]);
}

#[test]
fn an_unreadable_index_is_put_aside() {
    let folder = Folder::new("unreadable");
    std::fs::write(folder.0.join("index.json"), "[{").unwrap();
    assert_eq!(Offline::open(folder.0.clone()).count(&account("a")), 0);
    assert_eq!(folder.files(), ["index.json.bad"]);
}

#[test]
fn an_index_the_disk_does_not_give_is_left_alone() {
    let folder = Folder::new("disk-error");
    // (a folder in its place: reading it fails, whoever runs the test)
    std::fs::create_dir(folder.0.join("index.json")).unwrap();
    let offline = Offline::open(folder.0.clone());
    assert_eq!(folder.files(), ["index.json"]);
    assert!(offline.change(|list| list.clear()).is_err());
    // back again: nothing was lost
    std::fs::remove_dir(folder.0.join("index.json")).unwrap();
    let kept = Download { item: film_item(), source_id: "v1".into(), ..Default::default() };
    write_index(&folder.0, &[kept]).unwrap();
    offline.change(|_| ()).unwrap();
    assert_eq!(offline.state().downloads.len(), 1);
    assert_eq!(folder.files(), ["index.json"]);
}

#[test]
fn a_download_never_replaces_a_file_the_list_does_not_know() {
    let folder = Folder::new("unknown-file");
    std::fs::write(folder.0.join("film.mkv"), "precious").unwrap();
    let (_, client) = Server::default().start();
    let offline = Offline::open(folder.0.clone());
    offline.start(&client, &film_item(), "v1");
    wait_until(|| !offline.busy());
    assert_eq!(std::fs::read(folder.0.join("film.mkv")).unwrap(), b"precious");
    let d = offline.find(client.session(), "film", Some("v1")).unwrap();
    assert_eq!(d.file_path, folder.0.join("film-2.mkv"));
}

#[test]
fn a_stalled_download_stops_soon_after_it_is_cancelled() {
    let folder = Folder::new("stalled");
    let (_, client) = Server { stall_at: Some(100_000), ..Default::default() }.start();
    let offline = Offline::open(folder.0.clone());
    // two run, the third waits for its turn
    let keys = ["a", "b", "c"].map(|id| Key::new(client.session(), "film", id));
    let turn = |key: &Key| Active {
        key: Key { source_id: "v1".into(), ..key.clone() },
        item: film_item(),
        received: Default::default(),
        total: Default::default(),
        waiting: AtomicBool::new(true),
        cancel: Default::default(),
        error: Default::default(),
    };
    let all: Vec<_> = keys.iter().map(|k| Arc::new(turn(k))).collect();
    let threads: Vec<_> = all
        .iter()
        .map(|a| {
            let (offline, client, a) = (offline.clone(), client.clone(), a.clone());
            std::thread::spawn(move || offline.run(&client, &a))
        })
        .collect();
    wait_until(|| all.iter().filter(|a| a.bytes().0 >= 100_000).count() == PARALLEL);
    assert_eq!(all.iter().filter(|a| a.waiting()).count(), 1);
    let start = std::time::Instant::now();
    all.iter().for_each(|a| a.cancel.store(true, Ordering::Relaxed));
    offline.0.turn.notify_all();
    threads.into_iter().for_each(|t| t.join().unwrap());
    assert!(start.elapsed() < Duration::from_secs(9), "{:?}", start.elapsed());
    assert!(folder.files().is_empty(), "{:?}", folder.files());
}

#[test]
fn deleting_removes_every_file_and_frees_the_space() {
    let folder = Folder::new("delete");
    let offline = Offline::open(folder.0.clone());
    let (a, b) = (account("a"), account("b"));
    let key = add(&offline, &a, film_item(), 1000);
    add(&offline, &a, Item { id: "other".into(), ..Default::default() }, 200);
    add(&offline, &b, Item { id: "theirs".into(), ..Default::default() }, 30);
    let usage = || (offline.snapshot(&a).mine, offline.snapshot(&a).others);
    assert_eq!(usage(), (1200, 30));
    offline.delete(&key).unwrap();
    assert_eq!(usage(), (200, 30));
    assert!(!folder.files().iter().any(|f| f.starts_with("film")));
    assert_eq!(Offline::open(folder.0.clone()).count(&a), 1);
}

#[test]
fn a_mark_set_by_hand_is_shown_at_once_and_written_just_after() {
    let folder = Folder::new("mark");
    let offline = Offline::open(folder.0.clone());
    let a = account("a");
    add(&offline, &a, film_item(), 1);
    let on_disk = || read_index(&folder.0).ok().unwrap()[0].local_played;
    {
        // the index is being written by someone else: nothing waits for it
        let _disk = lock(&offline.0.disk);
        assert!(offline.record_played(&a, "film", true).is_some());
        assert!(offline.record_played(&a, "unknown", true).is_none());
        let d = &offline.snapshot(&a).done[0].0;
        assert!(d.local_played && d.dirty);
        assert!(!on_disk());
    }
    wait_until(on_disk);
    // the last one wins, and the end of the app waits for it
    offline.record_played(&a, "film", true).unwrap();
    let last = offline.record_played(&a, "film", false).unwrap();
    offline.shutdown();
    assert!(!on_disk() && offline.state().pending.is_empty());
    offline.mark_synced(&a, "film", &last);
    assert!(!Offline::open(folder.0.clone()).has_unsent(&a));
}

#[test]
fn a_change_does_not_lose_the_marks_still_to_be_written() {
    let folder = Folder::new("pending");
    let offline = Offline::open(folder.0.clone());
    let a = account("a");
    add(&offline, &a, film_item(), 1);
    let mark = |played| offline.mark(&a, "film", 0, played).unwrap();
    // (made before the state is locked: `mark` looks at it too)
    let (first, second) = (mark(true), mark(false));
    offline.state().pending.push(first);
    // another one comes while the index is being written
    offline
        .change(|list| {
            assert!(list[0].local_played);
            offline.state().pending.push(second);
        })
        .unwrap();
    assert!(read_index(&folder.0).ok().unwrap()[0].local_played);
    assert!(!offline.find(&a, "film", None).unwrap().local_played);
    assert_eq!(offline.state().pending.len(), 1);
    offline.flush();
    assert!(!read_index(&folder.0).ok().unwrap()[0].local_played);
}

#[test]
fn a_download_being_deleted_is_hidden_and_the_end_of_the_app_finishes_it() {
    let folder = Folder::new("delete-soon");
    let offline = Offline::open(folder.0.clone());
    let a = account("a");
    let key = add(&offline, &a, film_item(), 10);
    offline.delete_soon(&key);
    assert!(!offline.has(&key) && offline.version(&a, "film").is_none() && offline.poster(&a, "film").is_none());
    let seen = offline.snapshot(&a);
    assert!(seen.done.is_empty() && seen.mine == 0);
    assert_eq!(offline.count(&a), 0);
    assert!(folder.files().contains(&"film.mkv".to_string()));
    offline.shutdown();
    assert_eq!(folder.files(), ["index.json"]);
    assert!(offline.state().deleting.is_empty());
}

#[test]
fn a_file_deleted_by_something_else_can_be_downloaded_again() {
    let folder = Folder::new("gone");
    let (_, client) = Server::default().start();
    let offline = Offline::open(folder.0.clone());
    let session = client.session().clone();
    let key = add(&offline, &session, film_item(), 10);
    assert!(!offline.check_files());
    assert!(offline.has(&key) && offline.snapshot(&session).done[0].1);
    std::fs::remove_file(folder.0.join("film.mkv")).unwrap();
    assert!(offline.check_files());
    assert!(!offline.has(&key) && !offline.snapshot(&session).done[0].1);

    offline.start(&client, &film_item(), "v1");
    wait_until(|| !offline.busy());
    assert!(offline.has(&key));
    let done = offline.snapshot(&session).done;
    assert_eq!((done.len(), done[0].1), (1, true));
    assert!(done[0].0.file_path.is_file());
    // nothing is left of the old one: the film, its poster, its subtitle, the index
    assert_eq!(folder.files().len(), 4, "{:?}", folder.files());
}

#[test]
fn progress_is_kept_until_the_server_knows() {
    let folder = Folder::new("dirty");
    let offline = Offline::open(folder.0.clone());
    let a = account("a");
    add(&offline, &a, Item { run_time_ticks: Some(10_000_000_000), ..film_item() }, 1);
    assert!(offline.record(&a, "film", 0., 1000.).is_none()); // not started
    assert!(offline.record(&a, "unknown", 10., 1000.).is_none());
    assert!(offline.record(&account("b"), "film", 10., 1000.).is_none());
    let first = offline.record(&a, "film", 100., 1000.).unwrap();
    let second = offline.record(&a, "film", 250., 1000.).unwrap();

    // the answer to an older progress does not settle the last one
    offline.mark_synced(&a, "film", &first);
    let again = Offline::open(folder.0.clone());
    assert!(again.has_unsent(&a) && !again.has_unsent(&account("b")));
    let mut item = film_item();
    item.run_time_ticks = Some(10_000_000_000);
    again.overlay(&a, &mut item);
    assert_eq!((item.resume_secs(), item.progress(), item.played()), (250., Some(0.25), false));
    offline.mark_synced(&a, "film", &second);
    assert!(!offline.has_unsent(&a));

    // the end counts as watched, from the start next time
    offline.record(&a, "film", 950., 1000.).unwrap();
    let item = offline.find(&a, "film", None).unwrap().watched_item();
    assert_eq!((item.resume_secs(), item.played()), (0., true));
}

#[test]
fn sync_sends_what_was_watched_offline() {
    let folder = Folder::new("sync");
    let (server, client) =
        Server { user_data: r#"{"LastPlayedDate":"2020-01-01T00:00:00.0000000Z"}"#, ..Default::default() }.start();
    let session = client.session().clone();
    let offline = Offline::open(folder.0.clone());
    let key = add(&offline, &session, film_item(), 1);
    offline.record(&session, "film", 100., 1000.).unwrap();
    // deleted meanwhile: nowhere to be seen, but still to be told
    offline.delete(&key).unwrap();
    assert_eq!((offline.count(&session), offline.has_unsent(&session)), (0, true));

    offline.set_playing(Some("film"));
    offline.sync(&client).unwrap();
    assert!(offline.has_unsent(&session), "being played");
    offline.set_playing(None);
    offline.sync(&client).unwrap();
    let sent = server.asked("/Sessions/Playing/Stopped");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains(r#""PositionTicks": 1000000000"#), "{}", sent[0]);
    assert!(!offline.has_unsent(&session));
    assert!(read_index(&folder.0).is_ok_and(|l| l.is_empty()));

    // watched to the end
    add(&offline, &session, film_item(), 1);
    offline.record(&session, "film", 990., 1000.).unwrap();
    offline.sync(&client).unwrap();
    assert_eq!(server.asked("POST /UserPlayedItems/film").len(), 1);
    assert!(!offline.has_unsent(&session));
}

#[test]
fn a_later_playback_elsewhere_wins() {
    let folder = Folder::new("elsewhere");
    let (server, client) = Server {
        user_data: r#"{"PlaybackPositionTicks":70,"LastPlayedDate":"2100-01-01T00:00:00Z"}"#,
        ..Default::default()
    }
    .start();
    let session = client.session().clone();
    let offline = Offline::open(folder.0.clone());
    add(&offline, &session, film_item(), 1);
    offline.record(&session, "film", 100., 1000.).unwrap();
    offline.sync(&client).unwrap();
    assert!(server.asked("POST").is_empty());
    let d = offline.find(&session, "film", None).unwrap();
    assert_eq!((d.local_position_ticks, d.dirty), (70, false));
}

#[test]
fn without_the_server_nothing_is_lost() {
    let folder = Folder::new("unreachable");
    // (a port nobody listens to any more)
    let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let session = Session { server: format!("http://127.0.0.1:{port}"), ..account("a") };
    let offline = Offline::open(folder.0.clone());
    add(&offline, &session, film_item(), 1);
    offline.record(&session, "film", 100., 1000.).unwrap();
    assert!(offline.sync(&Client::new(session.clone())).is_err());
    assert!(Offline::open(folder.0.clone()).has_unsent(&session));
}

#[test]
fn the_next_episode_is_the_one_that_directly_follows() {
    let folder = Folder::new("next");
    let offline = Offline::open(folder.0.clone());
    let a = account("a");
    let episode = |season, number| Item {
        id: format!("s{season}e{number}"),
        series_id: Some("series".into()),
        parent_index_number: Some(season),
        index_number: Some(number),
        ..Default::default()
    };
    for (s, e) in [(1, 1), (1, 2), (1, 4), (2, 1)] {
        add(&offline, &a, episode(s, e), 1);
    }
    let next = |s, e| offline.next_episode(&a, &episode(s, e)).map(|i| i.id);
    assert_eq!(next(1, 1).as_deref(), Some("s1e2"));
    assert_eq!(next(1, 2), None); // the third one is missing
    assert_eq!(next(1, 4).as_deref(), Some("s2e1"));
    assert_eq!(next(2, 1), None);
    // a deleted episode, kept only until the server is told, no longer counts
    offline.record(&a, "s1e4", 100., 1000.).unwrap();
    offline.delete(&Key::new(&a, "s1e4", "v1")).unwrap();
    assert!(offline.state().downloads.iter().any(|d| d.item.id == "s1e4" && d.deleted));
    assert_eq!(next(1, 2).as_deref(), Some("s2e1"));
}

#[test]
fn file_names_come_out_safe() {
    assert_eq!(safe("../../a-b1"), "a-b1");
    let ext = |path: Option<&str>, container: Option<&str>| {
        let own = |s: Option<&str>| s.map(str::to_string);
        extension(&MediaSource { path: own(path), container: own(container), ..Default::default() })
    };
    assert_eq!(ext(Some("/films/A.B.MKV"), None), "mkv");
    assert_eq!(ext(Some("D:\\films.old\\film"), Some("mov,mp4,m4a")), "mov");
    assert_eq!(ext(None, Some("../x")), "x");
    assert_eq!(ext(Some("film.part"), None), "mkv");
}

#[test]
fn dates_of_the_server_are_read() {
    assert_eq!(unix_time("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(unix_time("2024-02-29T12:30:05.1234567Z"), Some(1_709_209_805));
    assert_eq!(unix_time("2024-02-29T14:30:05.1234567+02:00"), Some(1_709_209_805));
    assert_eq!(unix_time("2024-02-29T07:30:05-0500"), Some(1_709_209_805));
    assert_eq!(unix_time("nonsense"), None);
    assert_eq!(unix_time("1969-12-31T23:59:59Z"), None);
}
