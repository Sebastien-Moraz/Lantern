use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::time::Duration;

use serde_json::json;

use super::library::{library_types, parallel};
use super::playback::{capabilities_body, transcode_body, warm_zones};
use super::*;

static GO_ON: AtomicBool = AtomicBool::new(false);

/// First line of the request `call` sends ("GET /path HTTP/1.1"), which a pretend
/// server answers with `body`.
fn request_line<R>(body: &'static str, call: impl FnOnce(&Client) -> Result<R>) -> (String, R) {
    use std::io::{BufRead, BufReader, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let session = Session {
        server: format!("http://{}", server.local_addr().unwrap()),
        user_id: "user1".into(),
        ..Default::default()
    };
    let answered = std::thread::spawn(move || {
        let mut stream = server.accept().unwrap().0;
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map(|l| l.unwrap());
        let first = lines.next().unwrap();
        lines.find(|l| l.is_empty()); // (end of the headers)
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        first
    });
    let r = call(&Client::new(session)).unwrap();
    (answered.join().unwrap(), r)
}

#[test]
fn the_download_permission_is_read_and_denied_when_absent() {
    let allowed = |json: &str| serde_json::from_str::<Item>(json).unwrap().can_download;
    assert!(allowed(r#"{"CanDownload":true}"#));
    assert!(!allowed(r#"{"CanDownload":false}"#));
    assert!(!allowed("{}"));
    let (item, target) = asked(r#"{"CanDownload":true}"#, |c| c.item("film"));
    assert!(item.can_download && target.contains("CanDownload"), "{target}");
}

#[test]
fn a_playback_is_handed_off_with_all_it_needs() {
    let (line, _) = request_line("", |c| c.send_play_command("s1", "film", 905_000_000, Some("v2"), Some(2), Some(-1)));
    assert_eq!(
        line,
        "POST /Sessions/s1/Playing?PlayCommand=PlayNow&ItemIds=film&StartPositionTicks=905000000\
         &MediaSourceId=v2&AudioStreamIndex=2&SubtitleStreamIndex=-1 HTTP/1.1"
    );
    let (line, _) = request_line("", |c| c.send_play_command("s1", "film", -5, None, None, None));
    assert_eq!(line, "POST /Sessions/s1/Playing?PlayCommand=PlayNow&ItemIds=film&StartPositionTicks=0 HTTP/1.1");
    let (line, _) = request_line("", |c| c.send_playback_rate("s1", 1.5));
    assert_eq!(line, "POST /Sessions/s1/Command HTTP/1.1");
}

#[test]
fn the_devices_this_account_can_drive_are_asked_for() {
    let body = r#"[{"Id":"s1","UserId":"user1","DeviceId":"tv","DeviceName":"Salon","Client":"Lantern","SupportsRemoteControl":true},
        {"Id":"s2","UserId":"user2","DeviceId":"tv2","DeviceName":"Chambre","Client":"Lantern","SupportsRemoteControl":true}]"#;
    let (line, found) = request_line(body, |c| c.list_sessions());
    assert_eq!(line, "GET /Sessions?controllableByUserId=user1 HTTP/1.1");
    assert_eq!((found.len(), found[0].session_id.as_str(), found[0].is_lantern), (1, "s1", true));
}

#[test]
fn favorites_are_set_and_removed() {
    let (line, _) = request_line("{}", |c| c.set_favorite("i", true));
    assert_eq!(line, "POST /UserFavoriteItems/i?userId=user1 HTTP/1.1");
    let (line, _) = request_line("{}", |c| c.set_favorite("i", false));
    assert_eq!(line, "DELETE /UserFavoriteItems/i?userId=user1 HTTP/1.1");
}

#[test]
fn the_resume_point_is_cleared_without_a_watched_mark() {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let session = Session {
        server: format!("http://{}", server.local_addr().unwrap()),
        user_id: "user1".into(),
        ..Default::default()
    };
    let received = std::thread::spawn(move || {
        let mut stream = server.accept().unwrap().0;
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut request = Vec::new();
        // (the body is the end of the request: a single JSON object)
        while !request.ends_with(b"}") {
            let mut part = [0; 1024];
            match stream.read(&mut part).unwrap() {
                0 => break,
                n => request.extend_from_slice(&part[..n]),
            }
        }
        write!(stream, "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").unwrap();
        String::from_utf8(request).unwrap()
    });
    Client::new(session).clear_resume("i").unwrap();
    let request = received.join().unwrap();
    assert!(request.starts_with("POST /UserItems/i/UserData?userId=user1 HTTP/1.1"), "{request}");
    let body: serde_json::Value = serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body, json!({ "PlaybackPositionTicks": 0, "Played": false }));
}

#[test]
fn favorite_films_and_series_are_listed() {
    let body = r#"{"Items":[{"Id":"a","UserData":{"IsFavorite":true}},{"Id":"b"}]}"#;
    let (line, items) = request_line(body, |c| c.favorites(20));
    for param in ["isFavorite=true", "recursive=true", "limit=20", "userId=user1"] {
        assert!(line.contains(param), "{line}");
    }
    assert!(line.contains("includeItemTypes=Movie,Series") || line.contains("includeItemTypes=Movie%2CSeries"));
    assert_eq!(items.iter().map(|i| i.favorite()).collect::<Vec<_>>(), [true, false]);
}

#[test]
fn a_library_is_filtered_on_favorites_only_when_asked() {
    let lib = Item { id: "lib".into(), ..Default::default() };
    for favorites_only in [true, false] {
        let query = LibraryQuery { favorites_only, ..Default::default() };
        let (line, _) = request_line(r#"{"Items":[]}"#, |c| c.library(&lib, &query, 0, 10));
        assert!(line.contains("parentId=lib"), "{line}");
        assert_eq!(line.contains("isFavorite=true"), favorites_only, "{line}");
    }
}

#[test]
fn the_avatar_is_on_the_accounts_server_with_its_tag() {
    let mut s = Session { server: "http://host/jf".into(), user_id: "u1".into(), ..Default::default() };
    let plain = "http://host/jf/Users/u1/Images/Primary?maxWidth=96&quality=90&format=Jpg";
    assert_eq!(s.user_image_url(96).as_deref(), Some(plain));
    s.primary_image_tag = Some("abc".into());
    assert_eq!(s.user_image_url(96), Some(format!("{plain}&tag=abc")));
    s.user_id.clear();
    assert_eq!(s.user_image_url(96), None);
}

#[test]
fn the_avatar_tag_is_read_from_the_sign_in() {
    let auth: AuthResult =
        serde_json::from_str(r#"{"User":{"Id":"u1","Name":"Seb","PrimaryImageTag":"abc"},"AccessToken":"t"}"#).unwrap();
    assert_eq!(auth.user.primary_image_tag.as_deref(), Some("abc"));
    let s = Client::new(Session::default()).with_auth(&auth, "Server");
    assert_eq!(s.session().primary_image_tag.as_deref(), Some("abc"));
    // a session saved before avatars
    let old = r#"{"server":"s","server_name":"n","user_id":"u","user_name":"n","token":"t","device_id":"d"}"#;
    assert_eq!(serde_json::from_str::<Session>(old).unwrap().primary_image_tag, None);
}

#[test]
fn capabilities_offer_remote_control_of_videos() {
    let body = capabilities_body();
    assert_eq!(body["PlayableMediaTypes"], json!(["Video"]));
    assert_eq!(body["SupportedCommands"], json!(["PlayState", "Play", "PlayNext", "SendString"]));
    assert_eq!(body["SupportsMediaControl"], true);
    assert_eq!(body["SupportsPersistentIdentifier"], true);
}

#[test]
fn sync_play_groups_are_listed() {
    let body = r#"[{"GroupId":"g1","GroupName":"Soirée","State":"Playing","Participants":["Ana","Bob"],
        "LastUpdatedAt":"2026-01-01T00:00:00.0000000Z"}]"#;
    let (line, groups) = request_line(body, |c| c.sync_play_groups());
    assert_eq!(line, "GET /SyncPlay/List HTTP/1.1");
    assert_eq!((groups[0].group_id.as_str(), groups[0].participants.len()), ("g1", 2));
}

#[test]
fn sync_play_requests_are_posted() {
    let (line, _) = request_line("", |c| c.sync_play(&syncplay::Request::Pause));
    assert_eq!(line, "POST /SyncPlay/Pause HTTP/1.1");
    let (line, _) = request_line("{}", |c| c.sync_play(&syncplay::Request::Join { group_id: "g".into() }));
    assert_eq!(line, "POST /SyncPlay/Join HTTP/1.1");
}

/// Pretend server answering `answer(target)`; returns a client and the targets asked.
fn server(answer: fn(&str) -> &'static str) -> (Client, Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(&stream).lines();
            let first = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
            let target = first.split(' ').nth(1).unwrap().to_string();
            let body = answer(&target);
            log.lock().unwrap().push(target);
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                .unwrap();
        }
    });
    let session = Session { server: address, user_id: "u".into(), ..Default::default() };
    (Client::new(session), asked)
}

fn ids(items: &[Item]) -> Vec<&str> {
    items.iter().map(|i| i.id.as_str()).collect()
}

#[test]
fn a_playlist_keeps_its_order_and_lists_a_title_once() {
    let (client, asked) = server(|_| r#"{"Items":[{"Id":"c"},{"Id":"a"},{"Id":"c"},{"Id":"b"}]}"#);
    let list = Item { id: "p".into(), kind: "Playlist".into(), ..Default::default() };
    let page = client.library(&list, &LibraryQuery::default(), 1, 5).unwrap();
    assert_eq!((ids(&page.items), page.total_record_count), (vec!["a", "b"], 3));
    assert!(client.library_filters(&list).unwrap().genres.is_empty());
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].starts_with("/Playlists/p/Items?userId=u&"), "{}", asked[0]);
}

