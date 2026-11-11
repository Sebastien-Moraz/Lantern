//! Client Jellyfin : connexion (Quick Connect ou mot de passe), catalogue, images,
//! lecture (flux direct) et suivi de lecture (reprise, « vu »).
//!
//! Toutes les fonctions sont bloquantes : à appeler depuis un thread de fond.
//! La session (serveur, utilisateur, jeton) est gardée dans
//! `~/.local/state/gpui-player/jellyfin.json`, lisible seulement par l'utilisateur.

pub mod images;
pub mod models;
pub mod pending;

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

pub use images::ImageCache;
pub use models::*;

const CLIENT_NAME: &str = "Lecteur GPUI";
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Champs demandés pour les listes (affiches, avancement) : sans les résumés, que les
/// grilles n'affichent pas (une bibliothèque de 1 000 films pèse bien moins lourd).
const LIST_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount";
/// Pour « Reprendre » et « À suivre » (le premier élément sert d'en-tête à l'accueil).
const RESUME_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,Genres";
/// Les épisodes affichent leur résumé dans la liste.
const EPISODE_FIELDS: &str = "PrimaryImageAspectRatio,ChildCount,Overview";
/// Champs demandés pour une fiche détaillée.
const DETAIL_FIELDS: &str =
    "PrimaryImageAspectRatio,ChildCount,RecursiveItemCount,Overview,Genres,MediaSources,OfficialRating,Trickplay,Path";

/// Ce qui est mémorisé entre deux lancements.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub server: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
    pub token: String,
    pub device_id: String,
}

impl Session {
    fn file() -> Option<std::path::PathBuf> {
        Some(crate::paths::state_dir()?.join("jellyfin.json"))
    }

    /// Session enregistrée (même sans jeton : garde le serveur et l'identifiant d'appareil).
    pub fn load() -> Session {
        let mut s: Session = Self::file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if s.device_id.is_empty() {
            s.device_id = random_id();
        }
        s
    }

    pub fn save(&self) {
        let Some(f) = Self::file() else { return };
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let Ok(text) = serde_json::to_string_pretty(self) else { return };
        // le jeton donne accès au compte : fichier lisible par l'utilisateur seul
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&f);
        if let Ok(mut file) = file {
            let _ = file.write_all(text.as_bytes());
        }
    }

    pub fn logged_in(&self) -> bool {
        !self.token.is_empty() && !self.server.is_empty()
    }
}

/// Identifiant aléatoire (128 bits en hexadécimal).
fn random_id() -> String {
    let mut b = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = f.read_exact(&mut b);
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Types d'éléments listés dans une bibliothèque.
fn library_types(library: &Item) -> &'static str {
    match library.collection_type.as_deref() {
        Some("movies") => "Movie",
        Some("tvshows") => "Series",
        Some("boxsets") => "BoxSet",
        _ => "Movie,Series,Video,Folder,BoxSet",
    }
}

/// Nom de la machine, affiché dans Jellyfin (appareils, sessions). Jamais vide :
/// Jellyfin refuse les requêtes sans nom d'appareil (`/etc/hostname` peut être vide).
fn device_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        std::fs::read_to_string("/proc/sys/kernel/hostname")
            .map(|h| h.trim().to_string())
            .ok()
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "Linux".into())
    })
}

/// Adresse saisie → URL de base : ajoute `http://` si absent, retire le `/` final.
pub fn normalize_server(input: &str) -> String {
    let s = input.trim().trim_end_matches('/');
    if s.contains("://") { s.to_string() } else { format!("http://{s}") }
}

struct Inner {
    agent: ureq::Agent,
    session: Session,
}

/// Client HTTP partageable entre threads (connexions réutilisées).
#[derive(Clone)]
pub struct Client(Arc<Inner>);

pub type Result<T> = std::result::Result<T, String>;

/// Texte des erreurs 401 : la session n'est plus valable (jeton révoqué ou expiré).
pub const UNAUTHORIZED: &str = "session expirée ou révoquée";

