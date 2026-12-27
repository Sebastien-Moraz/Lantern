//! Poster loading: background download (12 threads), disk cache of the JPEG files
//! (`~/.cache/lantern/images`) and a bounded in-memory cache of the decoded images.
//!
//! Loading order: the displayed screen first, top to bottom (the order of the requests
//! within one render, see `begin_pass`), then the images prefetched around it
//! (`prefetch`), then what is left of previous screens (the user has scrolled since).
//!
//! While waiting for an image, the interface shows its blurred preview (`placeholder`).
//!
//! Disk cache: at most `DISK_MAX` bytes; beyond that, the least recently displayed
//! images are deleted, as well as those not displayed for `DISK_MAX_AGE`.
//! Cleanup runs at launch, then after every `DISK_PRUNE_EVERY` downloads.
//!
//! Images evicted from the memory cache must be released by the interface
//! (`cx.drop_image`): see `take_evicted`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};

use gpui::RenderImage;

use super::Client;

/// Maximum memory for decoded images: each one is kept in RAM *and* as a GPU texture.
/// A 200 px wide poster weighs ≈ 0.25 MB, a 1920 px backdrop ≈ 8 MB; so we count
/// in bytes. 96 MB cover several screens of grid; beyond that, the least recently
/// displayed images are read again from the disk cache.
const CAPACITY_BYTES: usize = 96 << 20;
/// A failed image is requested again after this delay (transient network error).
const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(60);
/// Downloads mostly wait for the server (which resizes each image on its first
/// request): many threads, almost always asleep.
const WORKERS: usize = 12;
/// Size (long side) of the decoded blurred previews: the GPU stretches them while smoothing them.
const PLACEHOLDER_SIZE: u32 = 24;
/// Beyond this, blurred previews are released on page change.
const PLACEHOLDER_MAX: usize = 600;
const DISK_MAX: u64 = 300 << 20;
const DISK_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(60 * 24 * 3600);
const DISK_PRUNE_EVERY: u32 = 200;

enum Entry {
    Loading,
    Ready {
        image: Arc<RenderImage>,
        /// Decoded size (bytes).
        bytes: usize,
        /// Value of `State::clock` at the last display.
        used: u64,
        /// Its blurred preview was on screen when it arrived: it fades in.
        awaited: bool,
        /// First display (start of the fade).
        shown: Option<std::time::Instant>,
    },
    Failed(std::time::Instant),
}

#[derive(Default)]
struct State {
    entries: HashMap<String, Entry>,
    /// Usage counter (timestamp of ready images, to evict the oldest ones).
    clock: u64,
    /// Total of ready images, in bytes.
    bytes: usize,
    /// URLs to download → priority (highest first): render of the request and
    /// visibility in the high bits, rank within that render (inverted) in the low bits.
    queue: HashMap<String, u64>,
    /// Number of the current render and rank of the next request within that render.
    pass: u64,
    rank: u64,
    /// Images requested by the screen while they were not ready (blurred preview shown).
    awaited: std::collections::HashSet<String>,
    /// Decoded blurred previews, by size (the same BlurHash may be shown as a poster and as a
    /// thumbnail), then by BlurHash.
    placeholders: HashMap<(u32, u32), HashMap<String, Arc<RenderImage>>>,
    evicted: Vec<Arc<RenderImage>>,
    /// Downloads since the last disk cache cleanup.
    downloads: u32,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    client: Mutex<Option<Client>>,
    on_ready: Box<dyn Fn() + Send + Sync>,
}

impl State {
    /// Priority of a request made now: the displayed screen (`visible`) comes before
    /// the prefetches of the same render, themselves before anything from a previous
    /// render; within one render, the first one requested (top left) first.
    fn priority(&mut self, visible: bool) -> u64 {
        self.rank += 1;
        ((self.pass * 2 + visible as u64) << 24) | (0xFF_FFFF - self.rank.min(0xFF_FFFF))
    }

