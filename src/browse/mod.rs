//! Jellyfin catalogue: login, home (Resume, Next Up, Recently Added),
//! libraries, series (seasons, episodes), detail pages, search.
//!
//! Standalone GPUI component, shown by the player when nothing is playing.
//! It plays nothing itself: it emits `BrowseEvent::Play`, handled by the player.

mod view;
mod workers;

use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use gpui::{App, AppContext, Context, Entity, EventEmitter, FocusHandle, KeyDownEvent, Subscription, Window};

use crate::i18n::tr;
use crate::jellyfin::quotes::{self, FoundQuote};
use crate::jellyfin::{
    Client, ImageCache, Item, LibraryQuery, Person, QueryFilters, Session, SyncPlayGroup, normalize_server, syncplay,
};
use crate::keys::{self, Capture, Shortcut};
use crate::offline::{Download, Key, Offline};
use crate::ui::text_field::{TextField, TextFieldEvent};

/// Size of a library page loaded in one go.
const PAGE: u32 = 120;

/// Puts the `fresh` titles in place of the block loaded from `start` on. `false`, and nothing
/// changed, if they are not the same titles in the same order.
fn replace_block(items: &mut [Item], start: usize, fresh: Vec<Item>) -> bool {
    let end = (start + PAGE as usize).min(items.len());
    let Some(old) = items.get_mut(start..end) else { return false };
    if fresh.len() < old.len() || old.iter().zip(&fresh).any(|(a, b)| a.id != b.id) {
        return false;
    }
    for (a, b) in old.iter_mut().zip(fresh) {
        *a = b;
    }
    true
}

/// Puts the `fresh` titles in place of the same ones in `items`, wherever they are.
fn replace_titles(items: &mut [Item], fresh: Vec<Item>) {
    let mut fresh: HashMap<String, Item> = fresh.into_iter().map(|i| (i.id.clone(), i)).collect();
    for old in items {
        if let Some(item) = fresh.remove(&old.id) {
            *old = item;
        }
    }
}

/// Color typed by hand: "#3FD0F2", with or without the "#".
fn parse_color(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    // (`from_str_radix` would take a sign too)
    let valid = digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then(|| u32::from_str_radix(digits, 16).ok()).flatten()
}

/// Adds a page of titles after those loaded, without those already there (the library may have
/// changed between two pages). `false` if that brought nothing: there is no use asking again.
fn append_titles(items: &mut Vec<Item>, more: Vec<Item>) -> bool {
    let before = items.len();
    let mut seen: HashSet<String> = items.iter().map(|i| i.id.clone()).collect();
    items.extend(more.into_iter().filter(|i| seen.insert(i.id.clone())));
    items.len() > before
}

/// Season to select once the seasons of a series were loaded again, and whether the episodes
/// that came with them are its own. `active`: the one selected now, `asked`: the one whose
/// episodes were asked for, `next`: the one of the next episode, if the page follows it.
fn season_after_reload(
    seasons: &[Item],
    active: Option<&str>,
    asked: Option<&str>,
    next: Option<&str>,
) -> (usize, bool) {
    let position = |id: Option<&str>| id.and_then(|id| seasons.iter().position(|s| s.id == id));
    // another one was picked meanwhile: it stays, its own episodes are on their way
    if active != asked {
        return (position(active).unwrap_or(0), false);
    }
    if let Some(moved) = position(next.filter(|n| Some(*n) != asked)) {
        return (moved, false);
    }
    // (a new one may have been added before it)
    position(active).map_or((0, false), |i| (i, true))
}

/// After a change made here, the server's news about it are ignored for this long: what they
/// tell is already known.
const ECHO: Duration = Duration::from_secs(3);
/// The catalogue catches up at most this often: a burst of news gives one or two refreshes.
const REFRESH_EVERY: Duration = Duration::from_secs(5);

/// The server's news, until the catalogue has caught up with them.
#[derive(Default)]
struct News {
    /// Titles added, removed or modified.
    library: bool,
    /// Watched marks, resume points, favorites.
    user_data: bool,
    /// News of the user's data are those of a change made here, until then.
    echo_until: Option<Instant>,
    /// A playback has ended since the last whole refresh.
    played: bool,
}

impl News {
    /// Something was changed from here.
    fn changed_here(&mut self, now: Instant) {
        self.echo_until = Some(now + ECHO);
        self.user_data = false;
    }

    fn echoing(&self, now: Instant) -> bool {
        self.echo_until.is_some_and(|until| now < until)
    }

    fn add(&mut self, library: bool, user_data: bool, now: Instant) {
        self.library |= library;
        self.user_data |= user_data && !self.echoing(now);
    }
}

/// A file already read ahead of time on the server is not read again for this long.
const WARM_FOR: Duration = Duration::from_secs(5 * 60);

/// What was "warmed up" on the server: a version (or an item, for its first one), around a
/// position.
#[derive(Clone, PartialEq, Eq, Hash)]
struct WarmKey {
    id: String,
    minute: u64,
}

impl WarmKey {
    fn new(id: &str, at: f64) -> Self {
        Self { id: id.into(), minute: (at.max(0.) / 60.) as u64 }
    }
}

/// Was it warmed up recently?
fn is_warm(warmed: &HashMap<WarmKey, Instant>, key: &WarmKey, now: Instant) -> bool {
    warmed.get(key).is_some_and(|at| now.saturating_duration_since(*at) < WARM_FOR)
}

pub enum BrowseEvent {
    /// Play `item` starting at `start` seconds. `source`: id of the version to play (its
    /// first one when `None`).
    Play { item: Box<Item>, source: Option<String>, start: f64 },
    /// Command of another Jellyfin client (remote control).
    Remote(crate::jellyfin::live::RemoteCommand),
    /// Leaves the SyncPlay group.
    LeaveGroup,
    /// Play a local file or a URL ("Local files" page).
    PlayLocal(String),
    /// Preferences: default quality (`None`: original).
    SetQuality(Option<crate::jellyfin::Quality>),
    /// Preferences: shader chain of a kind of video.
    SetShaders(crate::shaders::Category, Vec<String>),
}

/// Sidebar navigation entry.
#[derive(Clone, PartialEq, Debug)]
pub enum Nav {
    Home,
    Search,
    /// Library (its id).
    Library(String),
    Downloads,
    SyncPlay,
    Local,
    Prefs,
}

/// Where the search for a newer release stands.
#[derive(Default)]
enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Done(crate::update::Check),
}

#[derive(Clone, PartialEq)]
enum LoginStep {
    /// Entering the server.
    Server,
    /// Quick Connect: code displayed, waiting for approval.
    QuickConnect { code: String },
    /// User name and password.
    Password,
}

struct Login {
    server: Entity<TextField>,
    user: Entity<TextField>,
    password: Entity<TextField>,
    step: LoginStep,
    busy: bool,
    error: Option<String>,
    /// Attempt number: an abandoned Quick Connect wait stops by itself.
    attempt: u64,
    /// Search for servers on the local network.
    scan: Scan,
}

/// Search for Jellyfin servers on the local network (login screen).
#[derive(Default)]
struct Scan {
    running: bool,
    /// At least one search has finished (so we can say "no server found").
    done: bool,
    found: Vec<crate::jellyfin::discovery::Found>,
    error: Option<String>,
}

#[derive(Default)]
struct Home {
    views: Vec<Item>,
    resume: Vec<Item>,
    next_up: Vec<Item>,
    favorites: Vec<Item>,
    /// Recently added, per library.
    latest: Vec<(Item, Vec<Item>)>,
    /// Number of titles per library (sidebar navigation).
    counts: HashMap<String, u32>,
    loaded: bool,
    error: Option<String>,
}

/// Does the server search among the lines of dialogue (`Lantern.Server` plugin)?
#[derive(Clone, Copy, Default, PartialEq)]
enum QuoteSearch {
    /// Not asked yet, or it could not tell.
    #[default]
    Unknown,
    Asking,
    Known(bool),
}

/// Lines of dialogue asked for at once.
const QUOTES: u32 = 16;

/// What the search found: films, series and episodes, then people and lines of dialogue.
#[derive(Default)]
struct SearchPage {
    results: Vec<Item>,
    loading: bool,
    people: Vec<Person>,
    loading_people: bool,
    quotes: Vec<FoundQuote>,
    loading_quotes: bool,
}

/// SyncPlay page.
#[derive(Default)]
struct GroupsPage {
    /// The group joined (told by the player, which follows it).
    joined: Option<SyncPlayGroup>,
    /// Groups open on the server; `None` until the first answer.
    open: Option<Vec<SyncPlayGroup>>,
    /// A group is being joined or created, since.
    joining: Option<Instant>,
    error: Option<String>,
    asked_at: Option<Instant>,
    /// The list is on its way.
    loading: bool,
}

#[allow(clippy::large_enum_variant)] // a few pages in the navigation stack
enum Page {
    Library {
        lib: Item,
        items: Vec<Item>,
        total: u32,
        loading: bool,
        /// Why the last page could not be loaded: not asked for again before "Retry".
        load_error: Option<String>,
        /// The last page brought nothing, whatever `total` says: there is no more to ask for.
        exhausted: bool,
        query: LibraryQuery,
        /// What the library can be filtered on.
        filters: QueryFilters,
        /// That is on its way.
        filters_loading: bool,
        /// The filters panel is open.
        filters_open: bool,
        /// Blocks of `PAGE` titles loaded before the last change of the catalogue: each is
        /// loaded again once it is on screen (see `refresh_shown`).
        stale: std::collections::BTreeSet<usize>,
    },
    Series {
        series: Item,
        seasons: Vec<Item>,
        season: usize,
        episodes: Vec<Item>,
        next_up: Option<Item>,
        similar: Vec<Item>,
        /// The seasons, or the episodes of the one picked, are on their way.
        loading: bool,
        /// Background (see `view::tint_of`).
        tint: gpui::Background,
    },
    Detail {
        item: Item,
        /// Version picked by hand (id of its `MediaSource`); `None`: the first one.
        version: Option<String>,
        similar: Vec<Item>,
        /// Collections (sagas) holding the film.
        collections: Vec<Item>,
        /// Background (see `view::tint_of`).
        tint: gpui::Background,
    },
    /// An actor or a director; `items`: `None` while loading.
    Person {
        person: Item,
        items: Option<Vec<Item>>,
    },
    Search(SearchPage),
    Downloads,
    SyncPlay,
    Local,
    Prefs,
}

