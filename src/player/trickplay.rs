//! Aperçus au survol de la barre de progression (« trickplay » de Jellyfin).
//!
//! Le serveur fournit des planches JPEG de 10 × 10 vignettes (320 × 180 px, une toutes
//! les 10 s). Décodée, une planche pèse 23 Mo : on ne garde donc en mémoire que les
//! JPEG (≈ 300 Ko chacun, tous téléchargés au début de la lecture), la dernière planche
//! décodée, et un petit cache de vignettes découpées prêtes pour GPUI.
//!
//! Un thread par lecture : il traite la dernière vignette demandée (pendant qu'on
//! survole la barre, les demandes intermédiaires sont sautées) et s'arrête avec `Trickplay`.

use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use gpui::RenderImage;
use image::RgbaImage;

use crate::jellyfin::{Client, TrickplayInfo};

/// Vignettes découpées gardées (230 Ko chacune en 320 × 180).
const THUMB_CACHE: usize = 64;

#[derive(Default)]
struct Cache {
    thumbs: HashMap<u32, Arc<RenderImage>>,
    order: VecDeque<u32>,
    /// Vignettes sorties du cache, à libérer côté GPUI (`cx.drop_image`).
    evicted: Vec<Arc<RenderImage>>,
    /// Vignette demandée en dernier (le thread ne traite que celle-là).
    wanted: Option<u32>,
}

pub(super) struct Trickplay {
    pub(super) info: TrickplayInfo,
    cache: Arc<Mutex<Cache>>,
    /// Réveille le thread ; le fermer (en détruisant `Trickplay`) l'arrête.
    wake: Sender<()>,
}

impl Trickplay {
    /// `on_ready` est appelé depuis le thread quand une vignette est prête.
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

    /// Numéro de la vignette montrant l'instant `secs`.
    fn index_at(&self, secs: f64) -> u32 {
        let i = (secs * 1000. / self.info.interval.max(1) as f64).floor().max(0.) as u32;
        i.min(self.info.thumbnail_count.saturating_sub(1))
    }

    /// Vignette de l'instant `secs` si elle est prête ; sinon la demande et renvoie la
    /// plus proche déjà prête (l'aperçu ne clignote pas pendant le survol).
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

    /// Toutes les vignettes encore en mémoire (à libérer à la fin de la lecture).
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
        // une vignette est-elle demandée ?
        let wanted = cache.lock().unwrap().wanted;
        let Some(index) = wanted else {
            // rien à faire : on avance le téléchargement des planches, sinon on attend
            if let Some(n) = (0..sheet_count).find(|n| !sheets.contains_key(n)) {
                match fetch(n) {
                    Some(b) => {
                        sheets.insert(n, b);
                    }
                    None => return, // serveur injoignable : pas d'aperçus
                }
                if wake.try_recv() == Err(std::sync::mpsc::TryRecvError::Disconnected) {
                    return;
                }
                continue;
            }
            if wake.recv().is_err() {
                return; // lecture terminée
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

/// Découpe la vignette n° `pos` d'une planche décodée → image GPUI (BGRA).
fn crop(sheet: &RgbaImage, info: &TrickplayInfo, pos: u32) -> Option<RenderImage> {
    let (x, y) = ((pos % info.tile_width) * info.width, (pos / info.tile_width) * info.height);
    // la dernière planche peut être plus petite ; l'image réelle prime sur les métadonnées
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