    /// Queues `url` (or raises its priority). Returns `true` if a thread must be woken up.
    fn request(&mut self, url: &str, visible: bool) -> bool {
        let priority = self.priority(visible);
        match self.entries.get(url) {
            Some(Entry::Loading) => {
                // already queued (otherwise being downloaded): only the priority
                if let Some(p) = self.queue.get_mut(url) {
                    *p = (*p).max(priority);
                }
                false
            }
            Some(Entry::Ready { .. }) => false,
            Some(Entry::Failed(at)) if at.elapsed() < RETRY_AFTER => false,
            _ => {
                self.entries.insert(url.to_string(), Entry::Loading);
                self.queue.insert(url.to_string(), priority);
                true
            }
        }
    }

    /// Gives all the blurred previews up.
    fn drop_placeholders(&mut self) {
        let old = std::mem::take(&mut self.placeholders);
        self.evicted.extend(old.into_values().flat_map(HashMap::into_values));
    }

    /// Forgets every image, those being downloaded included.
    fn clear(&mut self) {
        for (_, entry) in self.entries.drain() {
            if let Entry::Ready { image, .. } = entry {
                self.evicted.push(image);
            }
        }
        self.bytes = 0;
        self.queue.clear();
        self.awaited.clear();
        self.drop_placeholders();
    }

    /// Evicts the least recently displayed images while the cache exceeds its
    /// capacity (never the one stamped `keep`, which has just arrived).
    fn evict(&mut self, keep: u64) {
        if self.bytes <= CAPACITY_BYTES {
            return;
        }
        let mut ready: Vec<(u64, String)> = self
            .entries
            .iter()
            .filter_map(|(url, e)| match e {
                Entry::Ready { used, .. } if *used != keep => Some((*used, url.clone())),
                _ => None,
            })
            .collect();
        ready.sort_unstable();
        for (_, url) in ready {
            // we go back down to 90%: not a full sort for every new image
            if self.bytes <= CAPACITY_BYTES / 10 * 9 {
                break;
            }
            if let Some(Entry::Ready { image, bytes, .. }) = self.entries.remove(&url) {
                self.bytes -= bytes;
                self.evicted.push(image);
            }
        }
    }
}

#[derive(Clone)]
pub struct ImageCache(Arc<Shared>);

impl ImageCache {
    /// `on_ready` is called (from a background thread) when an image is ready.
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

    /// The image if it is ready; otherwise starts loading it and returns `None`.
    /// Along with it, the time elapsed since it was first displayed if it replaces a blurred
    /// preview that was on screen (`None` otherwise: no fade to do).
    pub fn get(&self, url: &str) -> Option<(Arc<RenderImage>, Option<std::time::Duration>)> {
        let mut st = self.0.state.lock().unwrap();
        st.clock += 1;
        let now = st.clock;
        match st.entries.get_mut(url) {
            Some(Entry::Ready { image, used, awaited, shown, .. }) => {
                *used = now;
                let age = awaited.then(|| shown.get_or_insert_with(std::time::Instant::now).elapsed());
                Some((image.clone(), age))
            }
            _ => {
                if !st.awaited.contains(url) {
                    st.awaited.insert(url.to_string());
                }
                if st.request(url, true) {
                    drop(st);
                    self.0.wake.notify_one();
                }
                None
            }
        }
    }

    /// The last load of this image failed (it will be retried later).
    pub fn failed(&self, url: &str) -> bool {
        matches!(self.0.state.lock().unwrap().entries.get(url), Some(Entry::Failed(_)))
    }

    /// Start of an interface render: images requested from now on
    /// come before those of previous renders.
    pub fn begin_pass(&self) {
        let mut st = self.0.state.lock().unwrap();
        st.pass += 1;
        st.rank = 0;
    }

    /// Loads `url` ahead of time (soon on screen), after everything already displayed.
    pub fn prefetch(&self, url: &str) {
        if self.0.state.lock().unwrap().request(url, false) {
            self.0.wake.notify_one();
        }
    }

    /// Blurred preview of an image (see `blurhash`), with the same proportions as `aspect`
    /// (width / height). Decoded once, then kept.
    pub fn placeholder(&self, hash: &str, aspect: f32) -> Option<Arc<RenderImage>> {
        let size @ (w, h) = placeholder_size(aspect);
        if let Some(p) = self.0.state.lock().unwrap().placeholders.get(&size).and_then(|p| p.get(hash)) {
            return Some(p.clone());
        }
        let image = Arc::new(super::blurhash::decode(hash, w, h)?);
        // (locked only now: the threads loading the images do not wait for the decoding)
        let mut st = self.0.state.lock().unwrap();
        let old = st.placeholders.entry(size).or_default().insert(hash.to_string(), image.clone());
        st.evicted.extend(old);
        Some(image)
    }