pub struct Browser {
    session: Session,
    client: Option<Client>,
    /// Accounts signed in on this computer, the one in use among them.
    accounts: Vec<Session>,
    /// The login page is shown to add an account, the current one staying signed in.
    adding: bool,
    login: Login,
    home: Home,
    /// Navigation stack (the displayed page is the last one). Empty = home.
    stack: Vec<Page>,
    /// Incremented on every navigation: responses for a page that was left are ignored.
    nav_gen: u64,
    /// Raised when the page is left: its requests stop, or do not even start.
    page_stop: Arc<AtomicBool>,
    /// Threads of the requests.
    workers: workers::Workers,
    search: Entity<TextField>,
    images: ImageCache,
    /// Items (or picked versions) whose file has already been "warmed up" on the server (`warm`).
    warmed: HashMap<WarmKey, Instant>,
    /// Items whose favorite mark is on its way to the server (`set_favorite`).
    favoriting: HashSet<String>,
    /// Items and seasons whose watched mark is on its way to the server.
    marking: HashSet<String>,
    /// Why the last watched mark could not be changed (shown on the page of the title).
    action_error: Option<String>,
    /// The warm-up under way and what stops it.
    warming: Option<(WarmKey, Arc<AtomicBool>)>,
    /// Hovered card (warm-up after a short delay).
    hovered: Option<String>,
    /// Preferences: accent color field, default quality and shaders.
    accent_field: Entity<TextField>,
    pref_quality: Option<crate::jellyfin::Quality>,
    /// Shader chains: anime, then live-action films and series.
    pref_shaders: [Vec<String>; 2],
    /// Newer release on GitHub ("À propos" card of the preferences).
    update: UpdateStatus,
    /// Shortcut whose new key is awaited (preferences), and the focus to give back after.
    capturing: Option<(Shortcut, Option<FocusHandle>)>,
    capture_focus: FocusHandle,
    /// Remark on the last key chosen, under its shortcut.
    shortcut_note: Option<(Shortcut, String)>,
    /// The start page (preference) has been applied.
    started: bool,
    /// So has the one of `PLAYER_START_PAGE`.
    start_page_handled: bool,
    /// No server: local files only (chosen from the login screen).
    local_only: bool,
    /// Films and episodes kept on this computer.
    offline: Offline,
    /// The page follows the downloads under way (`watch_downloads`).
    watching_downloads: bool,
    /// Why the last deletion of a download failed.
    offline_error: Option<String>,
    /// Recent local files (reloaded when the page opens).
    recents: Vec<crate::recent::Recent>,
    /// Number of the last keystroke in the search (search started after a pause).
    search_seq: u64,
    /// Asked once per account in use, by its first search.
    quote_search: QuoteSearch,
    /// Server unreachable: next automatic retry.
    retry_at: Option<Instant>,
    /// Last silent refresh of the displayed page (see `refresh`), of the user's data alone
    /// (`refresh_user_data`).
    refreshed_at: Instant,
    progress_at: Instant,
    /// Without news from the server, what the client keeps of the catalogue ages: since when.
    unfollowed_since: Instant,
    /// The server's news (see `follow_server`), while logged in.
    live: Option<crate::jellyfin::live::Live>,
    groups: GroupsPage,
    /// News the catalogue has not caught up with yet (after the playback, if there is one).
    news: News,
    /// Nothing was playing at the last `follow_server`.
    was_idle: bool,
    /// A file is being dragged over the "Local files" page.
    pub(crate) drag_over: bool,
    /// Actual width of the page area (measured during the previous render).
    pub(crate) main_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// Window scale (read on every render): size of the requested images.
    pub(crate) scale: std::cell::Cell<f32>,
    /// Scroll of a library's grid (scrollbar on the right).
    pub(crate) grid_scroll: gpui::UniformListScrollHandle,
    /// Scrollbar drag in progress: offset between the mouse and the top of the thumb.
    pub(crate) scroll_drag: Option<(gpui::ScrollHandle, gpui::Pixels)>,
    /// Scrollbar drawn by the last render, with the height of the scrolled area and
    /// the maximum scroll it was drawn from.
    pub(crate) scrollbar_shown: std::cell::RefCell<Option<(gpui::ScrollHandle, (f32, f32))>>,
    /// Scroll position of the pages and of the home rows.
    row_scroll: std::cell::RefCell<HashMap<String, gpui::ScrollHandle>>,
    _subs: Vec<Subscription>,
    _tasks: Vec<gpui::Task<()>>,
}

impl EventEmitter<BrowseEvent> for Browser {}

impl Browser {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = Session::load();
        let client = session.logged_in().then(|| Client::new(session.clone()));

