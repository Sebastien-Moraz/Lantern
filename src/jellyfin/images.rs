//! Chargement des affiches : téléchargement en fond (4 threads, la demande la plus
//! récente d'abord : utile quand on fait défiler), cache disque des fichiers JPEG
//! (`~/.cache/gpui-player/images`) et cache mémoire limité des images décodées.
//!
//! Cache disque : au plus `DISK_MAX` octets ; au-delà, les images les moins récemment
//! affichées sont supprimées, ainsi que celles non affichées depuis `DISK_MAX_AGE`.
//! Le ménage est fait au lancement, puis après chaque `DISK_PRUNE_EVERY` téléchargements.
//!
//! Les images évincées du cache mémoire doivent être libérées par l'interface
//! (`cx.drop_image`) : voir `take_evicted`.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use gpui::RenderImage;

use super::Client;

/// Mémoire maximale des images décodées (textures GPU) : une affiche de 300 px de large
/// pèse ≈ 0,5 Mo, un grand fond de 1920 px ≈ 8 Mo ; on compte donc en octets.
const CAPACITY_BYTES: usize = 192 << 20;
/// Une image en échec est redemandée après ce délai (erreur réseau passagère).
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(60);
const WORKERS: usize = 4;
const DISK_MAX: u64 = 300 << 20;
const DISK_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 24 * 3600);
const DISK_PRUNE_EVERY: u32 = 200;

enum Entry {
    Loading,
    /// Image et taille décodée (octets).
    Ready(Arc<RenderImage>, usize),
    Failed(std::time::Instant),
}

#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    /// Ordre d'utilisation des images prêtes (la plus ancienne devant).
    lru: VecDeque<String>,
    /// Total des images prêtes, en octets.
    bytes: usize,
    /// URLs à télécharger (pile : la plus récente est traitée d'abord).
    queue: Vec<String>,
    evicted: Vec<Arc<RenderImage>>,
    /// Téléchargements depuis le dernier ménage du cache disque.
    downloads: u32,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    client: Mutex<Option<Client>>,
    on_ready: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub struct ImageCache(Arc<Shared>);

