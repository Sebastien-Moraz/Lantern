//! Previews shown when hovering the seek bar (Jellyfin's "trickplay").
//!
//! The server provides JPEG sheets of 10 × 10 thumbnails (320 × 180 px, one every
//! 10 s). Once decoded, a sheet weighs 23 MB: so we only keep in memory the
//! JPEGs (≈ 300 kB each, all downloaded when playback starts), the last decoded
//! sheet, and a small cache of cropped thumbnails ready for GPUI.
//!
//! One thread per playback: it handles the last requested thumbnail (while the
//! bar is being hovered, intermediate requests are skipped) and stops with `Trickplay`.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use gpui::RenderImage;
use image::RgbaImage;

use crate::jellyfin::{Client, TrickplayInfo};

/// Cropped thumbnails kept (230 kB each at 320 × 180).
const THUMB_CACHE: usize = 64;

#[derive(Default)]
struct Cache {
    thumbs: HashMap<u32, Arc<RenderImage>>,
    order: VecDeque<u32>,
    /// Thumbnails evicted from the cache, to be released on the GPUI side (`cx.drop_image`).
    evicted: Vec<Arc<RenderImage>>,
    /// Last requested thumbnail (the thread only handles that one).
    wanted: Option<u32>,
}

pub(super) struct Trickplay {
    pub(super) info: TrickplayInfo,
    cache: Arc<Mutex<Cache>>,
    /// Wakes the thread; closing it (by dropping `Trickplay`) stops the thread.
    wake: Sender<()>,
}

impl Trickplay {
    /// `on_ready` is called from the thread when a thumbnail is ready.
    pub(super) fn new(
        client: Client,
        item_id: String,
        source_id: String,
        info: TrickplayInfo,
        on_ready: impl Fn() + Send + 'static,
    ) -> Self {
        let cache = Arc::new(Mutex::new(Cache::default()));
        let (wake, rx) = channel();
        let c = cache.clone();
        let _ = std::thread::Builder::new()
            .name("trickplay".into())
            .spawn(move || worker(client, item_id, source_id, info, c, rx, on_ready));
        Self { info, cache, wake }
    }

    /// Index of the thumbnail showing the time `secs`.
    fn index_at(&self, secs: f64) -> u32 {
        let i = (secs * 1000. / self.info.interval.max(1) as f64).floor().max(0.) as u32;
        i.min(self.info.thumbnail_count.saturating_sub(1))
    }

    /// Thumbnail for the time `secs` if it is ready; otherwise requests it and returns the
    /// closest one already ready (the preview does not flicker while hovering).
    pub(super) fn thumb(&self, secs: f64) -> Option<Arc<RenderImage>> {
        let index = self.index_at(secs);
        let mut c = self.cache.lock().unwrap();
        if let Some(t) = c.thumbs.get(&index).cloned() {
            if let Some(p) = c.order.iter().position(|i| *i == index) {
                c.order.remove(p);
                c.order.push_back(index);
            }
            return Some(t);
        }
        if c.wanted != Some(index) {
            c.wanted = Some(index);
            let _ = self.wake.send(());
        }
        c.thumbs.iter().min_by_key(|(i, _)| i.abs_diff(index)).map(|(_, t)| t.clone())
    }

    pub(super) fn take_evicted(&self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.cache.lock().unwrap().evicted)
    }

    /// All the thumbnails still in memory (to be released when playback ends).
    pub(super) fn take_all(&self) -> Vec<Arc<RenderImage>> {
        let mut c = self.cache.lock().unwrap();
        c.order.clear();
        let mut v: Vec<_> = c.thumbs.drain().map(|(_, t)| t).collect();
        v.append(&mut c.evicted);
        v
    }
}

fn worker(
    client: Client,
    item_id: String,
    source_id: String,
    info: TrickplayInfo,
    cache: Arc<Mutex<Cache>>,
    wake: Receiver<()>,
    on_ready: impl Fn(),
) {
    let per_sheet = (info.tile_width * info.tile_height).max(1);
    let sheet_count = info.thumbnail_count.div_ceil(per_sheet);
    let mut sheets: HashMap<u32, Vec<u8>> = HashMap::new();
    let mut decoded: Option<(u32, RgbaImage)> = None;
    let fetch = |n: u32| client.trickplay_sheet(&item_id, &source_id, info.width, n).ok();

    loop {
        // is a thumbnail requested?
        let wanted = cache.lock().unwrap().wanted;
        let Some(index) = wanted else {
            // nothing to do: make progress on downloading the sheets, otherwise wait
            if let Some(n) = (0..sheet_count).find(|n| !sheets.contains_key(n)) {
                match fetch(n) {
                    Some(b) => {
                        sheets.insert(n, b);
                    }
                    None => return, // server unreachable: no previews
                }
                if wake.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected) {
                    return;
                }
                continue;
            }
            if wake.recv().is_err() {
                return; // playback ended
            }
            continue;
        };

        let sheet = index / per_sheet;
        if let std::collections::hash_map::Entry::Vacant(e) = sheets.entry(sheet) {
            match fetch(sheet) {
                Some(b) => {
                    e.insert(b);
                }
                None => {
                    cache.lock().unwrap().wanted = None;
                    continue;
                }
            }
        }
        if decoded.as_ref().is_none_or(|(n, _)| *n != sheet) {
            decoded = image::load_from_memory(&sheets[&sheet]).ok().map(|i| (sheet, i.to_rgba8()));
        }
        let thumb = decoded.as_ref().and_then(|(_, img)| crop(img, &info, index % per_sheet));

        let mut c = cache.lock().unwrap();
        if c.wanted == Some(index) {
            c.wanted = None;
        }
        if let Some(t) = thumb {
            c.thumbs.insert(index, Arc::new(t));
            c.order.push_back(index);
            while c.order.len() > THUMB_CACHE {
                let old = c.order.pop_front().unwrap();
                if let Some(t) = c.thumbs.remove(&old) {
                    c.evicted.push(t);
                }
            }
        }
        drop(c);
        on_ready();
    }
}

/// Crops thumbnail number `pos` out of a decoded sheet → GPUI image (BGRA).
fn crop(sheet: &RgbaImage, info: &TrickplayInfo, pos: u32) -> Option<RenderImage> {
    let (x, y) = ((pos % info.tile_width) * info.width, (pos / info.tile_width) * info.height);
    // the last sheet may be smaller; the actual image takes precedence over the metadata
    let w = info.width.min(sheet.width().checked_sub(x)?);
    let h = info.height.min(sheet.height().checked_sub(y)?);
    if w == 0 || h == 0 {
        return None;
    }
    let mut out = image::imageops::crop_imm(sheet, x, y, w, h).to_image();
    for px in out.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    Some(RenderImage::new(smallvec::smallvec![image::Frame::new(out)]))
}