        // posters ready → redraw (batched)
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        let images = ImageCache::new(move || {
            let _ = tx.unbounded_send(());
        });
        images.set_client(client.clone());
        let image_task = cx.spawn_in(window, async move |this, cx| {
            use futures::StreamExt;
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                let ok = this.update_in(cx, |this, window, cx| {
                    for old in this.images.take_evicted() {
                        cx.drop_image(old, Some(window));
                    }
                    cx.notify();
                });
                if ok.is_err() {
                    break;
                }
            }
        });

        let default_server = if session.server.is_empty() { "" } else { &session.server };
        let server = cx.new(|cx| {
            TextField::new(
                || tr("Adresse du serveur (ex. jellyfin.local:8096)", "Server address (e.g. jellyfin.local:8096)"),
                default_server,
                cx,
            )
        });
        let user = cx.new(|cx| TextField::new(|| tr("Nom d'utilisateur", "Username"), &session.user_name, cx));
        let password = cx.new(|cx| TextField::new(|| tr("Mot de passe", "Password"), "", cx).secret());
        let search = cx.new(|cx| {
            TextField::new(
                || tr("Rechercher un film, une série, un épisode…", "Search for a movie, a series, an episode…"),
                "",
                cx,
            )
            .bare()
        });

        let accent_field =
            cx.new(|cx| TextField::new(|| "#3FD0F2", &format!("#{:06X}", crate::prefs::get().accent), cx));
        let capture_focus = cx.focus_handle();
        let subs = vec![
            // click elsewhere, page left: no key is awaited any more
            cx.on_blur(&capture_focus, window, |this, window, cx| this.stop_capture(window, cx)),
            // typed color: applied as soon as it is valid
            cx.subscribe(&accent_field, |this, f, _: &TextFieldEvent, cx| {
                let color = parse_color(&f.read(cx).text);
                f.update(cx, |f, cx| f.set_invalid(color.is_none(), cx));
                if let Some(hex) = color.filter(|hex| *hex != crate::prefs::get().accent) {
                    crate::prefs::update(|p| p.accent = hex);
                    this.prefs_changed(cx);
                }
            }),
            cx.subscribe(&server, |this, _, e: &TextFieldEvent, cx| {
                if matches!(e, TextFieldEvent::Submit) {
                    this.start_quick_connect(cx);
                }
            }),
            cx.subscribe_in(&password, window, |this, _, e: &TextFieldEvent, _, cx| {
                if matches!(e, TextFieldEvent::Submit) {
                    this.login_password(cx);
                }
            }),
            // search as you type, after a short pause
            cx.subscribe(&search, |this, _, e: &TextFieldEvent, cx| match e {
                TextFieldEvent::Submit => this.run_search(cx),
                TextFieldEvent::Changed => this.search_soon(cx),
            }),
        ];

        let mut this = Self {
            accounts: crate::jellyfin::accounts::load(&session),
            adding: false,
            session,
            client,
            login: Login {
                server,
                user,
                password,
                step: LoginStep::Server,
                busy: false,
                error: None,
                attempt: 0,
                scan: Scan::default(),
            },
            home: Home::default(),
            stack: Vec::new(),
            nav_gen: 0,
            page_stop: Default::default(),
            workers: Default::default(),
            search,
            images,
            row_scroll: Default::default(),
            grid_scroll: gpui::UniformListScrollHandle::new(),
            scroll_drag: None,
            scrollbar_shown: Default::default(),
            main_width: Default::default(),
            scale: std::cell::Cell::new(1.),
            local_only: false,
            started: false,
            start_page_handled: false,
            accent_field,
            pref_quality: None,
            pref_shaders: Default::default(),
            update: UpdateStatus::Idle,
            capturing: None,
            capture_focus,
            shortcut_note: None,
            offline: Offline::open_default(),
            watching_downloads: false,
            offline_error: None,
            recents: Vec::new(),
            search_seq: 0,
            quote_search: QuoteSearch::default(),
            retry_at: None,
            refreshed_at: Instant::now(),
            progress_at: Instant::now(),
            unfollowed_since: Instant::now(),
            live: None,
            news: News::default(),
            was_idle: true,
            groups: GroupsPage::default(),
            drag_over: false,
            warmed: Default::default(),
            favoriting: Default::default(),
            marking: Default::default(),
            action_error: None,
            warming: None,
            hovered: None,
            _subs: subs,
            _tasks: vec![image_task],
        };
        this.live = this.client.as_ref().map(crate::jellyfin::live::Live::with_client);
        this.load_home(cx);
        this.check_update(false, cx);
        // not logged in yet: the cursor is in the server field
        if this.client.is_none() {
            this.login.server.read(cx).focus(window);
            this.scan_network(cx);
        }
        this
    }

    /// New grid: back to the top.
    fn reset_grid_scroll(&self) {
        self.grid_scroll.0.borrow().base_handle.set_offset(gpui::Point::default());
    }

    /// New page: back to the top (the handle may have served a page left earlier).
    fn reset_page_scroll(&self) {
        let key = format!("page-{}", self.stack.len());
        if let Some(handle) = self.row_scroll.borrow().get(&key) {
            handle.set_offset(gpui::Point::default());
        }
    }

    /// Asks GitHub for a newer release, in the background. `asked`: the user pressed the
    /// button and gets an answer; otherwise (startup) only a newer release is reported.
    fn check_update(&mut self, asked: bool, cx: &mut Context<Self>) {
        if matches!(self.update, UpdateStatus::Checking) {
            return;
        }
        if asked {
            self.update = UpdateStatus::Checking;
            cx.notify();
        }
        let check = self.workers.run(crate::update::check);
        cx.spawn(async move |this, cx| {
            let result = check.await.unwrap_or(crate::update::Check::Failed);
            let _ = this.update(cx, |this, cx| {
                // (startup: never replaces what the button asked for)
                let wanted = asked
                    || matches!((&this.update, &result), (UpdateStatus::Idle, crate::update::Check::Available { .. }));
                if wanted {
                    this.update = UpdateStatus::Done(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn client(&self) -> Option<Client> {
        self.client.clone()
    }

    /// Runs `job` in the background with the client, then `done` on the UI. If `page_bound`,
    /// the response is ignored when the user has changed page in the meantime.
    fn fetch<R: Send + 'static>(
        &mut self,
        page_bound: bool,
        cx: &mut Context<Self>,
        job: impl FnOnce(Client) -> crate::jellyfin::Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, crate::jellyfin::Result<R>, &mut Context<Self>) + 'static,
    ) {
        self.fetch_long(page_bound, cx, move |c, _| job(c), done);
    }

    /// `fetch` for a `job` made of many requests: it is given a flag, raised once its page is
    /// left (if `page_bound`).
    fn fetch_long<R: Send + 'static>(
        &mut self,
        page_bound: bool,
        cx: &mut Context<Self>,
        job: impl FnOnce(Client, &AtomicBool) -> crate::jellyfin::Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, crate::jellyfin::Result<R>, &mut Context<Self>) + 'static,
    ) {
        let Some(client) = self.client() else { return };
        let generation = self.nav_gen;
        let asked = client.clone();
        let stop = if page_bound { self.page_stop.clone() } else { Arc::default() };
        // (page left before a thread was free: the request is not even sent)
        let answer = self.workers.run(move || (!stop.load(Ordering::Relaxed)).then(|| job(client, &stop)));
        cx.spawn(async move |this, cx| {
            let r = match answer.await {
                Ok(Some(r)) => r,
                Ok(None) => return,
                Err(_) => Err(tr("requête interrompue", "request interrupted").to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                // the account was changed meanwhile: not its catalogue
                if !this.client.as_ref().is_some_and(|c| c.is(&asked)) {
                    return;
                }
                // token revoked or expired: back to the login screen
                if let Err(e) = &r
                    && crate::jellyfin::is_unauthorized(e)
                {
                    this.session_expired(cx);
                    return;
                }
                if !page_bound || this.nav_gen == generation {
                    done(this, r, cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The page displayed is no longer the same: its requests are given up.
    fn leave_page(&mut self) {
        self.nav_gen += 1;
        std::mem::take(&mut self.page_stop).store(true, Ordering::Relaxed);
        self.images.cancel_pending();
        self.action_error = None;
    }

    // ------------------------------------------------------------ login

    /// Unauthenticated client for the typed address.
    fn anonymous_client(&self, cx: &App) -> Client {
        let server = normalize_server(&self.login.server.read(cx).text);
        if self.adding {
            return Client::new(Session::for_new_account(server));
        }
        let mut s = self.session.clone();
        s.server = server;
        s.token.clear();
        Client::new(s)
    }

    /// Looks for Jellyfin servers on the local network (waits 2 s for replies).
    fn scan_network(&mut self, cx: &mut Context<Self>) {
        if self.login.scan.running {
            return;
        }
        self.login.scan.running = true;
        self.login.scan.error = None;
        cx.notify();
        let search = self.workers.run(|| crate::jellyfin::discovery::discover(Duration::from_secs(2)));
        cx.spawn(async move |this, cx| {
            let result = search.await.unwrap_or(Ok(Vec::new()));
            let _ = this.update(cx, |this, cx| {
                let scan = &mut this.login.scan;
                scan.running = false;
                scan.done = true;
                match result {
                    Ok(found) => scan.found = found,
                    Err(e) => scan.error = Some(e),
                }
                // a single server and nothing typed: offer it directly
                if let [only] = scan.found.as_slice()
                    && this.login.server.read(cx).text.trim().is_empty()
                {
                    let address = only.address.clone();
                    this.login.server.update(cx, |f, cx| f.set_text(&address, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Picking a found server: its address goes into the field.
    fn pick_server(&mut self, address: &str, cx: &mut Context<Self>) {
        self.login.server.update(cx, |f, cx| f.set_text(address, cx));
        self.login.error = None;
        cx.notify();
    }

    fn start_quick_connect(&mut self, cx: &mut Context<Self>) {
        // (Enter, held or pressed again: one attempt at a time)
        if self.login.busy {
            return;
        }
        let client = self.anonymous_client(cx);
        self.login.busy = true;
        self.login.error = None;
        self.login.attempt += 1;
        let attempt = self.login.attempt;
        cx.notify();
        let workers = self.workers.clone();
        cx.spawn(async move |this, cx| {
            let interrupted = || tr("requête interrompue", "request interrupted").to_string();
            let c = client.clone();
            let start = workers
                .run(move || {
                    let info = c.public_info()?;
                    if !c.quick_connect_enabled() {
                        return Err(tr(
                            "Quick Connect est désactivé sur ce serveur : utilise le mot de passe.",
                            "Quick Connect is disabled on this server: use your password.",
                        )
                        .into());
                    }
                    Ok((info, c.quick_connect_start()?))
                })
                .await
                .unwrap_or_else(|_| Err(interrupted()));
            let (info, qc) = match start {
                Ok(x) => x,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| this.login_failed(e, attempt, cx));
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.login.step = LoginStep::QuickConnect { code: qc.code.clone() };
                cx.notify();
            });
            // wait for approval (10 min at most)
            for _ in 0..300 {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let still_waiting = this.update(cx, |this, _| this.login.attempt == attempt).unwrap_or(false);
                if !still_waiting {
                    return;
                }
                let (c, secret) = (client.clone(), qc.secret.clone());
                let r = workers
                    .run(move || {
                        if c.quick_connect_check(&secret)? {
                            c.quick_connect_finish(&secret).map(Some)
                        } else {
                            Ok(None)
                        }
                    })
                    .await
                    .unwrap_or_else(|_| Err(interrupted()));
                match r {
                    Ok(Some(auth)) => {
                        let c = client.with_auth(&auth, &info.server_name);
                        let _ = this.update(cx, |this, cx| this.logged(c, cx));
                        return;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let _ = this.update(cx, |this, cx| this.login_failed(e, attempt, cx));
                        return;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.login_failed(
                    tr("Code expiré, recommence.", "The code has expired, try again.").into(),
                    attempt,
                    cx,
                )
            });
        })
        .detach();
    }

    fn login_password(&mut self, cx: &mut Context<Self>) {
        if self.login.busy {
            return;
        }
        let client = self.anonymous_client(cx);
        let user = self.login.user.read(cx).text.clone();
        let password = self.login.password.read(cx).text.clone();
        self.login.busy = true;
        self.login.error = None;
        self.login.attempt += 1;
        let attempt = self.login.attempt;
        cx.notify();
        let signed_in = self.workers.run(move || {
            let info = client.public_info()?;
            let auth = client.login_password(&user, &password)?;
            Ok::<_, String>(client.with_auth(&auth, &info.server_name))
        });
        cx.spawn(async move |this, cx| {
            let r =
                signed_in.await.unwrap_or_else(|_| Err(tr("requête interrompue", "request interrupted").to_string()));
            let _ = this.update(cx, |this, cx| match r {
                Ok(c) => this.logged(c, cx),
                Err(e) => this.login_failed(e, attempt, cx),
            });
        })
        .detach();
        // the password does not stay in memory in the field
        self.login.password.update(cx, |f, cx| f.set_text("", cx));
    }

    fn login_failed(&mut self, error: String, attempt: u64, cx: &mut Context<Self>) {
        if self.login.attempt == attempt {
            self.login.busy = false;
            self.login.error = Some(error);
            if matches!(self.login.step, LoginStep::QuickConnect { .. }) {
                self.login.step = LoginStep::Server;
            }
            cx.notify();
        }
    }

    /// Nothing of the account in use stays on screen, nor in memory.
    fn reset_account_state(&mut self) {
        self.live = None;
        self.leave_page();
        self.stop_warming();
        self.warmed.clear();
        self.hovered = None;
        self.home = Home::default();
        self.stack.clear();
        self.row_scroll.borrow_mut().clear();
        self.retry_at = None;
        self.news = News::default();
        self.groups = GroupsPage::default();
        self.quote_search = QuoteSearch::default();
        self.favoriting.clear();
        self.marking.clear();
        self.offline_error = None;
        self.images.clear_memory();
    }

    fn logged(&mut self, client: Client, cx: &mut Context<Self>) {
        client.session().save();
        self.session = client.session().clone();
        crate::jellyfin::accounts::add(&mut self.accounts, &self.session);
        crate::jellyfin::accounts::save(&self.accounts);
        self.adding = false;
        self.local_only = false;
        self.login.step = LoginStep::Server;
        self.login.error = None;
        self.login.attempt += 1; // (a Quick Connect code still waiting is given up)
        self.reset_account_state();
        self.images.set_client(Some(client.clone()));
        self.live = Some(crate::jellyfin::live::Live::with_client(&client));
        self.client = Some(client);
        self.login.busy = false;
        self.load_home(cx);
        cx.notify();
    }

    /// Goes on with another account signed in on this computer.
    fn switch_account(&mut self, session: Session, cx: &mut Context<Self>) {
        self.logged(Client::new(session), cx);
    }

    /// Another account than the one in use leaves this computer, signed out of its server.
    fn forget_account(&mut self, account: &Session, cx: &mut Context<Self>) {
        self.offline.cancel_account(account);
        let client = Client::new(account.clone());
        drop(self.workers.run(move || client.logout()));
        crate::jellyfin::accounts::remove(&mut self.accounts, account);
        crate::jellyfin::accounts::save(&self.accounts);
        cx.notify();
    }

    /// Login page to sign one more account in; the current one stays signed in.
    fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = true;
        self.login.step = LoginStep::Server;
        self.login.error = None;
        self.login.busy = false;
        self.login.user.update(cx, |f, cx| f.set_text("", cx));
        self.login.server.read(cx).focus(window);
        self.scan_network(cx);
        cx.notify();
    }

    fn cancel_adding(&mut self, cx: &mut Context<Self>) {
        self.adding = false;
        self.login.attempt += 1;
        self.login.busy = false;
        cx.notify();
    }

    /// The session in use is over: it leaves the accounts.
    fn forget_session(&mut self) {
        crate::jellyfin::accounts::remove(&mut self.accounts, &self.session);
        crate::jellyfin::accounts::save(&self.accounts);
        self.session.token.clear();
        self.session.save();
    }

    /// The session is no longer accepted by the server: log in again.
    fn session_expired(&mut self, cx: &mut Context<Self>) {
        self.client = None;
        self.reset_account_state();
        self.forget_session();
        self.images.set_client(None);
        self.images.clear_disk();
        self.login.step = LoginStep::Server;
        self.login.busy = false;
        self.login.error = Some(tr("Session expirée : reconnecte-toi.", "Session expired: sign in again.").into());
        cx.notify();
    }

    pub fn logout(&mut self, cx: &mut Context<Self>) {
        self.offline.cancel_account(&self.session);
        if let Some(c) = self.client.take() {
            drop(self.workers.run(move || c.logout()));
        }
        self.reset_account_state();
        self.forget_session();
        self.images.set_client(None);
        self.images.clear_disk();
        cx.notify();
    }

    // ------------------------------------------------------------ loading

    /// (Re)loads the home: libraries, resume, next up, recently added.
    pub fn load_home(&mut self, cx: &mut Context<Self>) {
        self.load_home_with(false, cx);
    }

    /// The avatar may have been changed, added or removed since the sign-in.
    fn refresh_avatar(&mut self, cx: &mut Context<Self>) {
        self.fetch(
            false,
            cx,
            |c| c.current_user(),
            |this, r, _| {
                let Ok(user) = r else { return };
                if this.session.primary_image_tag != user.primary_image_tag {
                    this.session.primary_image_tag = user.primary_image_tag;
                    this.session.save();
                    crate::jellyfin::accounts::add(&mut this.accounts, &this.session);
                    crate::jellyfin::accounts::save(&this.accounts);
                }
            },
        );
    }

    /// `quiet`: a failure keeps the home already shown (background refresh) rather
    /// than showing the "server unreachable" page.
    fn load_home_with(&mut self, quiet: bool, cx: &mut Context<Self>) {
        self.refresh_avatar(cx);
        let offline = self.offline.clone();
        self.fetch(
            false,
            cx,
            move |c| {
                // playback interrupted last time (app killed): finish it first
                crate::jellyfin::pending::flush_at_startup();
                // watched without the server: it has to know before it says what to resume
                let unsent = offline.has_unsent(c.session());
                if unsent {
                    let _ = offline.sync(&c);
                }
                // everything asked at once: one after the other, the requests take three times longer
                std::thread::scope(|s| {
                    if !unsent {
                        s.spawn(|| offline.sync(&c)); // (what was watched elsewhere)
                    }
                    let resume = s.spawn(|| c.resume(20));
                    let next_up = s.spawn(|| c.next_up(20));
                    let favorites = s.spawn(|| c.favorites(20));
                    let views = c.views()?;
                    let (latest, counts) = std::thread::scope(|s| {
                        let c = &c;
                        let latest: Vec<_> = views
                            .iter()
                            .filter(|v| matches!(v.collection_type.as_deref(), Some("movies" | "tvshows") | None))
                            .map(|v| s.spawn(move || Some((v.clone(), c.latest(&v.id, 20).ok()?))))
                            .collect();
                        let counts: Vec<_> = views
                            .iter()
                            .map(|v| s.spawn(move || Some((v.id.clone(), c.library_count(v).ok()?))))
                            .collect();
                        (
                            latest.into_iter().filter_map(|t| t.join().ok().flatten()).collect(),
                            counts.into_iter().filter_map(|t| t.join().ok().flatten()).collect(),
                        )
                    });
                    let resume = resume.join().map_err(|_| tr("requête interrompue", "request interrupted"))??;
                    let next_up = next_up.join().ok().and_then(|r| r.ok()).unwrap_or_default();
                    let favorites = favorites.join().ok().and_then(|r| r.ok()).unwrap_or_default();
                    Ok(Home { views, resume, next_up, favorites, latest, counts, loaded: true, error: None })
                })
            },
            move |this, r, cx| match r {
                Ok(h) => {
                    this.home = h;
                    this.retry_at = None;
                    this.open_start_page(cx);
                }
                Err(_) if quiet && this.home.loaded => {}
                Err(e) => {
                    this.home.error = Some(e);
                    this.schedule_retry(cx);
                }
            },
        );
    }

    /// Follows the server's news: the catalogue catches up as soon as something changes
    /// there (once no video plays: `idle`). Returns `true` when the news do not arrive
    /// (not connected): the catalogue is then polled every minute.
    /// The commands of other clients, received the same way, are passed on to the player.
    pub fn follow_server(&mut self, idle: bool, cx: &mut Context<Self>) -> bool {
        // what the client keeps of the catalogue, when no news tell that it changed
        const UNFOLLOWED: Duration = Duration::from_secs(5 * 60);
        let now = Instant::now();
        if idle && !self.was_idle {
            // a playback has just ended: the player asks for a refresh once the server knows
            self.news.changed_here(now);
            self.news.played = true;
        }
        self.was_idle = idle;
        let Some(live) = &self.live else { return true };
        let polled = !live.connected();
        let library = live.take_library_changed();
        self.news.add(library, live.take_user_data_changed(), now);
        for command in live.take_commands() {
            cx.emit(BrowseEvent::Remote(command));
        }
        if !polled {
            self.unfollowed_since = now;
        }
        if library || now.duration_since(self.unfollowed_since) >= UNFOLLOWED {
            self.unfollowed_since = now;
            if let Some(client) = &self.client {
                client.forget_catalogue();
            }
        }
        self.follow_groups(idle, cx);
        // (while a change made here is on its way, a refresh could still bring the old state)
        let idle = idle && !self.news.echoing(now);
        if idle && self.news.library && self.refreshed_at.elapsed() >= REFRESH_EVERY {
            self.refresh(cx);
        } else if idle && self.news.user_data && self.progress_at.elapsed() >= REFRESH_EVERY {
            self.refresh_user_data(cx);
        }
        polled
    }

    /// Watched marks, resume points or favorites changed elsewhere: only the rows made of them
    /// and the title on display are loaded again.
    fn refresh_user_data(&mut self, cx: &mut Context<Self>) {
        self.progress_at = Instant::now();
        self.news.user_data = false;
        if !self.home.loaded {
            return; // (the home is on its way, or cannot be reached)
        }
        let offline = self.offline.clone();
        self.fetch(
            false,
            cx,
            move |c| {
                // (what was watched elsewhere, for the downloads)
                let _ = offline.sync(&c);
                std::thread::scope(|s| {
                    let next_up = s.spawn(|| c.next_up(20));
                    let favorites = s.spawn(|| c.favorites(20));
                    let resume = c.resume(20)?;
                    Ok((resume, next_up.join().ok().and_then(|r| r.ok()), favorites.join().ok().and_then(|r| r.ok())))
                })
            },
            |this, r, cx| {
                let Ok((resume, next_up, favorites)) = r else { return };
                let home = &mut this.home;
                for (row, fresh) in
                    [(&mut home.resume, Some(resume)), (&mut home.next_up, next_up), (&mut home.favorites, favorites)]
                {
                    // (a failure keeps what is shown)
                    if let Some(fresh) = fresh {
                        *row = fresh;
                    }
                }
                this.show_offline_progress(cx);
            },
        );
        self.refresh_title(cx);
    }

    /// Reloads the home and the displayed page without emptying them: new series and
    /// episodes, watched marks, resume points appear without leaving the page, which
    /// keeps its scroll position. Called after a playback, when the window comes back
    /// to the front, and every minute while the catalogue is shown without the server's news.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.show_offline_progress(cx);
        // with the server's news, nothing else needs to be asked for between two of them
        const WHOLE_EVERY: Duration = Duration::from_secs(10 * 60);
        if self.client.is_none() || self.refreshed_at.elapsed() < REFRESH_EVERY {
            return;
        }
        let followed = self.live.as_ref().is_some_and(|l| l.connected());
        let whole = self.news.library || self.news.played || self.refreshed_at.elapsed() >= WHOLE_EVERY;
        if followed && self.home.loaded && !whole {
            if self.progress_at.elapsed() >= REFRESH_EVERY {
                self.refresh_user_data(cx);
            }
            return;
        }
        self.refreshed_at = Instant::now();
        self.progress_at = self.refreshed_at;
        self.news = News { echo_until: self.news.echo_until, ..Default::default() };
        self.load_home_with(true, cx);
        self.mark_grids_stale();
        self.check_downloads(cx);
        cx.notify();
        if let Some(Page::Library { items, loading: false, .. }) = self.stack.last()
            && items.is_empty()
        {
            self.reload_library(cx);
        }
        self.refresh_title(cx);
    }

    /// Reloads the page of a title, if one is displayed, without emptying it.
    fn refresh_title(&mut self, cx: &mut Context<Self>) {
        match self.stack.last() {
            Some(Page::Series { .. }) => self.reload_series(true, cx),
            Some(Page::Detail { item, .. }) => {
                let id = item.id.clone();
                self.fetch(
                    true,
                    cx,
                    move |c| c.item(&id),
                    |this, r, cx| {
                        if let (Ok(full), Some(Page::Detail { item, tint, .. })) = (r, this.stack.last_mut()) {
                            *tint = view::tint_of(&full);
                            *item = full;
                            this.show_offline_progress(cx);
                        }
                    },
                );
            }
            // (search results: left as they are, rerunning would scroll back to the top)
            Some(
                Page::Library { .. }
                | Page::Search(_)
                | Page::Person { .. }
                | Page::Downloads
                | Page::SyncPlay
                | Page::Local
                | Page::Prefs,
            )
            | None => {}
        }
    }

    /// Reloads the series page on display without emptying it. `follow`: the season shown
    /// moves on with the next episode to watch.
    fn reload_series(&mut self, follow: bool, cx: &mut Context<Self>) {
        let Some(Page::Series { series, seasons, season, next_up, .. }) = self.stack.last() else { return };
        let id = series.id.clone();
        let season_id = seasons.get(*season).map(|s| s.id.clone());
        // the season shown is the one of the next episode (not picked by hand):
        // it follows if the next episode is now in another season
        let follows_next =
            follow && next_up.as_ref().is_some_and(|n| n.season_id.is_some() && n.season_id == season_id);
        self.fetch(
            true,
            cx,
            move |c| {
                let full = c.item(&id)?;
                let seasons = c.seasons(&id)?;
                let next = c.series_next_up(&id).ok().flatten();
                let eps = match &season_id {
                    Some(s) => Some(c.episodes(&id, s)?),
                    None => None,
                };
                Ok((full, seasons, next, eps, season_id))
            },
            move |this, r, cx| {
                let Some(Page::Series { series, seasons, season, episodes, next_up, loading, tint, .. }) =
                    this.stack.last_mut()
                else {
                    return;
                };
                if seasons.is_empty() {
                    return; // the page's first load is still on its way
                }
                let Ok((full, new_seasons, next, eps, season_id)) = r else {
                    *loading = false;
                    return;
                };
                *tint = view::tint_of(&full);
                *series = full;
                *next_up = next;
                let active = seasons.get(*season).map(|s| s.id.clone());
                let next = next_up.as_ref().and_then(|n| n.season_id.as_deref()).filter(|_| follows_next);
                let (index, own) = season_after_reload(&new_seasons, active.as_deref(), season_id.as_deref(), next);
                *seasons = new_seasons;
                *season = index;
                match eps {
                    Some(eps) if own => {
                        *episodes = eps;
                        *loading = false;
                    }
                    _ => this.load_episodes(cx),
                }
            },
        );
    }

    fn push(&mut self, page: Page, cx: &mut Context<Self>) {
        self.close_filters(cx);
        self.leave_page();
        self.stack.push(page);
        self.reset_page_scroll();
        cx.notify();
    }

    /// The grids, even under another page, date from before a change of the catalogue: only
    /// what they show is loaded again.
    fn mark_grids_stale(&mut self) {
        for page in &mut self.stack {
            if let Page::Library { items, stale, exhausted, .. } = page {
                *stale = (0..items.len().div_ceil(PAGE as usize)).collect();
                *exhausted = false;
            }
        }
        if let Some(client) = &self.client {
            client.forget_playlist();
        }
    }

    /// Previous page. Returns `false` if we were already on the home.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.adding {
            self.cancel_adding(cx);
            return true;
        }
        if self.stack.pop().is_none() {
            return false;
        }
        self.leave_page();
        // (the page that was loading when the grid was left has been given up)
        if matches!(self.stack.last(), Some(Page::Library { loading: true, .. })) {
            self.load_library_page(cx);
        }
        if matches!(self.stack.last(), Some(Page::Library { filters_loading: true, .. })) {
            self.load_filters(cx);
        }
        match self.stack.last() {
            // (left before its seasons came: they have been given up too)
            Some(Page::Series { series, seasons, loading: true, .. }) if seasons.is_empty() => {
                let id = series.id.clone();
                self.load_series(id, cx);
            }
            // (an episode may have been watched or marked on the page just left)
            _ => self.reload_series(true, cx),
        }
        cx.notify();
        true
    }

    fn open_library(&mut self, lib: Item, cx: &mut Context<Self>) {
        if crate::prefs::get().last_library.as_deref() != Some(lib.id.as_str()) {
            crate::prefs::update(|p| p.last_library = Some(lib.id.clone()));
        }
        self.reset_grid_scroll();
        self.push(
            Page::Library {
                lib,
                items: Vec::new(),
                total: 0,
                loading: true,
                load_error: None,
                exhausted: false,
                query: LibraryQuery::default(),
                filters: QueryFilters::default(),
                filters_loading: true,
                filters_open: false,
                stale: Default::default(),
            },
            cx,
        );
        self.load_library_page(cx);
        self.load_filters(cx);
    }

    /// Asks what the displayed library can be filtered on.
    fn load_filters(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, .. }) = self.stack.last() else { return };
        let lib = lib.clone();
        self.fetch(
            true,
            cx,
            move |c| c.library_filters(&lib),
            |this, r, _| {
                if let Some(Page::Library { filters, filters_loading, .. }) = this.stack.last_mut() {
                    *filters_loading = false;
                    if let Ok(f) = r {
                        *filters = f;
                    }
                }
            },
        );
    }

    /// Opens the filters panel of the displayed library, or closes it.
    fn toggle_filters(&mut self, cx: &mut Context<Self>) {
        if let Some(Page::Library { filters_open, .. }) = self.stack.last_mut() {
            *filters_open = !*filters_open;
            cx.notify();
        }
    }

    /// Closes the filters panel. Returns `false` if it was not open.
    pub fn close_filters(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Page::Library { filters_open, .. }) = self.stack.last_mut() else { return false };
        cx.notify();
        std::mem::take(filters_open)
    }

    /// Changes the filters of the displayed library: it is reloaded only if they do change.
    fn set_filters(&mut self, change: impl FnOnce(&mut LibraryQuery), cx: &mut Context<Self>) {
        let Some(Page::Library { query, .. }) = self.stack.last() else { return };
        let mut new = query.clone();
        change(&mut new);
        if new != *query {
            self.set_library_query(|q| *q = new, cx);
        }
    }

    /// Changes the sort or filters of the displayed library and reloads it.
    fn set_library_query(&mut self, change: impl FnOnce(&mut LibraryQuery), cx: &mut Context<Self>) {
        let Some(Page::Library { items, total, query, stale, filters_loading, .. }) = self.stack.last_mut() else {
            return;
        };
        let filters_loading = *filters_loading;
        change(query);
        items.clear();
        stale.clear();
        self.grid_scroll.0.borrow().base_handle.set_offset(gpui::Point::default());
        *total = 0;
        self.leave_page(); // ignore pages still on their way for the old query
        self.load_library_page(cx);
        if filters_loading {
            self.load_filters(cx); // (given up with them)
        }
        cx.notify();
    }

    /// Loads the next page of the displayed library.
    fn load_library_page(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, items, query, loading, load_error, exhausted, .. }) = self.stack.last_mut()
        else {
            return;
        };
        let (lib, start, query) = (lib.clone(), items.len() as u32, query.clone());
        *loading = true;
        *load_error = None;
        *exhausted = false;
        self.fetch_long(
            true,
            cx,
            move |c, stop| c.library_until(&lib, &query, start, query.page_size(PAGE), stop),
            |this, r, _| {
                if let Some(Page::Library { items, total, loading, load_error, exhausted, .. }) = this.stack.last_mut()
                {
                    *loading = false;
                    match r {
                        Ok(r) => {
                            *total = r.total_record_count;
                            *exhausted = !append_titles(items, r.items);
                        }
                        Err(e) => *load_error = Some(e),
                    }
                }
            },
        );
    }

    /// The titles `shown` are on screen: those loaded before the last change of the
    /// catalogue are loaded again, in place. If titles were added, removed or moved, the
    /// whole grid is (`reload_library`). Those that came in one go are asked for one by one
    /// instead: the same request would shuffle them again (random order), or look through
    /// the whole library (HDR).
    fn refresh_shown(&mut self, shown: std::ops::Range<usize>, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, items, query, stale, .. }) = self.stack.last_mut() else { return };
        if shown.is_empty() || stale.is_empty() {
            return;
        }
        let page = PAGE as usize;
        let blocks: Vec<usize> = (shown.start / page..=(shown.end - 1) / page).filter(|b| stale.remove(b)).collect();
        if query.in_one_go() {
            let ids: Vec<Vec<String>> = blocks
                .iter()
                .filter_map(|b| items.chunks(page).nth(*b))
                .map(|block| block.iter().map(|i| i.id.clone()).collect())
                .collect();
            for ids in ids {
                self.fetch(
                    true,
                    cx,
                    move |c| c.items(&ids),
                    |this, r, _| {
                        if let (Ok(fresh), Some(Page::Library { items, .. })) = (r, this.stack.last_mut()) {
                            replace_titles(items, fresh);
                        }
                    },
                );
            }
            return;
        }
        let (lib, query) = (lib.clone(), query.clone());
        for block in blocks {
            let (lib, query) = (lib.clone(), query.clone());
            self.fetch(
                true,
                cx,
                move |c| c.library(&lib, &query, block as u32 * PAGE, PAGE),
                move |this, r, cx| {
                    let Ok(r) = r else { return };
                    let Some(Page::Library { items, total, .. }) = this.stack.last_mut() else { return };
                    if *total != r.total_record_count || !replace_block(items, block * page, r.items) {
                        this.reload_library(cx);
                    }
                },
            );
        }
    }

    /// Loads again every title of the grid loaded so far, and the filters offered.
    fn reload_library(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, items, query, stale, .. }) = self.stack.last_mut() else { return };
        stale.clear();
        let n = (items.len() as u32).max(query.page_size(PAGE));
        let (lib, query) = (lib.clone(), query.clone());
        self.fetch_long(
            true,
            cx,
            move |c, stop| c.library_until(&lib, &query, 0, n, stop),
            move |this, r, _| {
                let Some(Page::Library { items, total, load_error, exhausted, .. }) = this.stack.last_mut() else {
                    return;
                };
                let r = match r {
                    Ok(r) => r,
                    Err(e) => {
                        // (titles are shown: they stay, the next refresh tries again)
                        if items.is_empty() {
                            *load_error = Some(e);
                        }
                        return;
                    }
                };
                (*load_error, *exhausted) = (None, false);
                // pages loaded meanwhile by scrolling are kept after the fresh ones
                let tail = if items.len() > n as usize { items.split_off(n as usize) } else { Vec::new() };
                *items = r.items;
                if !tail.is_empty() {
                    append_titles(items, tail);
                }
                *total = r.total_record_count;
            },
        );
        self.load_filters(cx);
    }

    /// Opens a catalogue item: series → seasons, movie/episode → detail page,
    /// library → grid.
    fn open(&mut self, item: Item, cx: &mut Context<Self>) {
        match item.kind.as_str() {
            "CollectionFolder"
            | "UserView"
            | "BoxSet"
            | "Folder"
            | "Playlist"
            | "PlaylistsFolder"
            | "ManualPlaylistsFolder" => self.open_library(item, cx),
            "Series" => self.open_series(item, cx),
            "Season" => {
                let Some(sid) = item.series_id.clone() else { return };
                let series = Item { id: sid, name: item.series_name.clone().unwrap_or_default(), ..Default::default() };
                self.open_series(series, cx)
            }
            "Person" => self.open_person(item, cx),
            _ => self.open_detail(item, cx),
        }
    }

    fn open_series(&mut self, series: Item, cx: &mut Context<Self>) {
        let id = series.id.clone();
        self.push(
            Page::Series {
                tint: view::tint_of(&series),
                loading: true,
                series,
                seasons: Vec::new(),
                season: 0,
                episodes: Vec::new(),
                next_up: None,
                similar: Vec::new(),
            },
            cx,
        );
        self.load_similar(id.clone(), cx);
        self.load_series(id, cx);
    }

    /// First load of the series page on display.
    fn load_series(&mut self, id: String, cx: &mut Context<Self>) {
        self.fetch(
            true,
            cx,
            move |c| Ok((c.item(&id)?, c.seasons(&id)?, c.series_next_up(&id).ok().flatten())),
            |this, r, cx| {
                let (full, seasons, next) = match r {
                    Ok(r) => r,
                    Err(e) => return this.episodes_failed(e),
                };
                if let Some(Page::Series { series, seasons: s, season, next_up, tint, .. }) = this.stack.last_mut() {
                    *tint = view::tint_of(&full);
                    *series = full;
                    // season of the next episode, otherwise the first one not fully watched
                    *season = next
                        .as_ref()
                        .and_then(|n| seasons.iter().position(|s| Some(&s.id) == n.season_id.as_ref()))
                        .or_else(|| seasons.iter().position(|s| !s.played()))
                        .unwrap_or(0);
                    *s = seasons;
                    *next_up = next;
                }
                this.load_episodes(cx);
            },
        );
    }

    fn select_season(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(Page::Series { season, episodes, .. }) = self.stack.last_mut() {
            *season = index;
            episodes.clear();
        }
        self.load_episodes(cx);
    }

    fn load_episodes(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Series { series, seasons, season, loading, .. }) = self.stack.last_mut() else { return };
        let Some(s) = seasons.get(*season) else {
            *loading = false; // (a series without any season)
            return;
        };
        *loading = true;
        let (series_id, season_id) = (series.id.clone(), s.id.clone());
        let asked = season_id.clone();
        self.fetch(
            true,
            cx,
            move |c| c.episodes(&series_id, &season_id),
            move |this, r, _| {
                let Some(Page::Series { seasons, season, episodes, loading, .. }) = this.stack.last_mut() else {
                    return;
                };
                // (another season may have been picked meanwhile)
                if seasons.get(*season).is_none_or(|s| s.id != asked) {
                    return;
                }
                match r {
                    Ok(eps) => {
                        *episodes = eps;
                        *loading = false;
                    }
                    Err(e) => this.episodes_failed(e),
                }
            },
        );
    }

    /// The seasons or the episodes of the series on display did not come: nothing is awaited
    /// any more.
    fn episodes_failed(&mut self, error: String) {
        if let Some(Page::Series { loading, .. }) = self.stack.last_mut() {
            *loading = false;
        }
        self.show_action_error(error);
    }

    fn open_detail(&mut self, item: Item, cx: &mut Context<Self>) {
        let id = item.id.clone();
        // (an episode is in no saga; a title opened by its id has no kind yet)
        let film = item.kind != "Episode";
        let tint = view::tint_of(&item);
        self.push(Page::Detail { item, version: None, similar: Vec::new(), collections: Vec::new(), tint }, cx);
        self.show_offline_progress(cx);
        self.check_downloads(cx);
        self.load_similar(id.clone(), cx);
        if film {
            self.load_collections(id.clone(), cx);
        }
        self.fetch(
            true,
            cx,
            move |c| c.item(&id),
            |this, r, cx| {
                if let (Ok(full), Some(Page::Detail { item, tint, .. })) = (r, this.stack.last_mut()) {
                    *tint = view::tint_of(&full);
                    *item = full;
                    this.show_offline_progress(cx);
                    this.warm_detail();
                }
            },
        );
    }

    /// Another version was picked on the page of a film or an episode.
    fn select_version(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(Page::Detail { item, version, .. }) = self.stack.last_mut() else { return };
        let shown = version.clone().or_else(|| self.offline.version(&self.session, &item.id));
        if item.source(shown.as_deref()).is_some_and(|s| s.id == id) {
            return;
        }
        *version = Some(id);
        // (the file of the version left is no longer needed)
        self.stop_warming();
        self.warm_detail();
        cx.notify();
    }

    /// Warms up the version shown on the page of a film or an episode.
    fn warm_detail(&mut self) {
        let Some(Page::Detail { item, version, .. }) = self.stack.last() else { return };
        let (item, version) = (item.clone(), version.clone());
        // (a file of this computer needs no preparation)
        if self.downloaded(&item.id, version.as_deref()).is_some() {
            return;
        }
        self.warm(item.id.clone(), version, item.resume_secs(), Some(item));
    }

    /// Similar titles of the page just opened (apart: the page does not wait for them).
    fn load_similar(&mut self, id: String, cx: &mut Context<Self>) {
        self.fetch(
            true,
            cx,
            move |c| c.similar(&id, 14),
            |this, r, _| {
                if let (Ok(found), Some(Page::Detail { similar, .. } | Page::Series { similar, .. })) =
                    (r, this.stack.last_mut())
                {
                    *similar = found;
                }
            },
        );
    }

    /// Collections of the film just opened (apart, as the similar titles).
    fn load_collections(&mut self, id: String, cx: &mut Context<Self>) {
        self.fetch_long(
            true,
            cx,
            move |c, stop| c.collections_of(&id, stop),
            |this, r, _| {
                if let (Ok(found), Some(Page::Detail { collections, .. })) = (r, this.stack.last_mut()) {
                    *collections = found;
                }
            },
        );
    }

    /// Films and series of an actor or a director.
    fn open_person(&mut self, person: Item, cx: &mut Context<Self>) {
        let id = person.id.clone();
        self.push(Page::Person { person, items: None }, cx);
        self.fetch(
            true,
            cx,
            move |c| c.person_items(&id),
            |this, r, _| {
                if let Some(Page::Person { items, .. }) = this.stack.last_mut() {
                    *items = Some(r.unwrap_or_default());
                }
            },
        );
    }

    /// Prepares playback: makes the server read the parts of the file needed at startup
    /// (see `Client::warm_up`), once in a while per item, `version` picked and position.
    fn warm(&mut self, id: String, version: Option<String>, at: f64, full: Option<Item>) {
        let Some(client) = self.client() else { return };
        // (the first version has its own id, not always known yet: that of the item stands for it)
        let source = version.as_deref().or(full.as_ref().and_then(|i| i.source(None)).map(|s| s.id.as_str()));
        let key = WarmKey::new(source.unwrap_or(&id), at);
        let now = Instant::now();
        if is_warm(&self.warmed, &key, now) {
            return;
        }
        // one at a time: each reads several megabytes
        self.stop_warming();
        self.warmed.retain(|_, at| now.duration_since(*at) < WARM_FOR);
        self.warmed.insert(key.clone(), now);
        let stop = Arc::new(AtomicBool::new(false));
        self.warming = Some((key, stop.clone()));
        drop(self.workers.run(move || {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let Some(item) = full.or_else(|| client.files(&id).ok().flatten()) else { return };
            client.warm_up(&item, version.as_deref(), at, &stop);
        }));
    }

    /// Stops the warm-up under way; its item may be warmed up again later.
    fn stop_warming(&mut self) {
        let Some((key, stop)) = self.warming.take() else { return };
        // (its task holds the other reference: none left, it had finished)
        if Arc::strong_count(&stop) > 1 {
            stop.store(true, Ordering::Relaxed);
            self.warmed.remove(&key);
        }
    }

    /// Hovering a playable card: warm-up if the mouse stays on it for 0.8 s.
    fn hover_card(&mut self, item: &Item, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.hovered.as_deref() == Some(item.id.as_str()) {
                self.hovered = None;
            }
            if self.warming.as_ref().is_some_and(|(key, _)| key.id == item.id) {
                self.stop_warming();
            }
            return;
        }
        if !item.is_playable()
            || is_warm(&self.warmed, &WarmKey::new(&item.id, item.resume_secs()), Instant::now())
            || self.offline.version(&self.session, &item.id).is_some()
        {
            return;
        }
        let (id, at) = (item.id.clone(), item.resume_secs());
        self.hovered = Some(id.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            let _ = this.update(cx, |this, _| {
                if this.hovered.as_deref() == Some(id.as_str()) {
                    this.warm(id, None, at, None);
                }
            });
        })
        .detach();
    }

    /// Runs the search 250 ms after the last keystroke.
    fn search_soon(&mut self, cx: &mut Context<Self>) {
        self.search_seq += 1;
        let seq = self.search_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update(cx, |this, cx| {
                if this.search_seq == seq {
                    this.run_search(cx);
                }
            });
        })
        .detach();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |f, cx| f.set_text("", cx));
        if let Some(page) = self.search_results() {
            *page = SearchPage::default();
        }
        self.search.read(cx).focus(window);
        cx.notify();
    }

    /// The search page, even under the page of one of its results.
    fn search_results(&mut self) -> Option<&mut SearchPage> {
        self.stack.iter_mut().find_map(|p| if let Page::Search(s) = p { Some(s) } else { None })
    }

    /// The search page, if `term` is still what is searched for (late answers are dropped).
    fn search_results_for(&mut self, term: &str, cx: &Context<Self>) -> Option<&mut SearchPage> {
        if self.search.read(cx).text.trim() != term {
            return None;
        }
        self.search_results()
    }

    /// Searches for the titles, the people and the lines of dialogue, each shown as soon as it arrives.
    fn run_search(&mut self, cx: &mut Context<Self>) {
        // (Enter: the search awaiting the pause after the last keystroke is this one)
        self.search_seq += 1;
        let term = self.search.read(cx).text.trim().to_string();
        self.run_quote_search(&term, cx);
        let Some(page) = self.search_results() else { return };
        if term.is_empty() {
            *page = SearchPage::default();
            cx.notify();
            return;
        }
        page.loading = true;
        page.loading_people = true;
        let asked = term.clone();
        self.fetch(false, cx, move |c| c.search(&asked, 60), {
            let term = term.clone();
            move |this, r, cx| {
                let Some(page) = this.search_results_for(&term, cx) else { return };
                page.loading = false;
                page.results = r.unwrap_or_default();
                if matches!(this.stack.last(), Some(Page::Search(_))) {
                    this.reset_page_scroll(); // new results: back to the top
                }
            }
        });
        let asked = term.clone();
        self.fetch(
            false,
            cx,
            move |c| c.search_people(&asked, 20),
            move |this, r, cx| {
                let Some(page) = this.search_results_for(&term, cx) else { return };
                page.loading_people = false;
                page.people = r.unwrap_or_default();
                this.scroll_handle("people").set_offset(gpui::Point::default());
            },
        );
    }

    /// Searches for the lines of dialogue, if the server can; asks it first if need be. Nothing
    /// of it is ever an error on screen, nor the end of the session: the section is just absent.
    fn run_quote_search(&mut self, term: &str, cx: &mut Context<Self>) {
        if self.client.is_none() {
            return;
        }
        if self.quote_search == QuoteSearch::Unknown {
            self.quote_search = QuoteSearch::Asking;
            self.fetch(
                false,
                cx,
                |c| Ok(c.quotes_supported()),
                |this, r, cx| {
                    this.quote_search = r.ok().flatten().map_or(QuoteSearch::Unknown, QuoteSearch::Known);
                    // the search on screen was waiting for it
                    if this.quote_search == QuoteSearch::Known(true) {
                        let term = this.search.read(cx).text.trim().to_string();
                        this.run_quote_search(&term, cx);
                    }
                },
            );
        }
        let wanted = self.quote_search == QuoteSearch::Known(true) && quotes::is_searchable(term);
        let Some(page) = self.search_results() else { return };
        page.loading_quotes = wanted;
        if !wanted {
            page.quotes.clear();
            return;
        }
        let term = term.to_string();
        let asked = term.clone();
        self.fetch(
            false,
            cx,
            move |c| Ok(c.search_quotes(&asked, QUOTES).unwrap_or_default()),
            move |this, r, cx| {
                let Some(page) = this.search_results_for(&term, cx) else { return };
                page.loading_quotes = false;
                page.quotes = r.unwrap_or_default();
                this.scroll_handle("quotes").set_offset(gpui::Point::default());
            },
        );
    }

    fn play(&mut self, item: Item, start: f64, cx: &mut Context<Self>) {
        self.play_version(item, None, start, cx);
    }

    /// Plays the version `source` of `item` (its first one when `None`).
    fn play_version(&mut self, item: Item, source: Option<String>, start: f64, cx: &mut Context<Self>) {
        // (what it reads is needed now: leaving the card must not stop it)
        self.warming = None;
        cx.emit(BrowseEvent::Play { item: Box::new(item), source, start });
    }

    fn set_played(&mut self, item: &Item, played: bool, cx: &mut Context<Self>) {
        let id = item.id.clone();
        // one request at a time per item: two could reach the server in the wrong order
        if !self.marking.insert(id.clone()) {
            return;
        }
        self.action_error = None;
        self.news.changed_here(Instant::now());
        // a downloaded title: recorded here first, the server may be out of reach
        let recorded = self.offline.record_played(&self.session, &id, played);
        self.show_offline_progress(cx);
        cx.notify();
        let (offline, session) = (self.offline.clone(), self.session.clone());
        let (kept, marked) = (recorded.is_some(), id.clone());
        if self.client.is_none() {
            self.marking.remove(&marked); // (no answer will come: recorded here only)
            return;
        }
        self.fetch(
            false,
            cx,
            move |c| {
                c.set_played(&id, played)?;
                if let Some(progress) = recorded {
                    offline.mark_synced(&session, &id, &progress);
                }
                c.item(&id)
            },
            move |this, r, cx| {
                this.marking.remove(&marked);
                this.news.changed_here(Instant::now());
                // (a downloaded title keeps its mark here, sent later)
                if let Err(e) = &r
                    && !kept
                {
                    this.show_action_error(e.clone());
                }
                if let Ok(full) = r {
                    match this.stack.last_mut() {
                        Some(Page::Detail { item, .. }) if item.id == full.id => *item = full,
                        // an episode marked from its row: shown at once, then the counts and
                        // the next episode, without leaving the season
                        Some(Page::Series { episodes, .. }) => {
                            if let Some(e) = episodes.iter_mut().find(|e| e.id == full.id) {
                                *e = full;
                            }
                            this.reload_series(false, cx);
                        }
                        _ => {}
                    }
                }
                this.load_home_with(true, cx);
            },
        );
    }

    /// Tells, on the page of a title, that a change made there did not reach the server.
    fn show_action_error(&mut self, error: String) {
        if matches!(self.stack.last(), Some(Page::Detail { .. } | Page::Series { .. })) {
            self.action_error = Some(error);
        }
    }

    /// Adds an item to the favorites, or removes it: shown at once, undone if the server
    /// refuses.
    fn set_favorite(&mut self, id: String, favorite: bool, cx: &mut Context<Self>) {
        // one request at a time per item: two could reach the server in the wrong order
        if !self.favoriting.insert(id.clone()) {
            return;
        }
        self.show_favorite(&id, favorite);
        cx.notify();
        let item_id = id.clone();
        self.fetch(
            false,
            cx,
            move |c| c.set_favorite(&item_id, favorite),
            move |this, r, cx| {
                this.favoriting.remove(&id);
                this.news.changed_here(Instant::now());
                // (also when it worked: a refresh under way may have brought the old mark back)
                this.show_favorite(&id, if r.is_ok() { favorite } else { !favorite });
                if r.is_ok() {
                    this.mark_grids_stale();
                    this.load_home_with(true, cx);
                }
            },
        );
    }

    /// Favorite mark of an item, on the pages open on it.
    fn show_favorite(&mut self, id: &str, favorite: bool) {
        for page in &mut self.stack {
            if let Page::Detail { item, .. } | Page::Series { series: item, .. } = page
                && item.id == id
            {
                item.user_data.get_or_insert_default().is_favorite = favorite;
            }
        }
    }

    // ------------------------------------------------------------ sidebar navigation

    /// Navigation entry matching the displayed page (the root of the stack).
    pub fn nav(&self) -> Nav {
        match self.stack.first() {
            None if self.local_only => Nav::Local,
            None => Nav::Home,
            Some(Page::Search(_)) => Nav::Search,
            Some(Page::Library { lib, .. }) => Nav::Library(lib.id.clone()),
            Some(Page::Downloads) => Nav::Downloads,
            Some(Page::SyncPlay) => Nav::SyncPlay,
            Some(Page::Local) => Nav::Local,
            Some(Page::Prefs) => Nav::Prefs,
            // detail page opened from the home
            Some(_) => Nav::Home,
        }
    }

    /// Opens a sidebar navigation entry (starts again from its root).
    pub fn navigate(&mut self, nav: Nav, window: &mut Window, cx: &mut Context<Self>) {
        self.stack.clear();
        self.leave_page();
        self.drag_over = false;
        match nav {
            Nav::Home => self.load_home(cx),
            Nav::Search => {
                self.stack.push(Page::Search(SearchPage::default()));
                self.run_search(cx);
                self.search.read(cx).focus(window);
            }
            Nav::Library(id) => {
                if let Some(lib) = self.home.views.iter().find(|v| v.id == id).cloned() {
                    self.open_library(lib, cx);
                }
            }
            Nav::Downloads => self.show_downloads(cx),
            Nav::SyncPlay => {
                self.groups.error = None;
                self.groups.joining = None;
                self.stack.push(Page::SyncPlay);
                self.load_groups(cx);
            }
            Nav::Local => {
                self.recents = crate::recent::load();
                self.stack.push(Page::Local);
            }
            Nav::Prefs => {
                self.pref_quality = crate::jellyfin::load_quality();
                self.pref_shaders = Self::load_pref_shaders();
                self.shortcut_note = None;
                self.stack.push(Page::Prefs);
            }
        }
        if !self.stack.is_empty() {
            self.reset_page_scroll();
        }
        cx.notify();
    }

    /// A preference changed: redraws the whole window (accent color).
    fn prefs_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        cx.refresh_windows();
    }

    fn set_accent(&mut self, hex: u32, cx: &mut Context<Self>) {
        crate::prefs::update(|p| p.accent = hex);
        self.accent_field.update(cx, |f, cx| f.set_text(&format!("#{hex:06X}"), cx));
        self.prefs_changed(cx);
    }

    /// The whole interface changes at once: texts are looked up at every rendering.
    fn set_ui_lang(&mut self, lang: crate::i18n::UiLang, cx: &mut Context<Self>) {
        crate::prefs::update(|p| p.ui_lang = lang);
        // (written in the previous language)
        self.shortcut_note = None;
        self.prefs_changed(cx);
    }

    fn set_default_quality(&mut self, q: Option<crate::jellyfin::Quality>, cx: &mut Context<Self>) {
        self.pref_quality = q;
        cx.emit(BrowseEvent::SetQuality(q));
        cx.notify();
    }

    fn load_pref_shaders() -> [Vec<String>; 2] {
        use crate::shaders::{Category, load};
        [load(Category::Anime), load(Category::Other)]
    }

    fn set_default_shaders(&mut self, category: crate::shaders::Category, list: Vec<String>, cx: &mut Context<Self>) {
        self.pref_shaders[(category == crate::shaders::Category::Other) as usize] = list.clone();
        cx.emit(BrowseEvent::SetShaders(category, list));
        cx.notify();
    }

    fn reset_prefs(&mut self, cx: &mut Context<Self>) {
        let p = crate::prefs::reset();
        self.accent_field.update(cx, |f, cx| f.set_text(&format!("#{:06X}", p.accent), cx));
        self.set_default_quality(None, cx);
        self.shortcut_note = None;
        keys::apply(&p.shortcuts, cx);
        self.prefs_changed(cx);
    }

    /// The next key pressed becomes the one of `shortcut` (a second click gives up).
    fn capture_shortcut(&mut self, shortcut: Shortcut, window: &mut Window, cx: &mut Context<Self>) {
        let again = self.capturing.as_ref().is_some_and(|(s, _)| *s == shortcut);
        self.stop_capture(window, cx);
        self.shortcut_note = None;
        if !again {
            self.capturing = Some((shortcut, window.focused(cx)));
            window.focus(&self.capture_focus);
        }
    }

    fn stop_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, before)) = self.capturing.take() else { return };
        // (unless the focus has already gone elsewhere)
        if self.capture_focus.is_focused(window)
            && let Some(before) = before
        {
            window.focus(&before);
        }
        cx.notify();
    }

    fn on_capture_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(shortcut) = self.capturing.as_ref().map(|(s, _)| *s) else { return };
        cx.stop_propagation();
        match keys::capture(&e.keystroke) {
            Capture::Ignore => {}
            Capture::Cancel => self.stop_capture(window, cx),
            Capture::Reserved => {
                self.shortcut_note = Some((
                    shortcut,
                    tr(
                        "0–9, < et > sont réservées à la position et à la vitesse.",
                        "0–9, < and > are reserved for position and speed.",
                    )
                    .into(),
                ));
                cx.notify();
            }
            Capture::Key(key) => {
                let mut owner = None;
                self.change_shortcuts(|o| owner = keys::assign(o, shortcut, &key), cx);
                self.shortcut_note = owner.map(|o| {
                    (
                        shortcut,
                        trf!(
                            "{} ne sert plus à « {} ».",
                            "{} is no longer used for “{}”.",
                            keys::format(&key),
                            o.label()
                        ),
                    )
                });
                self.stop_capture(window, cx);
            }
        }
    }

    /// `None`: all of them.
    fn reset_shortcuts(&mut self, shortcut: Option<Shortcut>, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_capture(window, cx);
        self.shortcut_note = None;
        self.change_shortcuts(
            |o| match shortcut {
                Some(s) => keys::reset(o, s),
                None => o.clear(),
            },
            cx,
        );
    }

    /// Changes the keyboard shortcuts: saved, and in use at once.
    fn change_shortcuts(&mut self, change: impl FnOnce(&mut keys::Overrides), cx: &mut Context<Self>) {
        let p = crate::prefs::update(|p| change(&mut p.shortcuts));
        keys::apply(&p.shortcuts, cx);
        self.prefs_changed(cx);
    }

    /// `PLAYER_START_PAGE` (diagnostics, screenshots): page opened at launch,
    /// `search:<text>`, `library:<name>`, `detail:<id>`, `series:<id>`, `downloads`, `syncplay`,
    /// `local`, `prefs`.
    fn open_start_page(&mut self, cx: &mut Context<Self>) {
        // "Open Lantern on" preference, only once at launch
        if !self.started {
            self.started = true;
            if std::env::var_os("PLAYER_START_PAGE").is_none() && self.stack.is_empty() {
                match crate::prefs::get().start_page {
                    crate::prefs::StartPage::Home => {}
                    crate::prefs::StartPage::Local => {
                        self.recents = crate::recent::load();
                        self.stack.push(Page::Local);
                    }
                    crate::prefs::StartPage::LastLibrary => {
                        let last = crate::prefs::get().last_library;
                        if let Some(lib) = self.home.views.iter().find(|v| Some(&v.id) == last.as_ref()).cloned() {
                            self.open_library(lib, cx);
                        }
                    }
                }
                cx.notify();
            }
        }
        if std::mem::replace(&mut self.start_page_handled, true) {
            return;
        }
        let Some(spec) = std::env::var("PLAYER_START_PAGE").ok() else { return };
        let (kind, arg) = spec.split_once(':').unwrap_or((spec.as_str(), ""));
        match kind {
            "library" => {
                if let Some(lib) = self.home.views.iter().find(|v| v.name.eq_ignore_ascii_case(arg)).cloned() {
                    self.open_library(lib, cx);
                }
            }
            "detail" => self.open_detail(Item { id: arg.into(), ..Default::default() }, cx),
            "series" => self.open_series(Item { id: arg.into(), ..Default::default() }, cx),
            "search" => {
                self.stack.push(Page::Search(SearchPage::default()));
                self.search.update(cx, |f, cx| f.set_text(arg, cx));
                self.run_search(cx);
            }
            "downloads" => self.show_downloads(cx),
            "syncplay" => {
                self.stack.push(Page::SyncPlay);
                self.load_groups(cx);
            }
            "local" => {
                self.recents = crate::recent::load();
                self.stack.push(Page::Local);
            }
            "prefs" => {
                self.pref_quality = crate::jellyfin::load_quality();
                self.pref_shaders = Self::load_pref_shaders();
                self.stack.push(Page::Prefs);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Serverless mode (from the login screen).
    fn use_local_only(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.local_only = true;
        self.navigate(Nav::Local, window, cx);
    }

    /// Signs out, back to the login screen.
    fn change_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.logout(cx);
        self.local_only = false;
        self.login.step = LoginStep::Server;
        self.login.error = None;
        self.login.server.read(cx).focus(window);
        self.scan_network(cx);
    }

    // ------------------------------------------------------------ local files

    fn play_local(&mut self, source: String, cx: &mut Context<Self>) {
        cx.emit(BrowseEvent::PlayLocal(source));
    }

    /// Opens the desktop file picker.
    fn open_file_dialog(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Ouvrir une vidéo", "Open a video").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(p) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.play_local(p.to_string_lossy().into_owned(), cx));
            }
        })
        .detach();
    }

    /// Plays the URL (or path) from the clipboard.
    fn paste_url(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let text = text.lines().next().unwrap_or("").trim().to_string();
        if !text.is_empty() {
            self.play_local(text, cx);
        }
    }

    fn remove_recent(&mut self, source: &str, cx: &mut Context<Self>) {
        crate::recent::remove(source);
        self.recents = crate::recent::load();
        cx.notify();
    }

    /// Reloaded after a playback (the list has changed).
    pub fn refresh_recents(&mut self, cx: &mut Context<Self>) {
        self.recents = crate::recent::load();
        cx.notify();
    }

    // ------------------------------------------------------------ SyncPlay

    /// Groups open on the server.
    fn load_groups(&mut self, cx: &mut Context<Self>) {
        // (a slow server: the requests would pile up)
        if self.groups.loading || self.client.is_none() {
            return;
        }
        self.groups.loading = true;
        self.groups.asked_at = Some(Instant::now());
        self.fetch(
            false,
            cx,
            |c| c.sync_play_groups(),
            |this, r, _| {
                this.groups.loading = false;
                match r {
                    Ok(open) => this.groups.open = Some(open),
                    Err(e) => this.groups.error = Some(Self::group_error(e)),
                }
            },
        );
    }

    fn group_error(e: String) -> String {
        // (a right of the account, given in the server's dashboard)
        if crate::jellyfin::is_forbidden(&e) {
            tr("Ton compte n'a pas le droit d'utiliser SyncPlay.", "Your account is not allowed to use SyncPlay.")
                .into()
        } else {
            e
        }
    }

    /// Joins or creates a group; the server's news then tell the player which one it is in.
    fn enter_group(&mut self, request: syncplay::Request, cx: &mut Context<Self>) {
        if self.groups.joining.is_some() {
            return;
        }
        if !self.live.as_ref().is_some_and(|l| l.connected()) {
            self.groups.error = Some(
                tr(
                    "La connexion en direct avec le serveur n'est pas établie. Réessaie.",
                    "The live connection to the server is not established. Try again.",
                )
                .into(),
            );
            cx.notify();
            return;
        }
        self.groups.error = None;
        self.groups.joining = Some(Instant::now());
        cx.notify();
        self.fetch(
            false,
            cx,
            move |c| c.sync_play(&request),
            |this, r, _| {
                if let Err(e) = r {
                    this.groups.joining = None;
                    this.groups.error = Some(Self::group_error(e));
                }
            },
        );
    }

    fn join_group(&mut self, group_id: String, cx: &mut Context<Self>) {
        self.enter_group(syncplay::Request::Join { group_id }, cx);
    }

    fn create_group(&mut self, cx: &mut Context<Self>) {
        let name = trf!("Groupe de {}", "{}'s group", self.session.user_name);
        self.enter_group(syncplay::Request::New { name }, cx);
    }

    /// The player joined a group, left it, or its participants changed.
    pub fn set_group(&mut self, group: Option<SyncPlayGroup>, cx: &mut Context<Self>) {
        self.groups.joining = None;
        if group.is_some() {
            self.groups.error = None;
        } else {
            self.groups.asked_at = None; // (the list is asked again)
        }
        self.groups.joined = group;
        cx.notify();
    }

    /// The server did not let this account in.
    pub fn group_refused(&mut self, message: &str, cx: &mut Context<Self>) {
        self.groups.joining = None;
        self.groups.error = Some(message.into());
        self.groups.asked_at = None;
        cx.notify();
    }

    /// While the SyncPlay page is shown outside a group: its list stays up to date.
    fn follow_groups(&mut self, idle: bool, cx: &mut Context<Self>) {
        const EVERY: Duration = Duration::from_secs(5);
        // (whatever is on screen: nothing could be joined any more otherwise)
        if self.groups.joining.is_some_and(|t| t.elapsed() > EVERY * 2) {
            self.groups.joining = None;
            self.groups.error = Some(tr("Le serveur n'a pas répondu.", "The server did not answer.").into());
            cx.notify();
        }
        if !idle || self.groups.joined.is_some() || !matches!(self.stack.last(), Some(Page::SyncPlay)) {
            return;
        }
        if self.groups.asked_at.is_none_or(|t| t.elapsed() >= EVERY) {
            self.load_groups(cx);
        }
    }

    // ------------------------------------------------------------ server unreachable

    /// Retries the home in 15 s (countdown displayed).
    fn schedule_retry(&mut self, cx: &mut Context<Self>) {
        const DELAY: Duration = Duration::from_secs(15);
        let at = Instant::now() + DELAY;
        self.retry_at = Some(at);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let go = this.update(cx, |this, cx| {
                    if this.retry_at != Some(at) {
                        return None; // cancelled or replaced
                    }
                    cx.notify(); // countdown
                    Some(Instant::now() >= at)
                });
                match go {
                    Ok(Some(true)) => {
                        let _ = this.update(cx, |this, cx| this.retry_now(cx));
                        return;
                    }
                    Ok(Some(false)) => {}
                    _ => return,
                }
            }
        })
        .detach();
    }

    fn retry_now(&mut self, cx: &mut Context<Self>) {
        self.retry_at = None;
        self.home.error = None;
        self.home.loaded = false;
        self.load_home(cx);
        cx.notify();
    }

    /// Marks a whole season as watched (or unwatched), then reloads the series.
    fn set_season_played(&mut self, season_id: String, played: bool, cx: &mut Context<Self>) {
        if self.client.is_none() || !self.marking.insert(season_id.clone()) {
            return;
        }
        self.action_error = None;
        self.news.changed_here(Instant::now());
        let marked = season_id.clone();
        // (not bound to the page: the change is made even if it is left)
        self.fetch(
            false,
            cx,
            move |c| c.set_played(&season_id, played),
            move |this, r, cx| {
                this.marking.remove(&marked);
                this.news.changed_here(Instant::now());
                match r {
                    Ok(()) => {
                        this.reload_series(false, cx);
                        this.load_home_with(true, cx);
                    }
                    Err(e) => this.show_action_error(e),
                }
            },
        );
    }

    /// Title of the displayed page (window title bar).
    pub fn page_title(&self) -> String {
        if self.adding || (self.client.is_none() && !self.local_only) {
            return tr("Connexion", "Sign in").into();
        }
        if self.home.error.is_some() && self.stack.is_empty() {
            return tr("Serveur injoignable", "Server unreachable").into();
        }
        match self.stack.last() {
            None => tr("Accueil", "Home").into(),
            Some(Page::Library { lib, .. }) => lib.name.clone(),
            Some(Page::Series { series, .. }) => series.name.clone(),
            Some(Page::Detail { item, .. }) => item.name.clone(),
            Some(Page::Person { person, .. }) => person.name.clone(),
            Some(Page::Search(_)) => tr("Rechercher", "Search").into(),
            Some(Page::Downloads) => tr("Téléchargements", "Downloads").into(),
            Some(Page::SyncPlay) => "SyncPlay".into(),
            Some(Page::Local) => tr("Fichiers locaux", "Local files").into(),
            Some(Page::Prefs) => tr("Préférences", "Preferences").into(),
        }
    }

    // ------------------------------------------------------------ downloads

    pub fn offline(&self) -> &Offline {
        &self.offline
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The title on this computer, if its file is still there: the version `source`, any
    /// without it.
    pub fn downloaded(&self, item_id: &str, source: Option<&str>) -> Option<Download> {
        self.offline.find(&self.session, item_id, source).filter(|d| d.file_path.is_file())
    }

    /// The server cannot be asked anything for now.
    fn is_offline(&self) -> bool {
        self.client.is_none() || self.home.error.is_some()
    }

    fn show_downloads(&mut self, cx: &mut Context<Self>) {
        self.offline_error = None;
        self.check_downloads(cx);
        self.stack.push(Page::Downloads);
        self.watch_downloads(cx);
    }

    /// The page of a title shows what was watched here, even if the server does not know yet.
    fn show_offline_progress(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Detail { item, .. }) = self.stack.last_mut() else { return };
        let before = (item.resume_secs(), item.played());
        self.offline.overlay(&self.session, item);
        if (item.resume_secs(), item.played()) != before {
            cx.notify();
        }
    }

    /// Looks in the background for the files of the downloads: one may have been deleted by
    /// something else.
    fn check_downloads(&mut self, cx: &mut Context<Self>) {
        let offline = self.offline.clone();
        let checked = self.workers.run(move || offline.check_files());
        cx.spawn(async move |this, cx| {
            if checked.await == Ok(true) {
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    fn start_download(&mut self, item: &Item, source_id: &str, cx: &mut Context<Self>) {
        let Some(client) = self.client() else { return };
        self.offline.start(&client, item, source_id);
        self.watch_downloads(cx);
        cx.notify();
    }

    fn cancel_download(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.offline.cancel(key);
        cx.notify();
    }

    fn delete_download(&mut self, key: &Key, cx: &mut Context<Self>) {
        self.offline_error = None;
        // hidden at once; its files (gigabytes) and the index are changed in the background
        self.offline.delete_soon(key);
        let (offline, key) = (self.offline.clone(), key.clone());
        let deleted = self.workers.run(move || offline.delete(&key));
        cx.spawn(async move |this, cx| {
            if let Ok(Err(e)) = deleted.await {
                let _ = this.update(cx, |this, cx| {
                    this.offline_error = Some(e.clone());
                    this.show_action_error(e);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Redraws twice a second as long as a download is under way.
    fn watch_downloads(&mut self, cx: &mut Context<Self>) {
        if self.watching_downloads || !self.offline.busy() {
            return;
        }
        self.watching_downloads = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let busy = this.update(cx, |this, cx| {
                    // (one last time once they are all over)
                    cx.notify();
                    this.watching_downloads = this.offline.busy();
                    this.watching_downloads
                });
                if !busy.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn client_for_playback(&self) -> Option<Client> {
        self.client.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(ids: std::ops::Range<usize>, name: &str) -> Vec<Item> {
        ids.map(|i| Item { id: i.to_string(), name: name.into(), ..Default::default() }).collect()
    }

    #[test]
    fn a_block_is_replaced_in_place_only_if_it_holds_the_same_titles() {
        let page = PAGE as usize;
        let mut items = titles(0..page + 30, "old");
        // last block, partly loaded: the server knows more titles
        assert!(replace_block(&mut items, page, titles(page..page + 50, "new")));
        assert_eq!(items.len(), page + 30);
        assert_eq!((items[page - 1].name.as_str(), items[page].name.as_str()), ("old", "new"));
        // a title added, a title missing, a block that is no longer there
        assert!(!replace_block(&mut items, 0, titles(1..page + 1, "new")));
        assert!(!replace_block(&mut items, 0, titles(0..page - 1, "new")));
        assert!(!replace_block(&mut items, page * 3, Vec::new()));
        assert_eq!(items[0].name, "old");
    }

    #[test]
    fn a_page_that_brings_nothing_new_ends_the_loading() {
        let mut items = titles(0..3, "old");
        assert!(append_titles(&mut items, titles(2..5, "new")));
        assert_eq!(items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["0", "1", "2", "3", "4"]);
        assert_eq!(items[2].name, "old");
        assert!(!append_titles(&mut items, titles(1..4, "new")));
        assert!(!append_titles(&mut items, Vec::new()));
        assert_eq!(items.len(), 5);
    }

    #[test]
    fn the_season_picked_during_a_reload_stays() {
        let seasons = titles(0..4, "season"); // ("0" to "3")
        let after = |active, asked, next| season_after_reload(&seasons, active, asked, next);
        assert_eq!(after(Some("2"), Some("2"), None), (2, true));
        // another one was picked while the request was under way
        assert_eq!(after(Some("3"), Some("2"), None), (3, false));
        assert_eq!(after(Some("3"), Some("2"), Some("1")), (3, false));
        // the next episode is now in another season
        assert_eq!(after(Some("1"), Some("1"), Some("2")), (2, false));
        assert_eq!(after(Some("1"), Some("1"), Some("1")), (1, true));
        assert_eq!(after(Some("1"), Some("1"), Some("gone")), (1, true));
        // the season shown is gone
        assert_eq!(after(Some("gone"), Some("gone"), None), (0, false));
    }

    #[test]
    fn the_echo_of_a_change_made_here_is_ignored() {
        let start = Instant::now();
        let mut news = News::default();
        news.add(false, true, start);
        assert!(news.user_data && !news.library);
        news.changed_here(start);
        news.add(false, true, start + ECHO / 2);
        assert!(!news.user_data);
        // the library's news always count
        news.add(true, true, start + ECHO / 2);
        assert!(news.library && !news.user_data);
        news.add(false, true, start + ECHO);
        assert!(news.user_data);
    }

    #[test]
    fn a_file_is_warmed_up_again_elsewhere_or_later() {
        let now = Instant::now();
        let warmed = HashMap::from([(WarmKey::new("v", 125.), now)]);
        assert!(is_warm(&warmed, &WarmKey::new("v", 130.), now));
        assert!(!is_warm(&warmed, &WarmKey::new("v", 600.), now));
        assert!(!is_warm(&warmed, &WarmKey::new("w", 125.), now));
        assert!(!is_warm(&warmed, &WarmKey::new("v", 125.), now + WARM_FOR));
    }

    #[test]
    fn titles_in_random_order_are_replaced_where_they_are() {
        let mut items = titles(0..4, "old");
        items.swap(0, 3);
        replace_titles(&mut items, titles(2..6, "new"));
        let shown: Vec<_> = items.iter().map(|i| (i.id.as_str(), i.name.as_str())).collect();
        assert_eq!(shown, [("3", "new"), ("1", "old"), ("2", "new"), ("0", "old")]);
        replace_titles(&mut items, Vec::new());
        assert_eq!(items.len(), 4);
    }

    #[test]
    fn a_whole_library_is_replaced_without_comparing_every_title_with_every_other() {
        // (50,000 × 50,000 comparisons would take minutes)
        let mut items = titles(0..50_000, "old");
        items.reverse();
        replace_titles(&mut items, titles(0..50_000, "new"));
        assert!(items.iter().all(|i| i.name == "new"));
        assert_eq!((items[0].id.as_str(), items[49_999].id.as_str()), ("49999", "0"));
    }

    #[test]
    fn a_color_is_taken_only_whole() {
        assert_eq!(parse_color(" #3FD0F2 "), Some(0x3FD0F2));
        assert_eq!(parse_color("e50914"), Some(0xE50914));
        for bad in ["", "#", "#3FD0F", "#3FD0F2A", "#3FD0G2", "+3FD0F", "##3FD0F2", "éàü"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }
}
