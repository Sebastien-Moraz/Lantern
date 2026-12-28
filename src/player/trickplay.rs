//! Previews shown when hovering the seek bar (Jellyfin's "trickplay").
//!
//! The server provides JPEG sheets of 10 × 10 thumbnails (320 × 180 px, one every
//! 10 s). Once decoded, a sheet weighs 23 MB: so we only keep in memory the
//! JPEGs (≈ 300 kB each, all downloaded when playback starts), the last decoded
//! sheet, and a small cache of cropped thumbnails ready for GPUI.
//!
//! One thread per playback: it handles the last requested thumbnail (while the
//! bar is being hovered, intermediate requests are skipped) and stops with `Trickplay`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::RenderImage;
use image::RgbaImage;

use crate::jellyfin::{Client, TrickplayInfo};

/// Cropped thumbnails kept (230 kB each at 320 × 180).
const THUMB_CACHE: usize = 64;

/// Times a sheet is asked for ahead of time before it is left aside.
const TRIES: u32 = 3;
/// While hovering, a sheet that has just failed is not asked for again right away.
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// Sheets downloaded, and those that could not be.
#[derive(Default)]
struct Sheets {
    jpegs: HashMap<u32, Vec<u8>>,
    /// Failed downloads: how many, and the last one.
    failed: HashMap<u32, (u32, Instant)>,
    /// Received, but not images that can be read: no use asking again.
    unreadable: HashSet<u32>,
}

impl Sheets {
    /// Sheet to download ahead of time: those that failed come after the others.
    fn next_missing(&self, count: u32) -> Option<u32> {
        let tries = |n: &u32| self.failed.get(n).map_or(0, |f| f.0);
        (0..count)
            .filter(|n| !self.jpegs.contains_key(n) && !self.unreadable.contains(n) && tries(n) < TRIES)
            .min_by_key(tries)
    }

    /// May this one, shown now, be downloaded?
    fn may_fetch(&self, n: u32, now: Instant) -> bool {
        !self.unreadable.contains(&n)
            && self.failed.get(&n).is_none_or(|(_, at)| now.saturating_duration_since(*at) >= RETRY_AFTER)
    }

    fn received(&mut self, n: u32, jpeg: Option<Vec<u8>>, now: Instant) {
        match jpeg {
            Some(b) => {
                self.failed.remove(&n);
                self.jpegs.insert(n, b);
            }
            None => {
                let tries = self.failed.get(&n).map_or(0, |f| f.0);
                self.failed.insert(n, (tries + 1, now));
            }
        }
    }

    fn set_unreadable(&mut self, n: u32) {
        self.jpegs.remove(&n);
        self.unreadable.insert(n);
    }
}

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
    // (`trickplay_for` already leaves such previews aside)
    let Some(per_sheet) = info.per_sheet() else { return };
    let sheet_count = info.thumbnail_count.div_ceil(per_sheet);
    let mut sheets = Sheets::default();
    let mut decoded: Option<(u32, RgbaImage)> = None;
    let fetch = |n: u32| client.trickplay_sheet(&item_id, &source_id, info.width, n).ok();

    loop {
        // is a thumbnail requested?
        let wanted = cache.lock().unwrap().wanted;
        let Some(index) = wanted else {
            // nothing to do: make progress on downloading the sheets, otherwise wait
            if let Some(n) = sheets.next_missing(sheet_count) {
                let jpeg = fetch(n);
                sheets.received(n, jpeg, Instant::now());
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
        if !sheets.jpegs.contains_key(&sheet) && sheets.may_fetch(sheet, Instant::now()) {
            let jpeg = fetch(sheet);
            sheets.received(sheet, jpeg, Instant::now());
        }
        if decoded.as_ref().is_none_or(|(n, _)| *n != sheet) {
            decoded = None;
            if let Some(jpeg) = sheets.jpegs.get(&sheet) {
                decoded = image::load_from_memory(jpeg).ok().map(|i| (sheet, i.to_rgba8()));
                if decoded.is_none() {
                    sheets.set_unreadable(sheet);
                }
            }
        }
        let thumb = decoded.as_ref().and_then(|(_, img)| crop(img, &info, index % per_sheet));

        let mut c = cache.lock().unwrap();
        if c.wanted == Some(index) {
            c.wanted = None;
        }
        // (without a thumbnail, no redraw: it would ask for the same one again, endlessly)
        let Some(t) = thumb else { continue };
        c.thumbs.insert(index, Arc::new(t));
        c.order.push_back(index);
        while c.order.len() > THUMB_CACHE {
            let old = c.order.pop_front().unwrap();
            if let Some(t) = c.thumbs.remove(&old) {
                c.evicted.push(t);
            }
        }
        drop(c);
        on_ready();
    }
}

/// Crops thumbnail number `pos` out of a decoded sheet → GPUI image (BGRA).
fn crop(sheet: &RgbaImage, info: &TrickplayInfo, pos: u32) -> Option<RenderImage> {
    let x = pos.checked_rem(info.tile_width)?.checked_mul(info.width)?;
    let y = pos.checked_div(info.tile_width)?.checked_mul(info.height)?;
    // the last sheet may be smaller; the actual image takes precedence over the metadata
    let w = info.width.min(sheet.width().checked_sub(x)?);
    let h = info.height.min(sheet.height().checked_sub(y)?);
    if w == 0 || h == 0 {
        return None;
    }
    let mut out = image::imageops::crop_imm(sheet, x, y, w, h).to_image();
    for px in out.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(RenderImage::new(smallvec::smallvec![image::Frame::new(out)]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_sheet_is_tried_again_after_the_others_then_left_aside() {
        let now = Instant::now();
        let mut s = Sheets::default();
        s.received(0, None, now);
        assert_eq!(s.next_missing(3), Some(1));
        s.received(1, Some(vec![1]), now);
        s.received(2, Some(vec![2]), now);
        assert_eq!(s.next_missing(3), Some(0));
        s.received(0, None, now);
        s.received(0, None, now);
        assert_eq!(s.next_missing(3), None);
        // shown again later: one more try
        assert!(!s.may_fetch(0, now));
        assert!(s.may_fetch(0, now + RETRY_AFTER));
    }

    #[test]
    fn impossible_sizes_give_no_thumbnail() {
        let sheet = RgbaImage::new(4, 4);
        let info =
            TrickplayInfo { width: 2, height: 2, tile_width: 2, tile_height: 2, thumbnail_count: 4, interval: 1 };
        assert!(crop(&sheet, &info, 3).is_some());
        assert!(crop(&sheet, &TrickplayInfo { tile_width: 0, ..info }, 3).is_none());
        assert!(crop(&sheet, &TrickplayInfo { width: u32::MAX, ..info }, 3).is_none());
        assert!(crop(&sheet, &TrickplayInfo { tile_width: 1, height: u32::MAX, ..info }, 3).is_none());
    }

    #[test]
    fn an_unreadable_sheet_is_never_asked_for_again() {
        let now = Instant::now();
        let mut s = Sheets::default();
        s.received(0, Some(vec![0]), now);
        s.set_unreadable(0);
        assert_eq!(s.next_missing(1), None);
        assert!(!s.may_fetch(0, now + RETRY_AFTER));
        assert!(s.jpegs.is_empty());
    }
}
