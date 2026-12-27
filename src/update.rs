//! Looks for a newer release of Lantern on GitHub. Nothing is downloaded or installed:
//! the user is sent to the page of the release.

use crate::i18n::tr;
use std::time::Duration;

use serde::Deserialize;

/// Version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const LATEST: &str = "https://api.github.com/repos/Sebastien-Moraz/Lantern/releases/latest";

/// What GitHub says of a release (the fields used here).
#[derive(Deserialize, Debug)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// Outcome of a check.
#[derive(Debug, PartialEq)]
pub enum Check {
    UpToDate,
    /// A newer version and the page to get it from.
    Available {
        version: String,
        url: String,
    },
    /// Nothing published (GitHub answers 404).
    NoRelease,
    Offline,
    /// GitHub answered something else (rate limit, unreadable answer).
    Failed,
}

impl Check {
    /// Sentence shown to the user; `current`: the installed version.
    pub fn message(&self, current: &str) -> String {
        match self {
            Check::UpToDate => trf!("Lantern est à jour ({current})", "Lantern is up to date ({current})"),
            Check::Available { version, .. } => trf!("Version {version} disponible", "Version {version} available"),
            Check::NoRelease => tr("Aucune version publiée pour le moment.", "No version published yet.").into(),
            Check::Offline => tr(
                "Impossible de joindre GitHub : vérifie la connexion.",
                "Could not reach GitHub: check your connection.",
            )
            .into(),
            Check::Failed => {
                tr("GitHub n'a pas pu répondre, réessaie plus tard.", "GitHub could not answer, try again later.")
                    .into()
            }
        }
    }
}

/// `"v1.2.3"` or `"1.2.3"` → `(1, 2, 3)`; anything else (a suffix such as `-rc1`
/// included) is not a released version. Build metadata (`+…`) is ignored.
fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let text = text.trim();
    let text = text.strip_prefix('v').unwrap_or(text);
    let mut parts = text.split('+').next()?.split('.').map(|p| {
        // (`parse` alone would accept "+1")
        if p.bytes().all(|b| b.is_ascii_digit()) { p.parse::<u64>().ok() } else { None }
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Is `latest` a later version than `current`? `false` if either cannot be read.
pub fn is_newer(current: &str, latest: &str) -> bool {
    matches!((parse_version(current), parse_version(latest)), (Some(c), Some(l)) if l > c)
}

/// Reads GitHub's description of the latest release.
fn evaluate(current: &str, json: &str) -> Check {
    let Ok(release) = serde_json::from_str::<Release>(json) else { return Check::Failed };
    if release.draft || release.prerelease {
        return Check::NoRelease;
    }
    if parse_version(&release.tag_name).is_none() || !release.html_url.starts_with("https://") {
        return Check::Failed;
    }
    if !is_newer(current, &release.tag_name) {
        return Check::UpToDate;
    }
    let tag = release.tag_name.trim();
    Check::Available { version: tag.strip_prefix('v').unwrap_or(tag).to_string(), url: release.html_url }
}

/// Asks GitHub for the latest release. Blocking: to run off the interface's thread.
pub fn check() -> Check {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .user_agent(format!("Lantern/{VERSION}"))
        .build()
        .into();
    match agent.get(LATEST).header("Accept", "application/vnd.github+json").call() {
        Ok(mut response) => match response.body_mut().read_to_string() {
            Ok(json) => evaluate(VERSION, &json),
            Err(_) => Check::Offline,
        },
        Err(ureq::Error::StatusCode(404)) => Check::NoRelease,
        Err(ureq::Error::StatusCode(_)) => Check::Failed,
        Err(_) => Check::Offline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("0.2.0", "v0.2.1"));
        assert!(is_newer("0.2.0", "v1.0.0"));
        assert!(is_newer("v0.9.0", "0.10.0"));
        assert!(!is_newer("0.2.0", "v0.2.0"));
        assert!(!is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("0.2.0", "0.3.0+build.4"));
    }

    #[test]
    fn unreadable_versions_are_never_newer() {
        for bad in ["", "v", "1", "1.0", "1.0.0.0", "1..0", "a.b.c", "+1.0.0", "1.0.0-rc1", "nightly"] {
            assert!(!is_newer("0.2.0", bad), "{bad:?}");
            assert!(!is_newer(bad, "1.0.0"), "{bad:?}");
        }
    }

    fn release(tag: &str, draft: bool, prerelease: bool) -> String {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/o/r/releases/tag/{tag}",
                "draft":{draft},"prerelease":{prerelease},"name":"ignored","assets":[]}}"#
        )
    }

    #[test]
    fn reads_the_latest_release() {
        assert_eq!(
            evaluate("0.2.0", &release("v0.3.0", false, false)),
            Check::Available { version: "0.3.0".into(), url: "https://github.com/o/r/releases/tag/v0.3.0".into() }
        );
        assert_eq!(evaluate("0.2.0", &release("v0.2.0", false, false)), Check::UpToDate);
    }

    #[test]
    fn ignores_drafts_and_prereleases() {
        assert_eq!(evaluate("0.2.0", &release("v0.3.0", true, false)), Check::NoRelease);
        assert_eq!(evaluate("0.2.0", &release("v0.3.0", false, true)), Check::NoRelease);
    }

    #[test]
    fn rejects_unreadable_answers() {
        for json in ["", "[]", "{}", r#"{"tag_name":"v1.0.0"}"#] {
            assert_eq!(evaluate("0.2.0", json), Check::Failed, "{json}");
        }
        assert_eq!(evaluate("0.2.0", &release("latest", false, false)), Check::Failed);
    }
}
