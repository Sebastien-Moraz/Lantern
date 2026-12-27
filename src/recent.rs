//! Recently opened local files and streams: `timestamp<TAB>path or URL` per line,
//! in `~/.local/state/lantern/recent.txt`. A line without a timestamp (old
//! format) is kept, without a date.
//!
//! Jellyfin streams never go there (their URL contains the session token).

use crate::i18n::{UiLang, lang, tr};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX: usize = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct Recent {
    pub source: String,
    /// Seconds since 1970, 0 if unknown.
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

/// Puts `source` at the head of the list (opened now).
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

/// Displayed name: file name (with extension, as in the mockup) or the URL.
pub fn display_name(source: &str) -> String {
    if is_url(source) {
        return source.to_string();
    }
    std::path::Path::new(source).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or(source.into())
}

/// Subtitle: directory (with `~`), or "Flux réseau".
pub fn location(source: &str) -> String {
    if is_url(source) {
        return tr("Flux réseau", "Network stream").into();
    }
    let parent = std::path::Path::new(source).parent().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    match std::env::var("HOME") {
        Ok(home) if parent.starts_with(&home) => parent.replacen(&home, "~", 1),
        _ => parent,
    }
}

/// "aujourd'hui", "hier", "il y a 3 jours", then the date ("2 nov.").
pub fn when(opened: u64) -> String {
    if opened == 0 {
        return String::new();
    }
    let days_ago = |t: u64| (t / 86_400) as i64;
    let local = |t: u64| t as i64 + utc_offset();
    let diff = days_ago(local(now()) as u64) - days_ago(local(opened) as u64);
    match diff {
        i64::MIN..=0 => tr("aujourd'hui", "today").into(),
        1 => tr("hier", "yesterday").into(),
        2..=6 => trf!("il y a {diff} jours", "{diff} days ago"),
        _ => {
            let (_, m, d) = civil_date(local(opened) / 86_400);
            const FRENCH: [&str; 12] =
                ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc."];
            const ENGLISH: [&str; 12] =
                ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
            let month = (m - 1) as usize;
            match lang() {
                UiLang::French => format!("{d} {}", FRENCH[month]),
                UiLang::English => format!("{} {d}", ENGLISH[month]),
            }
        }
    }
}

/// Local time offset in seconds (the `TZ` variable and `/etc/localtime` are not read:
/// we settle for the system time via `date +%z`, read once).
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

/// Days since 1970 → (year, month, day) (H. Hinnant's algorithm).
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
