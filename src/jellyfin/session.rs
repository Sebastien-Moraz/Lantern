//! What is remembered of the sign-in, and how this device presents itself to the server.

use serde::{Deserialize, Serialize};

use super::{CLIENT_NAME, CLIENT_VERSION};

/// What is remembered between two launches.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Session {
    pub server: String,
    pub server_name: String,
    pub user_id: String,
    pub user_name: String,
    pub token: String,
    pub device_id: String,
    /// Version of the user's avatar, if the server told there is one.
    pub primary_image_tag: Option<String>,
}

/// By hand: the token gives access to the account and must not end up in a log.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // (all the fields are named: a new one must be thought of here)
        let Self { server, server_name, user_id, user_name, token: _, device_id, primary_image_tag } = self;
        f.debug_struct("Session")
            .field("server", server)
            .field("server_name", server_name)
            .field("user_id", user_id)
            .field("user_name", user_name)
            .field("token", &"[REDACTED]")
            .field("device_id", device_id)
            .field("primary_image_tag", primary_image_tag)
            .finish()
    }
}

impl Session {
    fn file() -> Option<std::path::PathBuf> {
        Some(crate::paths::state_dir()?.join("jellyfin.json"))
    }

    /// Saved session (even without a token: keeps the server and the device identifier).
    pub fn load() -> Session {
        let mut s: Session = Self::file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if s.device_id.is_empty() {
            s.device_id = random_id();
        }
        s
    }

    pub fn save(&self) {
        let Some(f) = Self::file() else { return };
        let Ok(text) = serde_json::to_string_pretty(self) else { return };
        // the token gives access to the account: file readable by the user only
        if let Err(e) = crate::prefs::write_atomic(&f, text.as_bytes()) {
            eprintln!("Session not saved: {e}");
        }
    }

    pub fn logged_in(&self) -> bool {
        !self.token.is_empty() && !self.server.is_empty()
    }

    /// URL of the user's avatar, on the account's own server (which answers 404 when the
    /// user has none). `None` without a user.
    pub fn user_image_url(&self, max_width: u32) -> Option<String> {
        if self.server.is_empty() || self.user_id.is_empty() {
            return None;
        }
        let (server, id) = (&self.server, &self.user_id);
        let mut url = format!("{server}/Users/{id}/Images/Primary?maxWidth={max_width}&quality=90&format=Jpg");
        if let Some(tag) = &self.primary_image_tag {
            url.push_str("&tag=");
            url.push_str(tag);
        }
        Some(url)
    }
}

/// Random identifier (128 bits in hexadecimal).
pub(super) fn random_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    // the hash maps' seed: random on every system (Windows has no /dev/urandom)
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

/// Machine name, shown in Jellyfin (devices, sessions). Never empty:
/// Jellyfin rejects requests without a device name (`/etc/hostname` may be empty).
fn device_name() -> &'static str {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(not(windows))]
        let (name, default) = (std::fs::read_to_string("/proc/sys/kernel/hostname").ok(), "Linux");
        #[cfg(windows)]
        let (name, default) = (std::env::var("COMPUTERNAME").ok(), "Windows");
        name.map(|h| h.trim().to_string()).filter(|h| !h.is_empty()).unwrap_or_else(|| default.into())
    })
}

/// Entered address → base URL: adds `http://` if missing, removes the trailing `/`.
pub fn normalize_server(input: &str) -> String {
    let s = input.trim().trim_end_matches('/');
    if s.contains("://") { s.to_string() } else { format!("http://{s}") }
}

/// Jellyfin identification header (client, device, token) of `s`.
pub(crate) fn authorization(s: &Session) -> String {
    let device = device_name();
    let mut h = format!(
        r#"MediaBrowser Client="{CLIENT_NAME}", Device="{device}", DeviceId="{}", Version="{CLIENT_VERSION}""#,
        s.device_id
    );
    if !s.token.is_empty() {
        h.push_str(&format!(r#", Token="{}""#, s.token));
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_not_shown_by_debug() {
        let s = Session { user_name: "someone".into(), token: "very-secret".into(), ..Default::default() };
        for shown in [format!("{s:?}"), format!("{s:#?}")] {
            assert!(!shown.contains("very-secret"), "{shown}");
            assert!(shown.contains("[REDACTED]") && shown.contains("someone"), "{shown}");
        }
    }
}
