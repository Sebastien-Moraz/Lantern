//! Catalogue Jellyfin : connexion, accueil (Reprendre, À suivre, Ajouts récents),
//! bibliothèques, séries (saisons, épisodes), fiches, recherche.
//!
//! Composant GPUI autonome, affiché par le lecteur quand rien n'est en lecture.
//! Il ne lit rien lui-même : il émet `BrowseEvent::Play`, traité par le lecteur.

mod view;

use std::sync::Arc;

use gpui::{App, AppContext, Context, Entity, EventEmitter, RenderImage, Subscription, Window};

use crate::jellyfin::{Client, ImageCache, Item, Session, normalize_server};
use crate::ui::text_field::{TextField, TextFieldEvent};

/// Taille d'une page de bibliothèque chargée d'un coup.
const PAGE: u32 = 120;

pub enum BrowseEvent {
    /// Lire `item` à partir de `start` secondes.
    Play { item: Box<Item>, start: f64 },
}

#[derive(Clone, PartialEq)]
enum LoginStep {
    /// Saisie du serveur.
    Server,
    /// Quick Connect : code affiché, en attente de validation.
    QuickConnect { code: String },
    /// Nom d'utilisateur et mot de passe.
    Password,
}

struct Login {
    server: Entity<TextField>,
    user: Entity<TextField>,
    password: Entity<TextField>,
    step: LoginStep,
    busy: bool,
    error: Option<String>,
    /// Numéro de tentative : une attente Quick Connect abandonnée s'arrête d'elle-même.
    attempt: u64,
}

#[derive(Default)]
struct Home {
    views: Vec<Item>,
    resume: Vec<Item>,
    next_up: Vec<Item>,
    /// Ajouts récents, par bibliothèque.
    latest: Vec<(Item, Vec<Item>)>,
    loaded: bool,
    error: Option<String>,
}

enum Page {
    Library { lib: Item, items: Vec<Item>, total: u32, loading: bool },
    Series { series: Item, seasons: Vec<Item>, season: usize, episodes: Vec<Item> },
    Detail { item: Item },
    Search { results: Vec<Item>, loading: bool },
}

pub struct Browser {
    session: Session,
    client: Option<Client>,
    login: Login,
    home: Home,
    /// Pile de navigation (la page affichée est la dernière). Vide = accueil.
    stack: Vec<Page>,
    /// Incrémenté à chaque navigation : les réponses d'une page quittée sont ignorées.
    nav_gen: u64,
    search: Entity<TextField>,
    images: ImageCache,
    /// Éléments dont le fichier a déjà été « réchauffé » sur le serveur (`warm`).
    warmed: std::collections::HashSet<String>,
    /// Carte survolée (réchauffage après un court délai).
    hovered: Option<String>,
    /// Position de défilement des rangées de l'accueil.
    row_scroll: std::cell::RefCell<std::collections::HashMap<String, gpui::ScrollHandle>>,
    _subs: Vec<Subscription>,
    _tasks: Vec<gpui::Task<()>>,
}

impl EventEmitter<BrowseEvent> for Browser {}

impl Browser {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let session = Session::load();
        let client = session.logged_in().then(|| Client::new(session.clone()));

        // affiches prêtes → redessin (regroupé)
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
        let server = cx.new(|cx| TextField::new("Adresse du serveur (ex. jellyfin.local:8096)", default_server, cx));
        let user = cx.new(|cx| TextField::new("Nom d'utilisateur", &session.user_name, cx));
        let password = cx.new(|cx| TextField::new("Mot de passe", "", cx).secret());
        let search = cx.new(|cx| TextField::new("Rechercher un film, une série…", "", cx));

        let subs = vec![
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
            cx.subscribe(&search, |this, _, e: &TextFieldEvent, cx| {
                if matches!(e, TextFieldEvent::Submit) {
                    this.run_search(cx);
                }
            }),
        ];