/// L'erreur signale-t-elle une session plus valable ?
pub fn is_unauthorized(e: &str) -> bool {
    e.contains(UNAUTHORIZED)
}

impl Client {
    pub fn new(session: Session) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent(format!("{CLIENT_NAME}/{CLIENT_VERSION}"))
            .build()
            .into();
        Self(Arc::new(Inner { agent, session }))
    }

    pub fn session(&self) -> &Session {
        &self.0.session
    }

    /// Le même client, connecté avec ce résultat d'authentification.
    pub fn with_auth(&self, auth: &AuthResult, server_name: &str) -> Self {
        let mut s = self.0.session.clone();
        s.user_id = auth.user.id.clone();
        s.user_name = auth.user.name.clone();
        s.token = auth.access_token.clone();
        s.server_name = server_name.to_string();
        Self::new(s)
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.0.session.server)
    }

    /// En-tête d'identification Jellyfin (client, appareil, jeton).
    fn auth_header(&self) -> String {
        let s = &self.0.session;
        let device = device_name();
        let mut h = format!(
            r#"MediaBrowser Client="{CLIENT_NAME}", Device="{device}", DeviceId="{}", Version="{CLIENT_VERSION}""#,
            s.device_id
        );
        if !s.token.is_empty() {
            h.push_str(&format!(r#", Token="{}""#, s.token));
        }
        h
    }

    /// Erreur HTTP → message, avec le début de la réponse du serveur.
    fn check(resp: &mut ureq::http::Response<ureq::Body>, what: &str) -> Result<()> {
        let code = resp.status().as_u16();
        if (200..300).contains(&code) {
            return Ok(());
        }
        let body = resp.body_mut().read_to_string().unwrap_or_default();
        let detail: String = body.chars().take(200).collect();
        Err(match code {
            401 => format!("{what} : {UNAUTHORIZED}"),
            _ if detail.trim().is_empty() => format!("{what} : erreur HTTP {code}"),
            _ => format!("{what} : erreur HTTP {code} — {}", detail.trim()),
        })
    }

    fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        let mut req = self.0.agent.get(self.url(path)).header("Authorization", self.auth_header());
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut resp = req.call().map_err(|e| format!("{path} : {e}"))?;
        Self::check(&mut resp, path)?;
        resp.body_mut().read_json().map_err(|e| format!("{path} : réponse illisible ({e})"))
    }

    fn post_json<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        let mut resp = self
            .0
            .agent
            .post(self.url(path))
            .header("Authorization", self.auth_header())
            .send_json(body)
            .map_err(|e| format!("{path} : {e}"))?;
        Self::check(&mut resp, path)?;
        resp.body_mut().read_json().map_err(|e| format!("{path} : réponse illisible ({e})"))
    }

    /// POST sans réponse attendue.
    fn post(&self, path: &str, body: Option<&serde_json::Value>) -> Result<()> {
        let req = self.0.agent.post(self.url(path)).header("Authorization", self.auth_header());
        let mut resp = match body {
            Some(b) => req.send_json(b),
            None => req.send_empty(),
        }
        .map_err(|e| format!("{path} : {e}"))?;
        Self::check(&mut resp, path)
    }

    /// Octets bruts (images).
    pub fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let mut resp =
            self.0.agent.get(url).header("Authorization", self.auth_header()).call().map_err(|e| e.to_string())?;
        Self::check(&mut resp, "image")?;
        resp.body_mut().with_config().limit(20 << 20).read_to_vec().map_err(|e| e.to_string())
    }

    // ------------------------------------------------------------ connexion

    pub fn public_info(&self) -> Result<PublicInfo> {
        self.get_json("/System/Info/Public", &[])
    }

    pub fn quick_connect_enabled(&self) -> bool {
        self.get_json::<bool>("/QuickConnect/Enabled", &[]).unwrap_or(false)
    }

    /// Démarre Quick Connect : le code est à valider dans Jellyfin
    /// (Paramètres → Quick Connect) depuis un appareil déjà connecté.
    pub fn quick_connect_start(&self) -> Result<QuickConnect> {
        self.post_json("/QuickConnect/Initiate", &json!({}))
    }

    /// `true` quand le code a été validé.
    pub fn quick_connect_check(&self, secret: &str) -> Result<bool> {
        Ok(self.get_json::<QuickConnect>("/QuickConnect/Connect", &[("secret", secret)])?.authenticated)
    }

    pub fn quick_connect_finish(&self, secret: &str) -> Result<AuthResult> {
        self.post_json("/Users/AuthenticateWithQuickConnect", &json!({ "Secret": secret }))
    }

    pub fn login_password(&self, user: &str, password: &str) -> Result<AuthResult> {
        self.post_json("/Users/AuthenticateByName", &json!({ "Username": user, "Pw": password }))
    }

    /// Déconnexion côté serveur (le jeton n'est plus valable).
    pub fn logout(&self) {
        let _ = self.post("/Sessions/Logout", None);
    }

    // ------------------------------------------------------------ catalogue

    fn user(&self) -> &str {
        &self.0.session.user_id
    }

    /// Bibliothèques de l'utilisateur (Films, Séries…).
    pub fn views(&self) -> Result<Vec<Item>> {
        Ok(self.get_json::<ItemsResult>("/UserViews", &[("userId", self.user())])?.items)
    }

    /// En cours de visionnage (« Reprendre »).
    pub fn resume(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", RESUME_FIELDS), ("mediaTypes", "Video")];
        Ok(self.get_json::<ItemsResult>("/UserItems/Resume", &q)?.items)
    }

    /// Prochains épisodes des séries en cours (« À suivre »).
    pub fn next_up(&self, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("limit", &limit), ("fields", RESUME_FIELDS), ("enableResumable", "false")];
        Ok(self.get_json::<ItemsResult>("/Shows/NextUp", &q)?.items)
    }

    /// Derniers ajouts d'une bibliothèque.
    pub fn latest(&self, library_id: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [("userId", self.user()), ("parentId", library_id), ("limit", &limit), ("fields", LIST_FIELDS)];
        self.get_json("/Items/Latest", &q)
    }

    /// Contenu d'une bibliothèque : films ou séries, triés par nom.
    pub fn library(&self, library: &Item, query: &LibraryQuery, start: u32, limit: u32) -> Result<ItemsResult> {
        let (sort_by, natural_ascending) = match query.sort {
            Sort::Name => ("SortName", true),
            Sort::DateAdded => ("DateCreated,SortName", false),
            Sort::Year => ("ProductionYear,PremiereDate,SortName", false),
        };
        let ascending = natural_ascending != query.reversed;
        let (start, limit) = (start.to_string(), limit.to_string());
        let mut q = vec![
            ("userId", self.user()),
            ("parentId", library.id.as_str()),
            ("includeItemTypes", library_types(library)),
            ("recursive", "true"),
            ("sortBy", sort_by),
            ("sortOrder", if ascending { "Ascending" } else { "Descending" }),
            ("fields", LIST_FIELDS),
            ("startIndex", &start),
            ("limit", &limit),
            ("enableTotalRecordCount", "true"),
        ];
        if query.unplayed_only {
            q.push(("isPlayed", "false"));
        }
        if let Some(g) = &query.genre {
            q.push(("genres", g.as_str()));
        }
        self.get_json("/Items", &q)
    }

    /// Nombre de titres d'une bibliothèque (films ou séries).
    pub fn library_count(&self, library: &Item) -> Result<u32> {
        let q = [
            ("userId", self.user()),
            ("parentId", library.id.as_str()),
            ("includeItemTypes", library_types(library)),
            ("recursive", "true"),
            ("limit", "0"),
            ("enableTotalRecordCount", "true"),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.total_record_count)
    }

    /// Genres présents dans une bibliothèque (puces de filtre).
    pub fn library_genres(&self, library: &Item) -> Result<Vec<String>> {
        let q =
            [("userId", self.user()), ("parentId", library.id.as_str()), ("includeItemTypes", library_types(library))];
        Ok(self.get_json::<QueryFilters>("/Items/Filters", &q)?.genres)
    }

    /// L'élément est-il dans une bibliothèque d'animés (nom contenant « anim ») ?
    pub fn in_anime_library(&self, item_id: &str) -> bool {
        self.get_json::<Vec<Item>>(&format!("/Items/{item_id}/Ancestors"), &[("userId", self.user())])
            .map(|a| a.iter().any(|i| i.name.to_lowercase().contains("anim")))
            .unwrap_or(false)
    }

    /// Épisode qui suit `episode` dans la série (saison suivante comprise).
    pub fn next_episode(&self, episode: &Item) -> Result<Option<Item>> {
        let Some(series) = episode.series_id.as_deref() else { return Ok(None) };
        let q = [("userId", self.user()), ("adjacentTo", episode.id.as_str()), ("fields", LIST_FIELDS)];
        let items = self.get_json::<ItemsResult>(&format!("/Shows/{series}/Episodes"), &q)?.items;
        let pos = items.iter().position(|i| i.id == episode.id);
        Ok(pos.and_then(|p| items.into_iter().nth(p + 1)))
    }

    /// Prochain épisode à voir d'une série (« Reprendre S01E06 »).
    pub fn series_next_up(&self, series_id: &str) -> Result<Option<Item>> {
        let q = [("userId", self.user()), ("seriesId", series_id), ("limit", "1"), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>("/Shows/NextUp", &q)?.items.into_iter().next())
    }

    /// Intro, générique, résumé… repérés par le serveur, triés par début.
    pub fn media_segments(&self, item_id: &str) -> Result<Vec<MediaSegment>> {
        let q = [("includeSegmentTypes", "Intro"), ("includeSegmentTypes", "Outro"), ("includeSegmentTypes", "Recap")];
        let mut v = self.get_json::<MediaSegments>(&format!("/MediaSegments/{item_id}"), &q)?.items;
        v.sort_by_key(|s| s.start_ticks);
        Ok(v)
    }

    /// Planche d'aperçus n° `index` (JPEG).
    pub fn trickplay_sheet(&self, item_id: &str, source_id: &str, width: u32, index: u32) -> Result<Vec<u8>> {
        self.get_bytes(&self.url(&format!("/Videos/{item_id}/Trickplay/{width}/{index}.jpg?mediaSourceId={source_id}")))
    }

    /// Fiche complète d'un élément (avec les fichiers et pistes).
    pub fn item(&self, id: &str) -> Result<Item> {
        self.get_json(&format!("/Items/{id}"), &[("userId", self.user()), ("fields", DETAIL_FIELDS)])
    }

    pub fn seasons(&self, series_id: &str) -> Result<Vec<Item>> {
        let q = [("userId", self.user()), ("fields", LIST_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Shows/{series_id}/Seasons"), &q)?.items)
    }

    pub fn episodes(&self, series_id: &str, season_id: &str) -> Result<Vec<Item>> {
        let q = [("userId", self.user()), ("seasonId", season_id), ("fields", EPISODE_FIELDS)];
        Ok(self.get_json::<ItemsResult>(&format!("/Shows/{series_id}/Episodes"), &q)?.items)
    }

    /// Recherche de films, séries et épisodes.
    pub fn search(&self, term: &str, limit: u32) -> Result<Vec<Item>> {
        let limit = limit.to_string();
        let q = [
            ("userId", self.user()),
            ("searchTerm", term),
            ("includeItemTypes", "Movie,Series,Episode"),
            ("recursive", "true"),
            ("limit", &limit),
            ("fields", LIST_FIELDS),
        ];
        Ok(self.get_json::<ItemsResult>("/Items", &q)?.items)
    }

    pub fn set_played(&self, item_id: &str, played: bool) -> Result<()> {
        let path = format!("/UserPlayedItems/{item_id}?userId={}", self.user());
        if played {
            self.post(&path, None)
        } else {
            let mut resp = self
                .0
                .agent
                .delete(self.url(&path))
                .header("Authorization", self.auth_header())
                .call()
                .map_err(|e| e.to_string())?;
            Self::check(&mut resp, "non vu")
        }
    }

    // ------------------------------------------------------------ images

    /// URL d'une image (`kind` : « Primary », « Backdrop », « Thumb »…), au format JPEG,
    /// réduite à `max_width` pixels de large.
    pub fn image_url(&self, item_id: &str, kind: &str, tag: Option<&str>, max_width: u32) -> String {
        let mut u = self.url(&format!("/Items/{item_id}/Images/{kind}?maxWidth={max_width}&quality=90&format=Jpg"));
        if let Some(t) = tag {
            u.push_str(&format!("&tag={t}"));
        }
        u
    }

    // ------------------------------------------------------------ lecture

    /// URL du flux direct (fichier d'origine, sans transcodage) : lue par mpv.
    /// Le jeton est dans l'URL : mpv ne transmet pas nos en-têtes.
    pub fn stream_url(&self, item_id: &str, media_source_id: &str, play_session_id: &str) -> String {
        let s = &self.0.session;
        self.url(&format!(
            "/Videos/{item_id}/stream?static=true&mediaSourceId={media_source_id}&playSessionId={play_session_id}\
             &deviceId={}&api_key={}",
            s.device_id, s.token
        ))
    }

    /// Fait lire au serveur, en avance, les zones du fichier dont mpv aura besoin pour
    /// démarrer : le début (en-tête), la fin (index des MKV) et la position de reprise.
    /// La première lecture d'un fichier sur le disque du serveur prend 5 à 6 s (mesuré) ;
    /// une fois ces zones lues, mpv démarre en 0,1 à 0,4 s. Les trois zones sont demandées
    /// en même temps. Bloquant : à appeler en fond.
    pub fn warm_up(&self, item: &Item, at: f64) {
        let Some(src) = item.media_sources.first() else { return };
        let Some(size) = src.size.filter(|s| *s > 0) else { return };
        let dur = item.runtime_secs().unwrap_or(0.);
        let pos = if dur > 0. { (size as f64 * (at / dur).clamp(0., 1.)) as u64 } else { 0 };
        const M: u64 = 1 << 20;
        // Autour de la reprise : la position dans le fichier est estimée au débit moyen,
        // mais le débit varie le long du film ; marge d'environ ±40 s de vidéo.
        let per_sec = if dur > 0. { (size as f64 / dur) as u64 } else { M };
        let margin = (per_sec * 40).clamp(8 * M, 48 * M);
        let zones = [
            (0, (4 * M).min(size - 1)),
            (size.saturating_sub(16 * M), size - 1),
            (pos.saturating_sub(margin), (pos + margin).min(size - 1)),
        ];
        let url = self.url(&format!("/Videos/{}/stream?static=true&mediaSourceId={}", item.id, src.id));
        let auth = self.auth_header();
        std::thread::scope(|s| {
            for (a, b) in zones {
                let (url, auth) = (&url, &auth);
                s.spawn(move || {
                    let req =
                        self.0.agent.get(url).header("Authorization", auth).header("Range", format!("bytes={a}-{b}"));
                    if let Ok(mut resp) = req.call() {
                        let mut reader = resp.body_mut().with_config().limit(128 << 20).reader();
                        let _ = std::io::copy(&mut reader, &mut std::io::sink());
                    }
                });
            }
        });
    }

    /// URL complète (pour mpv) d'un chemin du serveur, avec le jeton s'il n'y est pas déjà.
    pub fn absolute_url(&self, path: &str) -> String {
        let lower = path.to_ascii_lowercase();
        if lower.contains("apikey=") || lower.contains("api_key=") {
            return self.url(path);
        }
        let sep = if path.contains('?') { '&' } else { '?' };
        format!("{}{sep}api_key={}", self.url(path), self.0.session.token)
    }

    /// Demande au serveur un flux transcodé (HLS, H.264, SDR) limité à `quality`, à partir
    /// de `start` secondes. Les sous-titres texte sont livrés en fichiers séparés. Un film HDR
    /// est converti en SDR par le serveur (« tone mapping », à activer dans Jellyfin) ; la
    /// qualité originale, elle, garde le HDR (converti par mpv à l'affichage).
    pub fn transcode_info(
        &self,
        item_id: &str,
        media_source_id: &str,
        quality: Quality,
        start: f64,
        audio: Option<i32>,
    ) -> Result<(MediaSource, String)> {
        let subtitle_profiles: Vec<_> = ["srt", "subrip", "ass", "ssa", "vtt"]
            .iter()
            .map(|f| json!({ "Format": f, "Method": "External" }))
            .collect();
        let height = quality.height.to_string();
        let width = quality.width.to_string();
        let mut body = json!({
            "UserId": self.user(),
            "MediaSourceId": media_source_id,
            "MaxStreamingBitrate": quality.bitrate,
            "StartTimeTicks": (start * TICKS_PER_SEC) as i64,
            "EnableDirectPlay": false,
            "EnableDirectStream": false,
            "EnableTranscoding": true,
            "AllowVideoStreamCopy": false,
            "AllowAudioStreamCopy": true,
            "DeviceProfile": {
                "MaxStreamingBitrate": quality.bitrate,
                "DirectPlayProfiles": [],
                "TranscodingProfiles": [{
                    "Container": "ts", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac,mp3,ac3,eac3",
                    "Protocol": "hls", "Context": "Streaming", "MaxAudioChannels": "6",
                    "BreakOnNonKeyFrames": true, "MinSegments": 1
                }],
                "CodecProfiles": [{
                    "Type": "Video", "Codec": "h264",
                    "Conditions": [
                        { "Condition": "LessThanEqual", "Property": "Height", "Value": height, "IsRequired": false },
                        { "Condition": "LessThanEqual", "Property": "Width", "Value": width, "IsRequired": false },
                        // flux transcodé toujours en SDR : le serveur convertit le HDR (tone mapping)
                        { "Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR", "IsRequired": false }
                    ]
                }],
                "SubtitleProfiles": subtitle_profiles,
            },
        });
        if let Some(a) = audio {
            body["AudioStreamIndex"] = json!(a);
        }
        let path = format!("/Items/{item_id}/PlaybackInfo?userId={}", self.user());
        let info: PlaybackInfo = self.post_json(&path, &body)?;
        let source = info.media_sources.into_iter().next().ok_or("aucune source")?;
        if source.transcoding_url.is_none() {
            return Err("le serveur refuse de transcoder ce fichier".into());
        }
        Ok((source, info.play_session_id.unwrap_or_default()))
    }

    /// Arrête le transcodage en cours sur le serveur (libère le processeur du serveur).
    pub fn stop_transcoding(&self, play_session_id: &str) {
        let path =
            format!("/Videos/ActiveEncodings?deviceId={}&playSessionId={play_session_id}", self.0.session.device_id);
        let _ = self.0.agent.delete(self.url(&path)).header("Authorization", self.auth_header()).call();
    }

    pub fn report_start(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing", Some(&serde_json::to_value(r).unwrap()))
    }
    pub fn report_progress(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing/Progress", Some(&serde_json::to_value(r).unwrap()))
    }
    pub fn report_stopped(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing/Stopped", Some(&serde_json::to_value(r).unwrap()))
    }

    pub fn new_play_session_id() -> String {
        random_id()
    }
}

// ------------------------------------------------------------ préférence de qualité

fn quality_file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("jellyfin-quality.txt"))
}

/// Qualité choisie la dernière fois (`None` : originale).
pub fn load_quality() -> Option<Quality> {
    let text = std::fs::read_to_string(quality_file()?).ok()?;
    let (size, bitrate) = text.trim().split_once('@')?;
    let (w, h) = size.split_once('x')?;
    Some(Quality { width: w.parse().ok()?, height: h.parse().ok()?, bitrate: bitrate.parse().ok()? })
}

pub fn save_quality(q: Option<Quality>) {
    let Some(f) = quality_file() else { return };
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let text = q.map(|q| format!("{}x{}@{}", q.width, q.height, q.bitrate)).unwrap_or_default();
    let _ = std::fs::write(f, text);
}
