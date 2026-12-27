//! Search for a line of dialogue ("Mémoire des répliques"): the `Lantern.Server` plugin of the
//! server indexes the subtitles of its titles. Without the plugin, nothing shows.

use std::collections::HashMap;

use serde::Deserialize;

use super::{Client, Item, Result, TICKS_PER_SEC};

/// Shortest text searched for among the lines, in characters.
const MIN_QUERY: usize = 2;
/// Playback starts this long before the line (2 s).
const LEAD_TICKS: i64 = 20_000_000;

/// What the plugin offers.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Capabilities {
    quotes: bool,
}

/// A line of dialogue, and the film or episode it is said in.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Quote {
    pub item_id: String,
    pub name: String,
    /// "Movie", "Episode"…
    #[serde(rename = "type")]
    pub kind: String,
    pub series_name: Option<String>,
    pub series_id: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub year: Option<i32>,
    pub start_ticks: i64,
    pub text: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Quotes {
    items: Vec<Quote>,
}

/// A quote with its title as the catalogue knows it (pictures, progress).
#[derive(Debug, Clone)]
pub struct FoundQuote {
    pub quote: Quote,
    pub item: Item,
}

/// Is `term` long enough to be searched for among the lines?
pub fn is_searchable(term: &str) -> bool {
    term.trim().chars().count() >= MIN_QUERY
}

/// Jellyfin's own writing of an id, whether or not it comes with dashes.
fn plain_id(id: &str) -> String {
    id.replace('-', "").to_ascii_lowercase()
}

