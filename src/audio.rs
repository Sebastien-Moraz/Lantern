//! Sound processing ("Son" setting): headphone spatialisation, dialogue boost,
//! night mode, volume normalisation. Everything is done by mpv's audio filters
//! (ffmpeg's): this module only builds the chain for the track being played.
//!
//! - Headphones: the channels of a 5.1 / 7.1 track are placed around the listener
//!   with the measured responses of a dummy head (`assets/audio/mit-kemar.sofa`),
//!   instead of being folded into plain stereo. A stereo track is left as is.
//! - Dialogue boost: the centre channel (the voices) is raised before the mix.
//! - Night mode: a compressor brings quiet and loud passages closer together.
//! - Normalisation: the volume is brought to the same level from one video to the next.
//!
//! The values were set by measurement on film extracts (EBU R128 loudness): the
//! spatialised sound is as loud as the plain stereo mix, the night mode brings the
//! loudness range from about 18 LU down to 7.

use crate::i18n::tr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Output {
    /// Loudspeakers (or anything that must receive the track as it is).
    #[default]
    Speakers,
    /// Headphones: multichannel tracks are spatialised.
    Headphones,
}

impl Output {
    pub const ALL: [Output; 2] = [Output::Speakers, Output::Headphones];

    pub fn label(self) -> &'static str {
        match self {
            Output::Speakers => tr("Enceintes", "Speakers"),
            Output::Headphones => tr("Casque", "Headphones"),
        }
    }
}

/// The "Son" setting, kept in the preferences.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub output: Output,
    pub dialogue: bool,
    pub night: bool,
    pub normalize: bool,
}

impl Sound {
    /// Short description for the menus: "Casque · nuit", "Normal"…
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.output == Output::Headphones {
            parts.push(tr("Casque", "Headphones"));
        }
        if self.dialogue {
            parts.push(tr("dialogues", "dialogue"));
        }
        if self.night {
            parts.push(tr("nuit", "night"));
        }
        if self.normalize {
            parts.push(tr("normalisé", "normalized"));
        }
        if parts.is_empty() { "Normal".into() } else { parts.join(" · ") }
    }
}

/// Gain of the centre channel with the dialogue boost (+4.6 dB).
const DIALOGUE_GAIN: f32 = 1.7;
/// Gain that makes the spatialised sound as loud as the plain stereo mix (dB).
const SPATIAL_GAIN_DB: u32 = 15;

const SOFA_NAME: &str = "mit-kemar.sofa";
static SOFA: &[u8] = include_bytes!("../assets/audio/mit-kemar.sofa");

fn sofa_path() -> Option<PathBuf> {
    Some(crate::paths::data_dir()?.join("audio").join(SOFA_NAME))
}

/// Extracts the head measurements embedded in the binary (the filter needs a real file).
pub fn install() -> Result<(), String> {
    let path = sofa_path().ok_or("home directory not found")?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    if std::fs::metadata(&path).map(|m| m.len()).ok() != Some(SOFA.len() as u64) {
        std::fs::write(&path, SOFA).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// Number of channels of the layouts whose third channel is the centre one
/// (mpv's names, which are also ffmpeg's).
fn channels_with_centre(layout: &str) -> Option<usize> {
    Some(match layout {
        "3.0" => 3,
        "5.0" | "5.0(side)" => 5,
        "5.1" | "5.1(side)" => 6,
        "6.1" | "7.0" => 7,
        "7.1" => 8,
        _ => return None,
    })
}

/// A file path as the value of a filter option: the path goes through two levels of
/// parsing (the graph, then the options of the filter), each with its special characters.
fn escape_path(path: &str) -> String {
    let mut out = String::new();
    for c in path.chars() {
        match c {
            '\\' => out.push('/'), // (Windows accepts both)
            ':' | '\'' => {
                out.push_str(r"\\\");
                out.push(c);
            }
            '[' | ']' | ',' | ';' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

/// mpv's `af` value for a track with this channel layout (`audio-params/channels`);
/// empty when there is nothing to do. `spatial`: `false` once the spatialisation
/// filter has turned out to be missing from this build of mpv.
pub fn filters(sound: Sound, layout: &str, spatial: bool) -> String {
    let multichannel = !matches!(layout, "" | "mono" | "stereo");
    let mut chain: Vec<String> = Vec::new();
    if sound.dialogue
        && let Some(n) = channels_with_centre(layout)
    {
        let gains: Vec<String> =
            (0..n).map(|i| if i == 2 { format!("c2={DIALOGUE_GAIN}*c2") } else { format!("c{i}=c{i}") }).collect();
        chain.push(format!("pan={layout}|{}", gains.join("|")));
    }
    let spatialised = sound.output == Output::Headphones && multichannel && spatial;
    if spatialised && let Some(path) = sofa_path() {
        chain.push(format!("sofalizer=sofa={}:gain={SPATIAL_GAIN_DB}", escape_path(&path.to_string_lossy())));
    }
    if sound.night {
        chain.push("acompressor=threshold=-30dB:ratio=5:attack=10:release=300:makeup=11dB".into());
    }
    if sound.normalize {
        // (works at 192 kHz internally and limits the peaks itself)
        chain.push("loudnorm=I=-16:LRA=20:TP=-1.5".into());
        chain.push("aresample=48000".into());
    } else if !chain.is_empty() {
        // what was raised must not clip
        chain.push("alimiter=limit=-1dB:level=disabled".into());
    }
    if chain.is_empty() {
        return String::new();
    }
    let graph = chain.join(",");
    // (`%n%`: mpv takes the next n bytes as they are, whatever they contain)
    format!("lavfi=graph=%{}%{graph}", graph.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_to_do_gives_no_filter() {
        assert_eq!(filters(Sound::default(), "5.1", true), "");
        // a stereo track is not spatialised
        assert_eq!(filters(Sound { output: Output::Headphones, ..Sound::default() }, "stereo", true), "");
    }

    #[test]
    fn dialogue_boost_keeps_the_layout() {
        let af = filters(Sound { dialogue: true, ..Sound::default() }, "5.1(side)", true);
        assert!(af.contains("pan=5.1(side)|c0=c0|c1=c1|c2=1.7*c2|c3=c3|c4=c4|c5=c5,alimiter"), "{af}");
        // no centre channel to raise
        assert_eq!(filters(Sound { dialogue: true, ..Sound::default() }, "stereo", true), "");
    }

    #[test]
    fn length_prefix_counts_bytes() {
        let af = filters(Sound { night: true, ..Sound::default() }, "stereo", true);
        let rest = af.strip_prefix("lavfi=graph=%").unwrap();
        let (n, graph) = rest.split_once('%').unwrap();
        assert_eq!(n.parse::<usize>().unwrap(), graph.len());
    }

    #[test]
    fn windows_path_is_escaped() {
        assert_eq!(escape_path(r"C:\Users\a b\x.sofa"), r"C\\\:/Users/a b/x.sofa");
    }
}
