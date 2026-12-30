//! Jellyfin catalogue: login, home (Resume, Next Up, Recently Added),
//! libraries, series (seasons, episodes), detail pages, search.
//!
//! Standalone GPUI component, shown by the player when nothing is playing.
//! It plays nothing itself: it emits `BrowseEvent::Play`, handled by the player.

mod catalogue;
mod detail;
mod groups;
mod login;
mod marks;
mod navigation;
mod offline;
mod search;
mod view;
mod workers;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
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
use crate::update::{self, Check};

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

/// Where the search for a newer release, then its installation, stand.
#[derive(Default)]
enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Done(Check),
    Installing(update::Progress),
    /// Why the installation failed, and the release to try again.
    Failed(String, Check),
    /// The new version is in place, to start in this file. Shown when it could not be started
    /// right away, for the reason given or because Lantern was busy.
    Installed(PathBuf, Option<String>),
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
    /// Menu open on a card of the home.
    card_menu: Option<marks::CardMenu>,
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
            card_menu: None,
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
            this.login.server.update(cx, |field, cx| field.focus(window, cx));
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
        if matches!(self.update, UpdateStatus::Checking | UpdateStatus::Installing(_) | UpdateStatus::Installed(..)) {
            return;
        }
        if asked {
            self.update = UpdateStatus::Checking;
            cx.notify();
        }
        let check = self.workers.run(update::check);
        cx.spawn(async move |this, cx| {
            let result = check.await.unwrap_or(Check::Failed);
            let _ = this.update(cx, |this, cx| {
                // (startup: never replaces what the button asked for)
                let wanted = asked || matches!((&this.update, &result), (UpdateStatus::Idle, Check::Available { .. }));
                if wanted {
                    this.update = UpdateStatus::Done(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Installs the newer release that was found, then restarts Lantern.
    fn install_update(&mut self, cx: &mut Context<Self>) {
        let (UpdateStatus::Done(found) | UpdateStatus::Failed(_, found)) = &self.update else { return };
        let Check::Available { package: Some(package), .. } = found else { return };
        let (found, package) = (found.clone(), package.clone());
        self.update = UpdateStatus::Installing(update::Progress::Downloading { done: 0, total: None });
        cx.notify();
        use futures::StreamExt;
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        let install = self.workers.run(move || {
            update::install(&package, |progress| {
                let _ = tx.unbounded_send(progress);
            })
        });
        cx.spawn(async move |this, cx| {
            // (ends with the installation, which holds the other end)
            while let Some(progress) = rx.next().await {
                let shown = this.update(cx, |this, cx| {
                    this.update = UpdateStatus::Installing(progress);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = install
                .await
                .unwrap_or_else(|_| Err(tr("L'installation a échoué.", "The installation failed.").to_string()));
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(exe) => {
                        this.update = UpdateStatus::Installed(exe, None);
                        // never cuts a film started in the meantime, nor a download
                        if this.was_idle && !this.offline.busy() {
                            this.restart_updated(cx);
                        }
                    }
                    Err(e) => this.update = UpdateStatus::Failed(e, found),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts the version just installed and quits this one.
    fn restart_updated(&mut self, cx: &mut Context<Self>) {
        let UpdateStatus::Installed(exe, error) = &mut self.update else { return };
        match update::relaunch(exe) {
            Ok(()) => cx.quit(),
            Err(e) => {
                *error = Some(trf!(
                    "Mise à jour installée, mais Lantern n'a pas pu redémarrer : {e}",
                    "Update installed, but Lantern could not restart: {e}"
                ));
                cx.notify();
            }
        }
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
        self.card_menu = None;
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