    /// Images removed from the cache, to release with `cx.drop_image`.
    pub fn take_evicted(&self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.0.state.lock().unwrap().evicted)
    }

    /// Empties the memory cache (another account): the images still have to be released by the
    /// interface, which is told so.
    pub fn clear_memory(&self) {
        self.0.state.lock().unwrap().clear();
        (self.0.on_ready)();
    }

    /// Empties the disk cache (logout: the images belong to the previous account).
    pub fn clear_disk(&self) {
        if let Some(d) = cache_dir() {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// Forgets the pending requests (page change).
    pub fn cancel_pending(&self) {
        let mut st = self.0.state.lock().unwrap();
        for (url, _) in std::mem::take(&mut st.queue) {
            st.entries.remove(&url);
        }
        st.awaited.clear();
        // blurred previews of the pages left behind do not pile up endlessly
        if st.placeholders.values().map(HashMap::len).sum::<usize>() > PLACEHOLDER_MAX {
            st.drop_placeholders();
            drop(st);
            // (nothing else would tell the interface to release them)
            (self.0.on_ready)();
        }
    }
}

/// Decoded size of the blurred preview of a frame of these proportions (width / height).
fn placeholder_size(aspect: f32) -> (u32, u32) {
    if aspect >= 1. {
        (PLACEHOLDER_SIZE, (PLACEHOLDER_SIZE as f32 / aspect).round().max(1.) as u32)
    } else {
        ((PLACEHOLDER_SIZE as f32 * aspect).round().max(1.) as u32, PLACEHOLDER_SIZE)
    }
}

/// End of an image's address asking for it cut to a square (round portraits): GPUI draws an
/// image that covers its frame past the edges of that frame, which then cannot be a circle.
pub const SQUARE: &str = "#square";

/// Start of the address of an image already on this computer (posters of the downloads).
pub const LOCAL: &str = "file://";

fn worker(shared: Arc<Shared>) {
    loop {
        let url = {
            let mut st = shared.state.lock().unwrap();
            loop {
                // the highest-priority request (the queue stays short: a few screens)
                let best = st.queue.iter().max_by_key(|(_, p)| **p).map(|(u, _)| u.clone());
                if let Some(u) = best {
                    st.queue.remove(&u);
                    break u;
                }
                st = shared.wake.wait(st).unwrap();
            }
        };
        // PLAYER_IMAGE_DELAY=<ms> (diagnostic): delays each image, to see the blurred previews
        static DELAY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        let delay =
            *DELAY.get_or_init(|| std::env::var("PLAYER_IMAGE_DELAY").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
        let mut client = shared.client.lock().unwrap().clone();
        // avatars are public: the saved accounts show theirs while signed out
        if client.is_none() && is_avatar(&url) {
            // (always the same one: its connections are reused)
            static SIGNED_OUT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
            client = Some(SIGNED_OUT.get_or_init(|| Client::new(Default::default())).clone());
        }
        let image = if let Some(path) = url.strip_prefix(LOCAL) {
            std::fs::read(path).ok().and_then(|bytes| decode(&bytes, false))
        } else {
            client.and_then(|c| {
                let (address, square) = match url.strip_suffix(SQUARE) {
                    Some(address) => (address, true),
                    None => (url.as_str(), false),
                };
                decode(&fetch(&c, &url, address, &shared)?, square)
            })
        };
        let size = image.as_ref().map_or(0, |i| i.size(0).width.0 as usize * i.size(0).height.0 as usize * 4);
        let mut st = shared.state.lock().unwrap();
        // the request may have been cancelled in the meantime
        if !matches!(st.entries.get(&url), Some(Entry::Loading)) {
            continue;
        }
        match image {
            Some(img) => {
                st.clock += 1;
                let used = st.clock;
                let awaited = st.awaited.remove(&url);
                st.entries.insert(url, Entry::Ready { image: Arc::new(img), bytes: size, used, awaited, shown: None });
                st.bytes += size;
                st.evict(used);
            }
            None => {
                st.entries.insert(url, Entry::Failed(std::time::Instant::now()));
            }
        }
        drop(st);
        (shared.on_ready)();
    }
}

/// Is it the address of a user's avatar (see `Session::user_image_url`)?
fn is_avatar(url: &str) -> bool {
    url.contains("/Users/") && url.contains("/Images/")
}

fn cache_dir() -> Option<PathBuf> {
    Some(crate::paths::cache_dir()?.join("images"))
}

/// Stable file name for a URL (64-bit FNV-1a).
fn cache_name(url: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in url.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}.jpg")
}

/// From the disk cache, otherwise the server (then cached). `request`: what was asked for.
fn fetch(client: &Client, request: &str, url: &str, shared: &Shared) -> Option<Vec<u8>> {
    // an avatar without a tag may change behind the same address: not kept on disk
    let keep = !is_avatar(url) || url.contains("&tag=");
    let path = cache_dir().filter(|_| keep).map(|d| d.join(cache_name(url)));
    if let Some(p) = &path
        && let Ok(bytes) = std::fs::read(p)
    {
        // modification date = last display (for the cleanup)
        if let Ok(f) = std::fs::File::options().write(true).open(p) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Some(bytes);
    }
    let bytes = client.get_bytes(url).ok()?;
    // (not if everything was forgotten meanwhile: the image is that of an account left)
    let wanted = matches!(shared.state.lock().unwrap().entries.get(request), Some(Entry::Loading));
    if let Some(p) = path.filter(|_| wanted) {
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        // put in its place once whole: half an image would stay broken for good
        static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let part = p.with_extension(format!("{}-{n}.part", std::process::id()));
        if std::fs::write(&part, &bytes).and_then(|_| std::fs::rename(&part, &p)).is_err() {
            let _ = std::fs::remove_file(&part);
        }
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

/// Disk cache cleanup: deletes images that are too old, then the least recently
/// displayed ones while the total exceeds `DISK_MAX` (we go back down to 80%).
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
    files.sort_by_key(|f| f.0); // oldest first
    for (_, len, path) in files {
        if total <= DISK_MAX / 10 * 8 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

/// Largest square of a `w` × `h` image: x, y, side. Centred across; near the top of a tall
/// image, where the face of a portrait is.
fn square_of(w: u32, h: u32) -> (u32, u32, u32) {
    let side = w.min(h);
    ((w - side) / 2, (h - side) / 5, side)
}

/// JPEG/PNG/WebP → GPUI image (BGRA), cut to a square if asked.
fn decode(bytes: &[u8], square: bool) -> Option<RenderImage> {
    let mut rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    if square {
        let (x, y, side) = square_of(rgba.width(), rgba.height());
        rgba = image::imageops::crop_imm(&rgba, x, y, side, side).to_image();
    }
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(RenderImage::new(smallvec::smallvec![image::Frame::new(rgba)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> RenderImage {
        RenderImage::new(smallvec::smallvec![image::Frame::new(image::RgbaImage::new(1, 1))])
    }

    #[test]
    fn everything_forgotten_is_handed_over_for_release() {
        let mut st = State::default();
        let ready = Entry::Ready { image: Arc::new(picture()), bytes: 4, used: 1, awaited: false, shown: None };
        st.entries.insert("ready".into(), ready);
        st.bytes = 4;
        assert!(st.request("asked", true));
        // the same preview in two shapes
        for aspect in [2. / 3., 16. / 9.] {
            st.placeholders.entry(placeholder_size(aspect)).or_default().insert("hash".into(), Arc::new(picture()));
        }
        assert_eq!(st.placeholders.len(), 2);
        st.clear();
        assert_eq!((st.evicted.len(), st.bytes), (3, 0));
        assert!(st.entries.is_empty() && st.queue.is_empty() && st.placeholders.is_empty());
    }

    #[test]
    fn a_portrait_is_cut_to_a_square_inside_the_image() {
        assert_eq!(square_of(200, 300), (0, 20, 200));
        assert_eq!(square_of(300, 200), (50, 0, 200));
        assert_eq!(square_of(1, 1), (0, 0, 1));
    }
}
