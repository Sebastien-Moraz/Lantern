//! Chargement des affiches : téléchargement en fond (4 threads, la demande la plus
//! récente d'abord : utile quand on fait défiler), cache disque des fichiers JPEG
//! (`~/.cache/gpui-player/images`) et cache mémoire limité des images décodées.
//!
//! Les images évincées du cache mémoire doivent être libérées par l'interface
//! (`cx.drop_image`) : voir `take_evicted`.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use gpui::RenderImage;

use super::Client;

/// Nombre d'images décodées gardées (une affiche de 240×360 ≈ 350 Ko de mémoire GPU).
const CAPACITY: usize = 240;
const WORKERS: usize = 4;

enum Entry {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    /// Ordre d'utilisation des images prêtes (la plus ancienne devant).
    lru: VecDeque<String>,
    /// URLs à télécharger (pile : la plus récente est traitée d'abord).
    queue: Vec<String>,
    evicted: Vec<Arc<RenderImage>>,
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
            Some(Entry::Ready(img)) => {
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
            Some(Entry::Failed) => None,
            None => {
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
        let image = client.and_then(|c| fetch(&c, &url)).and_then(|bytes| decode(&bytes));
        let mut st = shared.state.lock().unwrap();
        // la demande a pu être annulée entre-temps
        if !matches!(st.entries.get(&url), Some(Entry::Loading)) {
            continue;
        }
        match image {
            Some(img) => {
                st.entries.insert(url.clone(), Entry::Ready(Arc::new(img)));
                st.lru.push_back(url);
                while st.lru.len() > CAPACITY {
                    let old = st.lru.pop_front().unwrap();
                    if let Some(Entry::Ready(img)) = st.entries.remove(&old) {
                        st.evicted.push(img);
                    }
                }
            }
            None => {
                st.entries.insert(url, Entry::Failed);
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
fn fetch(client: &Client, url: &str) -> Option<Vec<u8>> {
    let path = cache_dir().map(|d| d.join(cache_name(url)));
    if let Some(p) = &path
        && let Ok(bytes) = std::fs::read(p)
    {
        return Some(bytes);
    }
    let bytes = client.get_bytes(url).ok()?;
    if let Some(p) = &path {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        let _ = std::fs::write(p, &bytes);
    }
    Some(bytes)
}

/// JPEG/PNG/WebP → image GPUI (BGRA).
fn decode(bytes: &[u8]) -> Option<RenderImage> {
    let mut rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(RenderImage::new(smallvec::smallvec![image::Frame::new(rgba)]))
}