        let mut this = Self {
            session,
            client,
            login: Login { server, user, password, step: LoginStep::Server, busy: false, error: None, attempt: 0 },
            home: Home::default(),
            stack: Vec::new(),
            nav_gen: 0,
            search,
            images,
            row_scroll: Default::default(),
            warmed: Default::default(),
            hovered: None,
            _subs: subs,
            _tasks: vec![image_task],
        };
        this.load_home(cx);
        // pas encore connecté : le curseur est dans le champ du serveur
        if this.client.is_none() {
            this.login.server.read(cx).focus(window);
        }
        this
    }

    fn client(&self) -> Option<Client> {
        self.client.clone()
    }

    /// Lance `job` en fond avec le client, puis `done` sur l'interface. Si `page_bound`,
    /// la réponse est ignorée quand l'utilisateur a changé de page entre-temps.
    fn fetch<R: Send + 'static>(
        &mut self,
        page_bound: bool,
        cx: &mut Context<Self>,
        job: impl FnOnce(Client) -> crate::jellyfin::Result<R> + Send + 'static,
        done: impl FnOnce(&mut Self, crate::jellyfin::Result<R>, &mut Context<Self>) + 'static,
    ) {
        let Some(client) = self.client() else { return };
        let generation = self.nav_gen;
        cx.spawn(async move |this, cx| {
            let r = cx.background_executor().spawn(async move { job(client) }).await;
            let _ = this.update(cx, |this, cx| {
                // jeton révoqué ou expiré : retour à l'écran de connexion
                if let Err(e) = &r
                    && crate::jellyfin::is_unauthorized(e)
                    && this.client.is_some()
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

    // ------------------------------------------------------------ connexion

    /// Client non connecté pour l'adresse saisie.
    fn anonymous_client(&self, cx: &App) -> Client {
        let mut s = self.session.clone();
        s.server = normalize_server(&self.login.server.read(cx).text);
        s.token.clear();
        Client::new(s)
    }

    fn start_quick_connect(&mut self, cx: &mut Context<Self>) {
        let client = self.anonymous_client(cx);
        self.login.busy = true;
        self.login.error = None;
        self.login.attempt += 1;
        let attempt = self.login.attempt;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let bg = cx.background_executor().clone();
            let c = client.clone();
            let start = bg
                .spawn(async move {
                    let info = c.public_info()?;
                    if !c.quick_connect_enabled() {
                        return Err("Quick Connect est désactivé sur ce serveur : utilise le mot de passe.".into());
                    }
                    Ok((info, c.quick_connect_start()?))
                })
                .await;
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
            // attente de la validation (10 min au plus)
            for _ in 0..300 {
                bg.timer(std::time::Duration::from_secs(2)).await;
                let still_waiting = this.update(cx, |this, _| this.login.attempt == attempt).unwrap_or(false);
                if !still_waiting {
                    return;
                }
                let (c, secret) = (client.clone(), qc.secret.clone());
                let r = bg
                    .spawn(async move {
                        if c.quick_connect_check(&secret)? {
                            c.quick_connect_finish(&secret).map(Some)
                        } else {
                            Ok(None)
                        }
                    })
                    .await;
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
            let _ = this.update(cx, |this, cx| this.login_failed("Code expiré, recommence.".into(), attempt, cx));
        })
        .detach();
    }

    fn login_password(&mut self, cx: &mut Context<Self>) {
        let client = self.anonymous_client(cx);
        let user = self.login.user.read(cx).text.clone();
        let password = self.login.password.read(cx).text.clone();
        self.login.busy = true;
        self.login.error = None;
        self.login.attempt += 1;
        let attempt = self.login.attempt;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let r = cx
                .background_executor()
                .spawn(async move {
                    let info = client.public_info()?;
                    let auth = client.login_password(&user, &password)?;
                    Ok::<_, String>(client.with_auth(&auth, &info.server_name))
                })
                .await;
            let _ = this.update(cx, |this, cx| match r {
                Ok(c) => this.logged(c, cx),
                Err(e) => this.login_failed(e, attempt, cx),
            });
        })
        .detach();
        // le mot de passe ne reste pas en mémoire dans le champ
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

    fn logged(&mut self, client: Client, cx: &mut Context<Self>) {
        client.session().save();
        self.session = client.session().clone();
        self.images.set_client(Some(client.clone()));
        self.client = Some(client);
        self.login.busy = false;
        self.stack.clear();
        self.load_home(cx);
        cx.notify();
    }

    /// La session n'est plus acceptée par le serveur : on se reconnecte.
    fn session_expired(&mut self, cx: &mut Context<Self>) {
        self.client = None;
        self.session.token.clear();
        self.session.save();
        self.images.set_client(None);
        self.home = Home::default();
        self.stack.clear();
        self.login.step = LoginStep::Server;
        self.login.busy = false;
        self.login.error = Some("Session expirée : reconnecte-toi.".into());
        cx.notify();
    }

    pub fn logout(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.client.take() {
            cx.background_executor().spawn(async move { c.logout() }).detach();
        }
        self.session.token.clear();
        self.session.save();
        self.images.set_client(None);
        self.images.clear_disk();
        self.home = Home::default();
        self.stack.clear();
        cx.notify();
    }

    // ------------------------------------------------------------ chargements

    /// (Re)charge l'accueil : bibliothèques, reprise, à suivre, ajouts récents.
    pub fn load_home(&mut self, cx: &mut Context<Self>) {
        self.fetch(
            false,
            cx,
            |c| {
                // lecture interrompue la dernière fois (appli tuée) : on la termine d'abord
                crate::jellyfin::pending::flush_at_startup();
                let views = c.views()?;
                let resume = c.resume(20)?;
                let next_up = c.next_up(20).unwrap_or_default();
                let latest = views
                    .iter()
                    .filter(|v| matches!(v.collection_type.as_deref(), Some("movies" | "tvshows") | None))
                    .filter_map(|v| Some((v.clone(), c.latest(&v.id, 20).ok()?)))
                    .collect();
                Ok(Home { views, resume, next_up, latest, loaded: true, error: None })
            },
            |this, r, _| match r {
                Ok(h) => this.home = h,
                Err(e) => this.home.error = Some(e),
            },
        );
    }

    fn push(&mut self, page: Page, cx: &mut Context<Self>) {
        self.images.cancel_pending();
        self.nav_gen += 1;
        self.stack.push(page);
        cx.notify();
    }

    /// Page précédente. Renvoie `false` si on était déjà à l'accueil.
    pub fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.stack.pop().is_none() {
            return false;
        }
        self.images.cancel_pending();
        self.nav_gen += 1;
        cx.notify();
        true
    }

    fn go_home(&mut self, cx: &mut Context<Self>) {
        self.stack.clear();
        self.nav_gen += 1;
        self.load_home(cx);
        cx.notify();
    }

    fn open_library(&mut self, lib: Item, cx: &mut Context<Self>) {
        self.push(Page::Library { lib: lib.clone(), items: Vec::new(), total: 0, loading: true }, cx);
        self.load_library_page(cx);
    }

    /// Charge la page suivante de la bibliothèque affichée.
    fn load_library_page(&mut self, cx: &mut Context<Self>) {
        let Some(Page::Library { lib, items, .. }) = self.stack.last_mut() else { return };
        let (lib, start) = (lib.clone(), items.len() as u32);
        if let Some(Page::Library { loading, .. }) = self.stack.last_mut() {
            *loading = true;
        }
        self.fetch(
            true,
            cx,
            move |c| c.library(&lib, start, PAGE),
            |this, r, _| {
                if let Some(Page::Library { items, total, loading, .. }) = this.stack.last_mut() {
                    *loading = false;
                    if let Ok(r) = r {
                        *total = r.total_record_count;
                        items.extend(r.items);
                    }
                }
            },
        );
    }

    /// Ouvre un élément du catalogue : série → saisons, film/épisode → fiche,
    /// bibliothèque → grille.
    fn open(&mut self, item: Item, cx: &mut Context<Self>) {
        match item.kind.as_str() {
            "CollectionFolder" | "UserView" | "BoxSet" | "Folder" => self.open_library(item, cx),
            "Series" => self.open_series(item, cx),
            "Season" => {
                let Some(sid) = item.series_id.clone() else { return };
                let series = Item { id: sid, name: item.series_name.clone().unwrap_or_default(), ..Default::default() };
                self.open_series(series, cx)
            }
            _ => self.open_detail(item, cx),
        }
    }

    fn open_series(&mut self, series: Item, cx: &mut Context<Self>) {
        let id = series.id.clone();
        self.push(Page::Series { series, seasons: Vec::new(), season: 0, episodes: Vec::new() }, cx);
        self.fetch(
            true,
            cx,
            move |c| Ok((c.item(&id)?, c.seasons(&id)?)),
            |this, r, cx| {
                let Ok((full, seasons)) = r else { return };
                if let Some(Page::Series { series, seasons: s, season, .. }) = this.stack.last_mut() {
                    *series = full;
                    // première saison pas entièrement vue
                    *season = seasons.iter().position(|s| !s.played()).unwrap_or(0);
                    *s = seasons;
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
        let Some(Page::Series { series, seasons, season, .. }) = self.stack.last() else { return };
        let Some(s) = seasons.get(*season) else { return };
        let (series_id, season_id) = (series.id.clone(), s.id.clone());
        self.fetch(
            true,
            cx,
            move |c| c.episodes(&series_id, &season_id),
            |this, r, _| {
                if let (Ok(eps), Some(Page::Series { episodes, .. })) = (r, this.stack.last_mut()) {
                    *episodes = eps;
                }
            },
        );
    }

    fn open_detail(&mut self, item: Item, cx: &mut Context<Self>) {
        let id = item.id.clone();
        self.push(Page::Detail { item }, cx);
        self.fetch(
            true,
            cx,
            move |c| c.item(&id),
            |this, r, cx| {
                if let (Ok(full), Some(Page::Detail { item })) = (r, this.stack.last_mut()) {
                    let (resume, warm) = (full.resume_secs(), full.clone());
                    *item = full;
                    this.warm(warm.id.clone(), resume, Some(warm), cx);
                }
            },
        );
    }

    /// Prépare la lecture : fait lire au serveur les zones du fichier utiles au démarrage
    /// (voir `Client::warm_up`), une seule fois par élément.
    fn warm(&mut self, id: String, at: f64, full: Option<Item>, cx: &mut Context<Self>) {
        let Some(client) = self.client() else { return };
        if !self.warmed.insert(id.clone()) {
            return;
        }
        cx.background_executor()
            .spawn(async move {
                let item = match full {
                    Some(i) => i,
                    None => match client.item(&id) {
                        Ok(i) => i,
                        Err(_) => return,
                    },
                };
                client.warm_up(&item, at);
            })
            .detach();
    }

    /// Survol d'une carte lisible : réchauffage si la souris y reste 0,35 s.
    fn hover_card(&mut self, item: &Item, hovered: bool, cx: &mut Context<Self>) {
        if !hovered {
            if self.hovered.as_deref() == Some(item.id.as_str()) {
                self.hovered = None;
            }
            return;
        }
        if !item.is_playable() || self.warmed.contains(&item.id) {
            return;
        }
        let (id, at) = (item.id.clone(), item.resume_secs());
        self.hovered = Some(id.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(350)).await;
            let _ = this.update(cx, |this, cx| {
                if this.hovered.as_deref() == Some(id.as_str()) {
                    this.warm(id, at, None, cx);
                }
            });
        })
        .detach();
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.stack.last(), Some(Page::Search { .. })) {
            self.push(Page::Search { results: Vec::new(), loading: false }, cx);
        }
        self.search.read(cx).focus(window);
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let term = self.search.read(cx).text.trim().to_string();
        if term.is_empty() {
            return;
        }
        if let Some(Page::Search { loading, .. }) = self.stack.last_mut() {
            *loading = true;
        }
        self.fetch(
            true,
            cx,
            move |c| c.search(&term, 60),
            |this, r, _| {
                if let Some(Page::Search { results, loading }) = this.stack.last_mut() {
                    *loading = false;
                    *results = r.unwrap_or_default();
                }
            },
        );
    }

    fn play(&mut self, item: Item, start: f64, cx: &mut Context<Self>) {
        cx.emit(BrowseEvent::Play { item: Box::new(item), start });
    }

    fn set_played(&mut self, item: &Item, played: bool, cx: &mut Context<Self>) {
        let id = item.id.clone();
        self.fetch(
            false,
            cx,
            move |c| c.set_played(&id, played).and_then(|_| c.item(&id)),
            |this, r, cx| {
                if let (Ok(full), Some(Page::Detail { item })) = (r, this.stack.last_mut())
                    && item.id == full.id
                {
                    *item = full;
                }
                this.load_home(cx);
            },
        );
    }

    /// Image prête ou `None` (chargement lancé).
    fn image(&self, url: Option<String>) -> Option<Arc<RenderImage>> {
        self.images.get(&url?)
    }

    /// Titre de la page affichée (barre de titre de la fenêtre).
    pub fn page_title(&self) -> String {
        if self.client.is_none() {
            return "Connexion".into();
        }
        match self.stack.last() {
            None => "Accueil".into(),
            Some(Page::Library { lib, .. }) => lib.name.clone(),
            Some(Page::Series { series, .. }) => series.name.clone(),
            Some(Page::Detail { item }) => item.name.clone(),
            Some(Page::Search { .. }) => "Rechercher".into(),
        }
    }

    pub fn client_for_playback(&self) -> Option<Client> {
        self.client.clone()
    }
}
