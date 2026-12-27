//! Choice of the audio track and subtitle at the start of a playback, from what
//! Jellyfin knows of the file rather than from mpv's language lists: in the
//! libraries, a quarter of the audio tracks have no language (only a title such
//! as "French" or "Japonais"), many forced subtitles are only named so ("FR Forced",
//! "[ForcedNarrative]") without the flag, and audio description tracks carry the
//! same language as the normal track.
//!
//! The rule: the preferred audio language (normal track, France rather than Québec
//! when both exist); for subtitles, only the translated passages (forced) when the
//! audio is already in the subtitle language, the full subtitles otherwise.
//!
//! The same rule exists in the Android TV version (`jellyfin/Tracks.kt`).

use super::MediaStream;
use super::models::MediaSource;
use crate::prefs::{AudioLang, SubPref};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    French,
    Japanese,
    English,
    /// Another language, known.
    Other,
}

impl From<AudioLang> for Lang {
    fn from(l: AudioLang) -> Self {
        match l {
            AudioLang::French => Lang::French,
            AudioLang::Japanese => Lang::Japanese,
            AudioLang::English => Lang::English,
        }
    }
}

/// Words of a text, lowercase ("FR Forced [ASS]" → fr, forced, ass).
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

fn title_words(s: &MediaStream) -> Vec<String> {
    let mut w = words(s.title.as_deref().unwrap_or(""));
    w.extend(words(s.display_title.as_deref().unwrap_or("")));
    w
}

fn lang_of_word(w: &str) -> Option<Lang> {
    match w {
        "fr" | "fre" | "fra" | "french" | "français" | "francais" | "vf" | "vff" | "vfq" | "vfi" | "vf2"
        | "truefrench" => Some(Lang::French),
        "ja" | "jpn" | "jap" | "japanese" | "japonais" | "japan" => Some(Lang::Japanese),
        "en" | "eng" | "english" | "anglais" => Some(Lang::English),
        _ => None,
    }
}

/// Language of a track: its language tag, or failing that its title.
pub fn lang(s: &MediaStream) -> Option<Lang> {
    let code = s.language.as_deref().unwrap_or("").trim().to_lowercase();
    if !code.is_empty() && code != "und" && code != "unk" && code != "mis" {
        // "fr-CA", "fra", "French"
        let base = code.split(['-', '_']).next().unwrap_or(&code);
        return Some(lang_of_word(base).unwrap_or(Lang::Other));
    }
    title_words(s).iter().find_map(|w| lang_of_word(w))
}

fn has_word(words: &[String], list: &[&str]) -> bool {
    words.iter().any(|w| list.contains(&w.as_str()))
}

/// Audio description or commentary: never chosen by default.
fn is_extra_audio(s: &MediaStream) -> bool {
    let w = title_words(s);
    has_word(&w, &["descriptive", "description", "audiodescription", "ad", "commentary", "commentaire", "commentaires"])
        || w.iter().any(|w| w.starts_with("malvoyant") || w.starts_with("visually"))
}

/// French from Québec ("VFQ", "Canadian French", "fr-CA"): after the one from France.
fn is_quebec(s: &MediaStream) -> bool {
    let code = s.language.as_deref().unwrap_or("").to_lowercase();
    code.ends_with("-ca")
        || has_word(&title_words(s), &["vfq", "canadian", "québec", "quebec", "québécois", "quebecois"])
}

/// Subtitle covering only the passages in another language. The flag is often
/// missing: the title says it ("Forced", "Forcés", "FR FORCED", "[ForcedNarrative]").
pub fn is_forced(s: &MediaStream) -> bool {
    let w = title_words(s);
    let full = has_word(&w, &["full", "complet", "complets", "complete", "complets", "intégral", "integral"]);
    !full && (s.is_forced || w.iter().any(|w| w.starts_with("forc")))
}

/// Subtitles for the hard of hearing (sounds described): after the normal ones.
fn is_sdh(s: &MediaStream) -> bool {
    s.is_hearing_impaired
        || has_word(&title_words(s), &["sdh", "cc"])
        || title_words(s).iter().any(|w| w.starts_with("malentendant"))
}

/// Image subtitle (PGS, VobSub…): cannot be delivered as a separate file when transcoding,
/// the server has to draw it into the picture.
pub fn is_image(s: &MediaStream) -> bool {
    let codec = s.codec.as_deref().unwrap_or("").to_ascii_lowercase();
    matches!(codec.as_str(), "pgssub" | "pgs" | "dvdsub" | "dvbsub" | "vobsub" | "hdmv_pgs_subtitle")
}