#[test]
fn the_playlists_library_lists_playlists() {
    let view = Item { collection_type: Some("playlists".into()), ..Default::default() };
    assert_eq!(library_types(&view), "Playlist");
}

#[test]
fn the_collections_of_a_film_are_those_holding_it() {
    let (client, asked) = server(|target| {
        if target.contains("parentId=yes") {
            r#"{"Items":[{"Id":"other"},{"Id":"film"}]}"#
        } else if target.contains("parentId=no") {
            r#"{"Items":[{"Id":"other"}]}"#
        } else {
            r#"{"Items":[{"Id":"no","Type":"BoxSet"},{"Id":"yes","Type":"BoxSet"}]}"#
        }
    });
    assert_eq!(ids(&client.collections_of("film", &GO_ON).unwrap()), ["yes"]);
    assert_eq!(asked.lock().unwrap().len(), 3);
    for param in ["enableImages=false", "enableUserData=false", "enableTotalRecordCount=false"] {
        assert!(asked.lock().unwrap()[1..].iter().all(|t| t.contains(param)), "{param}");
    }
    // the other films need no other request, until the library changes
    assert_eq!(ids(&client.collections_of("other", &GO_ON).unwrap()), ["no", "yes"]);
    assert!(client.collections_of("alone", &GO_ON).unwrap().is_empty());
    assert_eq!(asked.lock().unwrap().len(), 3);
    client.forget_catalogue();
    assert_eq!(ids(&client.collections_of("film", &GO_ON).unwrap()), ["yes"]);
    assert_eq!(asked.lock().unwrap().len(), 6);
}