impl ImageCache {
    /// `on_ready` est appelé (depuis un thread de fond) quand une image est prête.
    pub fn new(on_ready: impl Fn() + Send + Sync + 'static) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
            client: Mutex::new(None),
            on_ready: Box::new(on_ready),
        });
        let _ = std::thread::Builder::new().name("images-prune".into()).spawn(prune_disk);
        for i in 0..WORKERS {
            let s = shared.clone();
            let _ = std::thread::Builder::new().name(format!("images-{i}")).spawn(move || worker(s));
        }
        Self(shared)
    }

    pub fn set_client(&self, client: Option<Client>) {
        *self.0.client.lock().unwrap() = client;
    }

    /// L'image si elle est prête ; sinon lance son chargement et renvoie `None`.
    pub fn get(&self, url: &str) -> Option<Arc<RenderImage>> {
        let mut st = self.0.state.lock().unwrap();
        match st.entries.get(url) {
            Some(Entry::Ready(img, _)) => {
                let img = img.clone();
                if let Some(pos) = st.lru.iter().position(|u| u == url) {
                    let u = st.lru.remove(pos).unwrap();
                    st.lru.push_back(u);
                }
                Some(img)
            }
            Some(Entry::Loading) => {
                // remonte la demande en tête de file (elle est de nouveau visible)
                if let Some(pos) = st.queue.iter().position(|u| u == url) {
                    let u = st.queue.remove(pos);
                    st.queue.push(u);
                }
                None
            }
            Some(Entry::Failed(at)) if at.elapsed() < RETRY_AFTER => None,
            _ => {
                st.entries.insert(url.to_string(), Entry::Loading);
                st.queue.push(url.to_string());
                drop(st);
                self.0.wake.notify_one();
                None
            }
        }
    }

    /// Images sorties du cache, à libérer avec `cx.drop_image`.
    pub fn take_evicted(&self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.0.state.lock().unwrap().evicted)
    }

    /// Vide le cache disque (déconnexion : les images appartiennent à l'ancien compte).
    pub fn clear_disk(&self) {
        if let Some(d) = cache_dir() {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// Oublie les demandes en attente (changement de page).
    pub fn cancel_pending(&self) {
        let mut st = self.0.state.lock().unwrap();
        for url in std::mem::take(&mut st.queue) {
            st.entries.remove(&url);
        }
    }
}

fn worker(shared: Arc<Shared>) {
    loop {
        let url = {
            let mut st = shared.state.lock().unwrap();
            loop {
                if let Some(u) = st.queue.pop() {
                    break u;
                }
                st = shared.wake.wait(st).unwrap();
            }
        };
        let client = shared.client.lock().unwrap().clone();
        let image = client.and_then(|c| fetch(&c, &url, &shared)).and_then(|bytes| decode(&bytes));
        let size = image.as_ref().map_or(0, |i| i.size(0).width.0 as usize * i.size(0).height.0 as usize * 4);
        let mut st = shared.state.lock().unwrap();
        // la demande a pu être annulée entre-temps
        if !matches!(st.entries.get(&url), Some(Entry::Loading)) {
            continue;
        }
        match image {
            Some(img) => {
                st.entries.insert(url.clone(), Entry::Ready(Arc::new(img), size));
                st.lru.push_back(url);
                st.bytes += size;
                while st.bytes > CAPACITY_BYTES && st.lru.len() > 1 {
                    let old = st.lru.pop_front().unwrap();
                    if let Some(Entry::Ready(img, n)) = st.entries.remove(&old) {
                        st.bytes -= n;
                        st.evicted.push(img);
                    }
                }
            }
            None => {
                st.entries.insert(url, Entry::Failed(std::time::Instant::now()));
            }
        }
        drop(st);
        (shared.on_ready)();
    }
}

fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
    Some(base.join("gpui-player/images"))
}

/// Nom de fichier stable pour une URL (FNV-1a 64 bits).
fn cache_name(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}.jpg")
}

/// Depuis le cache disque, sinon le serveur (puis mise en cache).
fn fetch(client: &Client, url: &str, shared: &Shared) -> Option<Vec<u8>> {
    let path = cache_dir().map(|d| d.join(cache_name(url)));
    if let Some(p) = &path
        && let Ok(bytes) = std::fs::read(p)
    {
        // date de modification = dernier affichage (pour le ménage)
        if let Ok(f) = std::fs::File::options().write(true).open(p) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Some(bytes);
    }
    let bytes = client.get_bytes(url).ok()?;
    if let Some(p) = &path {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, &bytes);
    }
    let prune = {
        let mut st = shared.state.lock().unwrap();
        st.downloads += 1;
        st.downloads % DISK_PRUNE_EVERY == 0
    };
    if prune {
        prune_disk();
    }
    Some(bytes)
}

/// Ménage du cache disque : supprime les images trop anciennes, puis les moins récemment
/// affichées tant que le total dépasse `DISK_MAX` (on redescend à 80 %).
fn prune_disk() {
    let Some(dir) = cache_dir() else { return };
    let Ok(entries) = std::fs::read_dir(&dir) else { return };
    let now = std::time::SystemTime::now();
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = Vec::new();
    for e in entries.flatten() {
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(now);
        if now.duration_since(modified).unwrap_or_default() > DISK_MAX_AGE {
            let _ = std::fs::remove_file(e.path());
            continue;
        }
        files.push((modified, meta.len(), e.path()));
    }
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= DISK_MAX {
        return;
    }
    files.sort_by_key(|f| f.0); // les plus anciennes d'abord
    for (_, len, path) in files {
        if total <= DISK_MAX / 10 * 8 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// JPEG/PNG/WebP → image GPUI (BGRA).
fn decode(bytes: &[u8]) -> Option<RenderImage> {
    let mut rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(RenderImage::new(smallvec::smallvec![image::Frame::new(rgba)]))
}