/// Wanted subtitle, independent of a file (carried over to the next episode).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SubWish {
    Off,
    Track { lang: Option<Lang>, forced: bool },
}

/// Choices made by hand during a playback, applied to the next episodes of the series.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Carry {
    pub audio: Option<Lang>,
    pub sub: Option<SubWish>,
}

impl Carry {
    /// What a track chosen by hand means for the next files.
    pub fn sub_of(s: Option<&MediaStream>) -> SubWish {
        match s {
            None => SubWish::Off,
            Some(s) => SubWish::Track { lang: lang(s), forced: is_forced(s) },
        }
    }
}

/// Tracks to select (Jellyfin indices).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pick {
    pub audio: Option<i32>,
    pub subtitle: Option<i32>,
}

/// Chooses the tracks of `source`. `avoid_image`: the stream is transcoded, image
/// subtitles have to be burned in (a text subtitle of the same kind is preferred).
pub fn pick(source: &MediaSource, audio: AudioLang, subs: SubPref, carry: Option<&Carry>, avoid_image: bool) -> Pick {
    let audio_tracks: Vec<&MediaStream> = source.media_streams.iter().filter(|s| s.kind == "Audio").collect();
    let sub_tracks: Vec<&MediaStream> = source.media_streams.iter().filter(|s| s.kind == "Subtitle").collect();

    // ---- audio: preferred language (or the one chosen by hand), then the others
    let mut order: Vec<Lang> = Vec::new();
    if let Some(l) = carry.and_then(|c| c.audio) {
        order.push(l);
    }
    let pref = Lang::from(audio);
    for l in [pref, Lang::French, Lang::Japanese, Lang::English] {
        if !order.contains(&l) {
            order.push(l);
        }
    }
    let rank = |s: &MediaStream| {
        let l = lang(s);
        let lang_rank = match l {
            Some(l) => order.iter().position(|o| *o == l).unwrap_or(order.len() + 1),
            None => order.len(), // unknown: after the known ones, before the foreign ones
        };
        (is_extra_audio(s), lang_rank, is_quebec(s), !s.is_default)
    };
    let chosen_audio = audio_tracks.iter().copied().min_by_key(|s| rank(s));
    // language heard: unknown (no tag, no title) counts as the preferred one, the
    // usual case of a dubbed series whose single track has no tag
    let heard = chosen_audio.and_then(lang).unwrap_or(order[0]);

    // ---- subtitles
    let find = |want: Lang, forced: bool| -> Option<&MediaStream> {
        sub_tracks
            .iter()
            .copied()
            .filter(|s| is_forced(s) == forced && lang(s) == Some(want))
            .min_by_key(|s| (avoid_image && is_image(s), is_sdh(s), !s.is_default))
    };
    let wish = match carry.and_then(|c| c.sub) {
        Some(w) => w,
        None => {
            let (lang, other) = match subs {
                SubPref::None => (None, None),
                SubPref::French | SubPref::ForcedOnly => (Some(Lang::French), Some(Lang::English)),
                SubPref::English => (Some(Lang::English), Some(Lang::French)),
            };
            match (subs, lang) {
                (SubPref::None, _) | (_, None) => SubWish::Off,
                // only the translated passages, in the language heard
                (SubPref::ForcedOnly, _) => SubWish::Track { lang: Some(heard), forced: true },
                // the audio is in the subtitle language: only the translated passages
                (_, Some(l)) if l == heard => SubWish::Track { lang: Some(l), forced: true },
                (_, Some(l)) => {
                    // full subtitles in the preferred language, otherwise in the other one
                    if find(l, false).is_some() || other.is_none_or(|o| find(o, false).is_none()) {
                        SubWish::Track { lang: Some(l), forced: false }
                    } else {
                        SubWish::Track { lang: other, forced: false }
                    }
                }
            }
        }
    };
    let subtitle = match wish {
        SubWish::Off => None,
        SubWish::Track { lang: Some(l), forced } => find(l, forced),
        SubWish::Track { lang: None, forced } => {
            sub_tracks.iter().copied().find(|s| lang(s).is_none() && is_forced(s) == forced)
        }
    };
    Pick { audio: chosen_audio.map(|s| s.index), subtitle: subtitle.map(|s| s.index) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(kind: &str, index: i32, lang: Option<&str>, title: Option<&str>) -> MediaStream {
        MediaStream {
            kind: kind.into(),
            index,
            language: lang.map(Into::into),
            title: title.map(Into::into),
            ..Default::default()
        }
    }
    fn src(streams: Vec<MediaStream>) -> MediaSource {
        MediaSource { media_streams: streams, ..Default::default() }
    }

    #[test]
    fn french_audio_found_by_title_and_not_default() {
        let mut jp = st("Audio", 1, Some("jpn"), None);
        jp.is_default = true;
        let s = src(vec![jp, st("Audio", 2, None, Some("French"))]);
        assert_eq!(pick(&s, AudioLang::French, SubPref::French, None, false).audio, Some(2));
    }

    #[test]
    fn audio_description_and_quebec_avoided() {
        let s = src(vec![
            st("Audio", 1, Some("fra"), Some("Descriptive")),
            st("Audio", 2, Some("fra"), Some("VFQ")),
            st("Audio", 3, Some("fra"), Some("VFF")),
        ]);
        assert_eq!(pick(&s, AudioLang::French, SubPref::French, None, false).audio, Some(3));
    }

    #[test]
    fn french_audio_gets_forced_subtitles_only() {
        let s = src(vec![
            st("Audio", 1, Some("fra"), None),
            st("Subtitle", 2, Some("fra"), Some("FR Full [ASS]")),
            st("Subtitle", 3, Some("fra"), Some("Forced")), // flag missing
        ]);
        assert_eq!(pick(&s, AudioLang::French, SubPref::French, None, false).subtitle, Some(3));
        let none = src(vec![st("Audio", 1, Some("fra"), None), st("Subtitle", 2, Some("fra"), None)]);
        assert_eq!(pick(&none, AudioLang::French, SubPref::French, None, false).subtitle, None);
    }

    #[test]
    fn japanese_audio_gets_full_french_subtitles() {
        let s = src(vec![
            st("Audio", 1, Some("jpn"), None),
            st("Subtitle", 2, Some("fra"), Some("Forced")),
            st("Subtitle", 3, Some("fra"), Some("SDH")),
            st("Subtitle", 4, Some("fra"), Some("Full")),
        ]);
        assert_eq!(pick(&s, AudioLang::French, SubPref::French, None, false).subtitle, Some(4));
    }

    #[test]
    fn hand_choice_carried_over() {
        let s = src(vec![
            st("Audio", 1, Some("fra"), None),
            st("Audio", 2, Some("jpn"), None),
            st("Subtitle", 3, Some("fra"), Some("Full")),
        ]);
        let carry = Carry { audio: Some(Lang::Japanese), sub: None };
        assert_eq!(
            pick(&s, AudioLang::French, SubPref::French, Some(&carry), false),
            Pick { audio: Some(2), subtitle: Some(3) }
        );
    }
}

/// Choices over a whole library, from a JSON export of `/Items?fields=MediaStreams`:
/// `TRACKS_JSON=items.json cargo test -- --ignored library_report --nocapture`.
#[cfg(test)]
#[test]
#[ignore]
fn library_report() {
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct It {
        name: String,
        series_name: Option<String>,
        #[serde(default)]
        media_streams: Vec<MediaStream>,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Res {
        items: Vec<It>,
    }
    let path = std::env::var("TRACKS_JSON").expect("TRACKS_JSON");
    let r: Res = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut counts = std::collections::BTreeMap::<String, u32>::new();
    let mut shown = std::collections::HashSet::new();
    for it in &r.items {
        let src = MediaSource { media_streams: it.media_streams.clone(), ..Default::default() };
        let p = pick(&src, AudioLang::French, SubPref::French, None, false);
        let a = src.media_streams.iter().find(|s| Some(s.index) == p.audio);
        let s = src.media_streams.iter().find(|s| Some(s.index) == p.subtitle);
        let has_fr_audio = src.media_streams.iter().any(|s| s.kind == "Audio" && lang(s) == Some(Lang::French));
        let key = format!(
            "audio={:?} fr_available={} sub={}",
            a.and_then(lang),
            has_fr_audio,
            match s {
                None => "none".into(),
                Some(s) => format!("{:?}{}", lang(s), if is_forced(s) { " forced" } else { " full" }),
            }
        );
        *counts.entry(key.clone()).or_default() += 1;
        let series = it.series_name.clone().unwrap_or_default();
        if shown.insert((key.clone(), series.clone())) && shown.len() < 400 {
            let desc = |x: Option<&MediaStream>| {
                x.map(|x| format!("{:?}/{:?}", x.language, x.title)).unwrap_or_else(|| "-".into())
            };
            println!("  {key:<55} {series} — {} | a {} | s {}", it.name, desc(a), desc(s));
        }
    }
    for (k, v) in counts {
        println!("{v:>6}  {k}");
    }
}