/// "01:54:12"
fn timecode(ticks: i64) -> String {
    let s = ticks.max(0) / TICKS_PER_SEC as i64;
    format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

impl Quote {
    /// Where to start the playback, in seconds: a little before the line.
    pub fn start_secs(&self) -> f64 {
        self.start_ticks.saturating_sub(LEAD_TICKS).max(0) as f64 / TICKS_PER_SEC
    }

    /// When the line is said ("01:54:12").
    pub fn timecode(&self) -> String {
        timecode(self.start_ticks)
    }

    /// "Series — S01E04 · Name" for an episode, "Name (Year)" otherwise.
    pub fn title(&self) -> String {
        if let Some(series) = self.series_name.as_deref().filter(|s| !s.is_empty()) {
            let code = self.as_item().episode_code();
            let name = Some(self.name.clone()).filter(|n| !n.is_empty());
            let episode = [code, name].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            return if episode.is_empty() { series.into() } else { format!("{series} — {episode}") };
        }
        match self.year {
            Some(year) => format!("{} ({year})", self.name),
            None => self.name.clone(),
        }
    }

    /// The title as a catalogue item, from what the plugin says of it: enough to play it.
    fn as_item(&self) -> Item {
        Item {
            id: self.item_id.clone(),
            name: self.name.clone(),
            kind: self.kind.clone(),
            production_year: self.year,
            series_id: self.series_id.clone(),
            series_name: self.series_name.clone(),
            parent_index_number: self.season_number,
            index_number: self.episode_number,
            ..Default::default()
        }
    }
}

impl Client {
    /// Does the server search among the lines? `None` if it could not tell (unreachable, or
    /// starting up): worth asking again. Any other answer, a 404 first, is final.
    pub fn quotes_supported(&self) -> Option<bool> {
        let request = self.0.agent.get(self.url("/Lantern/Capabilities")).header("Authorization", self.auth_header());
        let mut answer = request.call().ok()?;
        match answer.status().as_u16() {
            200..=299 => Some(answer.body_mut().read_json::<Capabilities>().is_ok_and(|c| c.quotes)),
            500.. => None,
            _ => Some(false),
        }
    }

    /// The lines matching `term`.
    fn quotes(&self, term: &str, limit: u32) -> Result<Vec<Quote>> {
        let limit = limit.to_string();
        let mut quotes = self.get_json::<Quotes>("/Lantern/Quotes", &[("query", term), ("limit", &limit)])?.items;
        quotes.retain(|q| !q.item_id.is_empty() && !q.text.trim().is_empty());
        for q in &mut quotes {
            q.item_id = plain_id(&q.item_id);
            q.series_id = q.series_id.as_deref().map(plain_id);
            // (a line of dialogue may be cut over several lines of subtitles)
            q.text = q.text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
        Ok(quotes)
    }

    /// The lines matching `term`, with the titles they are said in. A second request gives the
    /// pictures of these; the lines do without them if it fails.
    pub fn search_quotes(&self, term: &str, limit: u32) -> Result<Vec<FoundQuote>> {
        let quotes = self.quotes(term, limit)?;
        let mut ids: Vec<String> = quotes.iter().map(|q| q.item_id.clone()).collect();
        ids.sort_unstable();
        ids.dedup();
        let items = if ids.is_empty() { Vec::new() } else { self.items(&ids).unwrap_or_default() };
        let items: HashMap<String, Item> = items.into_iter().map(|i| (plain_id(&i.id), i)).collect();
        let found = |quote: Quote| {
            let item = items.get(&quote.item_id).cloned().unwrap_or_else(|| quote.as_item());
            FoundQuote { quote, item }
        };
        Ok(quotes.into_iter().map(found).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::Session;
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::{Arc, Mutex};

    const FILM: &str = r#"{"items":[{"itemId":"ABC1-23","name":"The Empire Strikes Back","type":"Movie",
        "seriesName":null,"seriesId":null,"seasonNumber":null,"episodeNumber":null,"year":1980,
        "startTicks":68520000000,"endTicks":68550000000,"text":"Non.\nJe suis ton père.","language":"fre"}]}"#;

    /// Pretend server giving `answer(target)` (status, body); a client of it, the targets asked.
    fn server(answer: fn(&str) -> (u16, &'static str)) -> (Client, Arc<Mutex<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = BufReader::new(&stream).lines();
                let first = lines.next().unwrap().unwrap();
                while lines.next().is_some_and(|l| !l.unwrap().is_empty()) {}
                let target = first.split(' ').nth(1).unwrap().to_string();
                let (code, body) = answer(&target);
                log.lock().unwrap().push(target);
                let size = body.len();
                write!(stream, "HTTP/1.1 {code} X\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n{body}")
                    .unwrap();
            }
        });
        (Client::new(Session { server: address, user_id: "u".into(), ..Default::default() }), asked)
    }

    fn episode() -> Quote {
        Quote {
            name: "Cat's in the Bag".into(),
            kind: "Episode".into(),
            series_name: Some("Breaking Bad".into()),
            season_number: Some(1),
            episode_number: Some(4),
            year: Some(2008),
            ..Default::default()
        }
    }

    #[test]
    fn quotes_are_read_with_their_nulls_and_missing_fields() {
        let quotes = serde_json::from_str::<Quotes>(FILM).unwrap().items;
        assert_eq!(quotes.len(), 1);
        let q = &quotes[0];
        assert_eq!((q.item_id.as_str(), q.kind.as_str(), q.year), ("ABC1-23", "Movie", Some(1980)));
        assert_eq!((q.start_ticks, &q.series_name, q.episode_number), (68_520_000_000, &None, None));

        let q =
            serde_json::from_str::<Quotes>(r#"{"items":[{"itemId":"e","seriesId":"s","seasonNumber":2}]}"#).unwrap();
        assert_eq!((q.items[0].series_id.as_deref(), q.items[0].season_number), (Some("s"), Some(2)));
        assert!(serde_json::from_str::<Quotes>("{}").unwrap().items.is_empty());
    }

    #[test]
    fn support_is_told_by_the_plugin() {
        let supported = |answer| server(answer).0.quotes_supported();
        assert_eq!(
            supported(|_| (200, r#"{"version":"1.0.0","quotes":true,"syncPlay":true,"indexedItems":1248}"#)),
            Some(true)
        );
        assert_eq!(supported(|_| (200, r#"{"version":"1.0.0","quotes":false}"#)), Some(false));
        assert_eq!(supported(|_| (200, r#"{"version":"1.0.0"}"#)), Some(false));
        // no plugin, or a proxy answering with its own page
        assert_eq!(supported(|_| (404, "")), Some(false));
        assert_eq!(supported(|_| (401, "")), Some(false));
        assert_eq!(supported(|_| (200, "<html>")), Some(false));
        // the server is not up: it may be later
        assert_eq!(supported(|_| (503, "")), None);
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let away = Client::new(Session { server: format!("http://{closed}"), ..Default::default() });
        assert_eq!(away.quotes_supported(), None);
    }

    #[test]
    fn the_text_searched_for_is_encoded() {
        let (client, asked) = server(|_| (200, r#"{"items":[]}"#));
        assert!(client.search_quotes("père & fils=1#?+", 16).unwrap().is_empty());
        let asked = asked.lock().unwrap();
        // (nothing found: no title to ask for)
        assert_eq!(asked.len(), 1);
        let query = asked[0].strip_prefix("/Lantern/Quotes?query=").unwrap().replace("%20", "+");
        assert_eq!(query, "p%C3%A8re+%26+fils%3D1%23%3F%2B&limit=16");
    }

    #[test]
    fn quotes_come_with_the_pictures_of_their_title() {
        let (client, asked) = server(|target| {
            if target.starts_with("/Lantern/") {
                (200, FILM)
            } else {
                (200, r#"{"Items":[{"Id":"abc123","Name":"Empire","Type":"Movie","BackdropImageTags":["t"]}]}"#)
            }
        });
        let found = client.search_quotes("père", 16).unwrap();
        assert_eq!(found[0].item.backdrop_image_tags, ["t"]);
        assert_eq!(found[0].quote.text, "Non. Je suis ton père.");
        assert!(asked.lock().unwrap()[1].contains("ids=abc123"));
    }

    #[test]
    fn a_quote_can_be_played_without_the_record_of_its_title() {
        let (client, _) = server(|target| if target.starts_with("/Lantern/") { (200, FILM) } else { (500, "") });
        let found = client.search_quotes("père", 16).unwrap();
        assert_eq!((found[0].item.id.as_str(), found[0].item.kind.as_str()), ("abc123", "Movie"));
        // the search itself failing is an error, left for the interface to ignore
        assert!(server(|_| (404, "")).0.search_quotes("père", 16).is_err());
    }

    #[test]
    fn playback_starts_two_seconds_early_but_never_before_the_film() {
        let start = |start_ticks| Quote { start_ticks, ..Default::default() }.start_secs();
        assert_eq!(start(68_520_000_000), 6850.);
        assert_eq!(start(20_000_001), 1e-7);
        for early in [20_000_000, 10_000_000, 0, -5, i64::MIN] {
            assert_eq!(start(early), 0.);
        }
    }

    #[test]
    fn timecodes_always_have_their_hours() {
        assert_eq!(timecode(68_520_000_000), "01:54:12");
        assert_eq!(timecode(599_999_999), "00:00:59");
        assert_eq!(timecode(600_000_000), "00:01:00");
        assert_eq!(timecode(3_600_000_000_000), "100:00:00");
        assert_eq!(timecode(-1), "00:00:00");
    }

    #[test]
    fn titles_tell_the_episode_or_the_year() {
        let q = episode();
        assert_eq!(q.title(), "Breaking Bad — S01E04 · Cat's in the Bag");
        assert_eq!(Quote { season_number: None, ..q.clone() }.title(), "Breaking Bad — Cat's in the Bag");
        assert_eq!(Quote { season_number: None, name: String::new(), ..q }.title(), "Breaking Bad");
        let film = Quote { name: "Alien".into(), kind: "Movie".into(), year: Some(1979), ..Default::default() };
        assert_eq!(film.title(), "Alien (1979)");
        assert_eq!(Quote { year: None, ..film }.title(), "Alien");
    }

    #[test]
    fn a_single_letter_is_not_searched_for() {
        assert!(!is_searchable("") && !is_searchable(" é ") && is_searchable("là") && is_searchable("père"));
    }
}