#[test]
fn a_search_of_collections_given_up_is_not_kept() {
    let (client, asked) =
        server(
            |target| {
                if target.contains("parentId") { r#"{"Items":[{"Id":"film"}]}"# } else { r#"{"Items":[{"Id":"c"}]}"# }
            },
        );
    assert!(client.collections_of("film", &AtomicBool::new(true)).is_err());
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(ids(&client.collections_of("film", &GO_ON).unwrap()), ["c"]);
    // what was learnt before a change of the library is not kept after it
    let before = client.known().generation;
    client.forget_catalogue();
    client.learn(before, |known| known.collections = Some(Arc::default()));
    assert!(client.known().collections.is_none());
}

#[test]
fn the_next_pages_of_a_playlist_need_no_request() {
    let (client, asked) = server(|_| r#"{"Items":[{"Id":"a"},{"Id":"b"},{"Id":"c"}]}"#);
    let list = Item { id: "p".into(), kind: "Playlist".into(), ..Default::default() };
    let page = |start| {
        let r = client.library(&list, &LibraryQuery::default(), start, 1).unwrap();
        (r.items[0].id.clone(), r.total_record_count, asked.lock().unwrap().len())
    };
    assert_eq!(page(0), ("a".into(), 3, 1));
    assert_eq!(page(1), ("b".into(), 3, 1));
    assert_eq!(page(2), ("c".into(), 3, 1));
    assert_eq!(page(0), ("a".into(), 3, 2)); // opened again
    client.forget_playlist();
    assert_eq!(page(1), ("b".into(), 3, 3));
}

#[test]
fn work_shared_between_threads_keeps_its_order_and_stops() {
    let items: Vec<usize> = (0..50).collect();
    let (running, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let double = |i: &usize| {
        most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1));
        running.fetch_sub(1, Ordering::SeqCst);
        i * 2
    };
    let done: Vec<usize> = parallel(4, &items, &GO_ON, double).into_iter().flatten().collect();
    assert_eq!(done, items.iter().map(|i| i * 2).collect::<Vec<_>>());
    assert!(most.load(Ordering::SeqCst) <= 4);
    let stop = AtomicBool::new(false);
    let done = parallel(1, &items, &stop, |i| {
        if *i == 9 {
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert_eq!(done.iter().flatten().count(), 10);
    assert!(parallel(4, &[] as &[u8], &GO_ON, |_| ()).is_empty());
}

#[test]
fn a_file_is_warmed_up_by_a_few_megabytes() {
    const M: u64 = 1 << 20;
    let total = |zones: &[(u64, u64)]| zones.iter().map(|(a, b)| b - a + 1).sum::<u64>();
    // 50 GB, 2 h, resumed halfway
    let size = 50_000 * M;
    let zones = warm_zones(size, 7200., 3600.);
    assert_eq!(zones, [(0, M - 1), (size / 2 - 8 * M, size / 2 + 8 * M), (size - 4 * M, size - 1)]);
    assert!(total(&zones) < 22 * M);
    // 1 GB: from the start, no resume point; then resumed
    let size = 1000 * M;
    assert_eq!(warm_zones(size, 3600., 0.), [(0, M - 1), (size - 2 * M, size - 1)]);
    assert_eq!(warm_zones(size, 0., 100.).len(), 2); // duration not known
    assert_eq!(total(&warm_zones(size, 3600., 1800.)), 11 * M + 1);
    // close to an end: never read twice
    assert_eq!(warm_zones(size, 3600., 1.).len(), 2);
    assert_eq!(warm_zones(size, 3600., 9999.).len(), 2);
    // tiny, empty
    assert_eq!(warm_zones(1000, 60., 30.), [(0, 999)]);
    assert!(warm_zones(0, 60., 30.).is_empty());
}

#[test]
fn an_error_page_is_only_read_at_its_start() {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let mut stream = listener.accept().unwrap().0;
        BufReader::new(stream.try_clone().unwrap()).lines().find(|l| l.as_ref().is_ok_and(|l| l.is_empty()));
        // announced huge, and the rest never comes
        write!(stream, "HTTP/1.1 500 Oops\r\nContent-Length: 99999999\r\n\r\n{}", "é".repeat(4096)).unwrap();
        std::thread::sleep(Duration::from_secs(20));
    });
    let start = std::time::Instant::now();
    let e = Client::new(Session { server, ..Default::default() }).views().unwrap_err();
    assert!(e.contains("500") && e.ends_with(&"é".repeat(200)), "{e}");
    assert!(start.elapsed() < Duration::from_secs(10));
}

#[test]
fn transcode_body_names_the_burned_subtitle_only_when_there_is_one() {
    let q = QUALITIES[2];
    let body = transcode_body("user", "source", q, 1.5, Some(1), Some(4));
    assert_eq!(body["AudioStreamIndex"], 1);
    assert_eq!(body["SubtitleStreamIndex"], 4);
    assert_eq!(body["StartTimeTicks"], 15_000_000);
    assert_eq!(body["MaxStreamingBitrate"], q.bitrate);

    let body = transcode_body("user", "source", q, 0., None, None);
    assert!(body.get("AudioStreamIndex").is_none());
    assert!(body.get("SubtitleStreamIndex").is_none());
}

/// Runs `request` against a pretend server that gives `answer`: its result, and the
/// path and query (decoded) it asked for.
fn asked<R>(answer: &str, request: impl FnOnce(&Client) -> Result<R>) -> (R, String) {
    use std::io::{BufRead, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    let answer = answer.to_string();
    let thread = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
        let head: Vec<String> = lines.map(|l| l.unwrap()).take_while(|l| !l.is_empty()).collect();
        let size = answer.len();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{answer}").unwrap();
        head[0].split(' ').nth(1).unwrap().to_string()
    });
    let session = Session { server, user_id: "user1".into(), token: "secret".into(), ..Default::default() };
    let result = request(&Client::new(session)).unwrap();
    let target = thread.join().unwrap();
    (result, target.replace("%2C", ",").replace("%7C", "|").replace("%20", " ").replace('+', " "))
}

/// Parameters sent for `query` in a library of films or series (`collection`).
fn library_params(collection: &str, query: LibraryQuery) -> Vec<String> {
    let library = Item { id: "lib".into(), collection_type: Some(collection.into()), ..Default::default() };
    let (_, target) = asked(r#"{"Items":[]}"#, |c| c.library(&library, &query, 0, 120));
    target.strip_prefix("/Items?").unwrap().split('&').map(String::from).collect()
}

#[track_caller]
fn assert_has(params: &[String], wanted: &[&str]) {
    for w in wanted {
        assert!(params.iter().any(|p| p == w), "{w} not in {params:?}");
    }
}

#[test]
fn sorts_have_their_natural_direction() {
    for (sort, reversed, by, order) in [
        (Sort::Name, false, "sortBy=SortName", "sortOrder=Ascending"),
        (Sort::Rating, false, "sortBy=CommunityRating,SortName", "sortOrder=Descending"),
        (Sort::Rating, true, "sortBy=CommunityRating,SortName", "sortOrder=Ascending"),
        (Sort::Runtime, false, "sortBy=Runtime,SortName", "sortOrder=Descending"),
        (Sort::Random, false, "sortBy=Random", "sortOrder=Ascending"),
    ] {
        assert_has(&library_params("movies", LibraryQuery { sort, reversed, ..Default::default() }), &[by, order]);
    }
}

#[test]
fn filters_are_only_sent_when_chosen() {
    let params = library_params("movies", LibraryQuery::default());
    let filters = ["is4K", "genres", "tags", "isPlayed", "years", "minCommunityRating"];
    assert!(!params.iter().any(|p| filters.iter().any(|k| p.starts_with(k))));
    assert_has(&params, &["fields=PrimaryImageAspectRatio,ChildCount", "startIndex=0", "limit=120"]);
    let query = LibraryQuery {
        only_4k: true,
        genres: vec!["Drame".into(), "Romance".into()], // (not from tags for films)
        min_rating: Some(7),
        decade: Some(2020),
        ..Default::default()
    };
    let years = "years=2020,2021,2022,2023,2024,2025,2026,2027,2028,2029";
    let wanted = ["is4K=true", "genres=Drame|Romance", "minCommunityRating=7", years];
    assert_has(&library_params("movies", query), &wanted);
}

#[test]
fn hdr_titles_are_sorted_out_of_the_whole_library() {
    let (client, asked) = server(|target| {
        if target.contains("startIndex=0&") {
            r#"{"TotalRecordCount":4,"Items":[
                {"Id":"a","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"HDR10"}]}]},
                {"Id":"b","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"SDR"}]}]},
                {"Id":"c"}]}"#
        } else {
            r#"{"TotalRecordCount":4,"Items":[
                {"Id":"d","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"DOVI"}]}]}]}"#
        }
    });
    let library = Item { id: "lib".into(), collection_type: Some("movies".into()), ..Default::default() };
    let query = LibraryQuery { only_hdr: true, ..Default::default() };
    let page = client.library(&library, &query, 0, 120).unwrap();
    assert_eq!((ids(&page.items), page.total_record_count), (vec!["a", "d"], 2));
    assert!(page.items[0].media_sources.is_empty());
    {
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2);
        assert!(asked[0].contains("MediaSources") && asked[1].contains("startIndex=3"), "{asked:?}");
    }
    // random order: never shuffled by the server between two batches
    let query = LibraryQuery { sort: Sort::Random, ..query };
    let mut found = client.library(&library, &query, 0, 120).unwrap().items;
    found.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(ids(&found), ["a", "d"]);
    // the files were not asked for again, until the library changes
    let heavy = || asked.lock().unwrap().iter().filter(|t| t.contains("MediaSources")).count();
    assert_eq!(heavy(), 2);
    client.forget_catalogue();
    client.library(&library, &query, 0, 120).unwrap();
    assert_eq!(heavy(), 4);
    assert!(client.library_until(&library, &query, 0, 120, &AtomicBool::new(true)).is_err());
    assert!(!asked.lock().unwrap().iter().any(|t| t.contains("sortBy=Random")));
}

#[test]
fn a_title_never_seen_has_its_files_looked_at() {
    let (client, asked) = server(|_| {
        r#"{"TotalRecordCount":2,"Items":[{"Id":"old"},
            {"Id":"new","MediaSources":[{"MediaStreams":[{"Type":"Video","VideoRangeType":"HDR10"}]}]}]}"#
    });
    let library = Item { id: "lib".into(), collection_type: Some("movies".into()), ..Default::default() };
    let old = HashMap::from([("old".to_string(), false)]);
    client.known().hdr.insert("lib".into(), Arc::new(old));
    let query = LibraryQuery { only_hdr: true, ..Default::default() };
    let titles = || ids(&client.library(&library, &query, 0, 120).unwrap().items).join(",");
    assert_eq!((titles(), asked.lock().unwrap().len()), ("new".into(), 2));
    assert_eq!((titles(), asked.lock().unwrap().len()), ("new".into(), 3));
}

