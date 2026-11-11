//! Fichiers locaux et flux ouverts récemment : `horodatage<TAB>chemin ou URL` par ligne,
//! dans `~/.local/state/gpui-player/recent.txt`. Une ligne sans horodatage (ancien
//! format) est gardée, sans date.
//!
//! Les flux Jellyfin n'y vont jamais (leur URL contient le jeton de session).

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub source: String,
    /// Secondes depuis 1970, 0 si inconnu.
    pub opened: u64,
}

fn file() -> Option<PathBuf> {
    Some(crate::paths::state_dir()?.join("recent.txt"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn load() -> Vec<Recent> {
    let Some(text) = file().and_then(|f| std::fs::read_to_string(f).ok()) else { return Vec::new() };
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| match l.split_once('\t') {
            Some((t, s)) if t.bytes().all(|b| b.is_ascii_digit()) => {
                Recent { source: s.to_string(), opened: t.parse().unwrap_or(0) }
            }
            _ => Recent { source: l.to_string(), opened: 0 },
        })
        .take(MAX)
        .collect()
}

fn save(list: &[Recent]) {
    if let Some(f) = file() {
        let _ = std::fs::create_dir_all(f.parent().unwrap());
        let text: Vec<String> = list.iter().map(|r| format!("{}\t{}", r.opened, r.source)).collect();
        let _ = std::fs::write(f, text.join("\n"));
    }
}

/// Place `source` en tête de liste (ouvert maintenant).
pub fn push(source: &str) {
    let mut list = load();
    list.retain(|r| r.source != source);
    list.insert(0, Recent { source: source.to_string(), opened: now() });
    list.truncate(MAX);
    save(&list);
}

pub fn remove(source: &str) {
    let mut list = load();
    list.retain(|r| r.source != source);
    save(&list);
}

pub fn is_url(source: &str) -> bool {
    source.contains("://")
}

/// Nom affiché : nom de fichier (avec extension, comme dans la maquette) ou l'URL.
pub fn display_name(source: &str) -> String {
    if is_url(source) {
        return source.to_string();
    }
    std::path::Path::new(source).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or(source.into())
}

/// Sous-titre : dossier (avec `~`), ou « Flux réseau ».
pub fn location(source: &str) -> String {
    if is_url(source) {
        return "Flux réseau".into();
    }
    let parent = std::path::Path::new(source).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    match std::env::var("HOME") {
        Ok(home) if parent.starts_with(&home) => parent.replacen(&home, "~", 1),
        _ => parent,
    }
}

/// « aujourd'hui », « hier », « il y a 3 jours », puis la date (« 2 nov. »).
pub fn when(opened: u64) -> String {
    if opened == 0 {
        return String::new();
    }
    let days_ago = |t: u64| (t / 86_400) as i64;
    let local = |t: u64| t as i64 + utc_offset();
    let diff = days_ago(local(now()) as u64) - days_ago(local(opened) as u64);
    match diff {
        i64::MIN..=0 => "aujourd'hui".into(),
        1 => "hier".into(),
        2..=6 => format!("il y a {diff} jours"),
        _ => {
            let (_, m, d) = civil_date(local(opened) / 86_400);
            const MONTHS: [&str; 12] =
                ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
            format!("{d} {}", MONTHS[(m - 1) as usize])
        }
    }
}

/// Décalage horaire local en secondes (variable `TZ` ou `/etc/localtime` non lus :
/// on se contente de l'heure du système via `date +%z`, lue une fois).
fn utc_offset() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| {
        let out = std::process::Command::new("date").arg("+%z").output().ok();
        let s = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let (sign, digits) = match s.strip_prefix('-') {
            Some(d) => (-1, d),
            None => (1, s.trim_start_matches('+')),
        };
        let h: i64 = digits.get(0..2).and_then(|x| x.parse().ok()).unwrap_or(0);
        let m: i64 = digits.get(2..4).and_then(|x| x.parse().ok()).unwrap_or(0);
        sign * (h * 3600 + m * 60)
    })
}

/// Jours depuis 1970 → (année, mois, jour) (algorithme de H. Hinnant).
fn civil_date(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::civil_date(0), (1970, 1, 1));
        assert_eq!(super::civil_date(20_759), (2026, 11, 2));
    }
}