#[test]
fn genres_rebuilt_from_tags_are_sent_as_tags() {
    let genres = ["Drame", "Isekai", "Musique"].map(String::from).to_vec();
    let params = library_params("tvshows", LibraryQuery { genres, ..Default::default() });
    assert_has(&params, &["genres=Drame", "tags=isekai|parallel world|another world|reincarnation|music"]);
}

#[test]
fn resolution_filter_only_for_films() {
    let library = |kind: &str| Item { collection_type: Some(kind.into()), ..Default::default() };
    assert!(has_resolution_filter(&library("movies")));
    assert!(!has_resolution_filter(&library("tvshows")));
    assert!(!has_resolution_filter(&library("boxsets")));
}

#[test]
fn people_are_searched_by_name() {
    let answer = r#"{"Items":[{"Id":"p","Name":"Tom Hanks","Type":"Person","ImageTags":{"Primary":"t"}}]}"#;
    let (people, target) = asked(answer, |c| c.search_people("tom hanks", 20));
    assert_eq!(target, "/Persons?searchTerm=tom hanks&limit=20&userId=user1");
    assert_eq!((people[0].id.as_str(), people[0].name.as_str()), ("p", "Tom Hanks"));
    assert_eq!(people[0].primary_image_tag.as_deref(), Some("t"));
}
