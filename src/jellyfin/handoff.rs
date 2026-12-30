//! "Continue on…": the playback goes on on another device signed in to the same server. Only
//! Jellyfin's own session requests are used, any client that can be driven remotely will do;
//! the playback speed, which Jellyfin does not carry, is told to other Lanterns only.
//!
//! The same exists in the Android TV version (`jellyfin/Handoff.kt`).

use serde::Deserialize;
use serde_json::json;

use super::{CLIENT_NAME, Client, Result};

/// Start of the text (`SendString`) that sets the playback speed of another Lantern.
const RATE_PREFIX: &str = "lantern:rate:";
/// Slowest and fastest speeds taken from another device.
const RATES: std::ops::RangeInclusive<f64> = 0.25..=2.0;
/// Stream index that stands for "no subtitles" (without any index, the player chooses).
pub const NO_SUBTITLE: i32 = -1;

/// Another device on which a playback can go on.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteSession {
    pub session_id: String,
    pub device_name: String,
    pub client_name: String,
    pub is_lantern: bool,
}

/// A session as the server lists it (`/Sessions`).
#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(super) struct SessionInfo {
    id: Option<String>,
    user_id: Option<String>,
    device_id: Option<String>,
    device_name: Option<String>,
    client: Option<String>,
    supports_remote_control: Option<bool>,
}

/// The sessions of `user_id` that can be driven from here, Lantern's first. `own_device`: this
/// one. (an administrator may drive anyone's: those of the others are left alone)
pub(super) fn targets(sessions: Vec<SessionInfo>, own_device: &str, user_id: &str) -> Vec<RemoteSession> {
    let mut targets: Vec<_> = sessions
        .into_iter()
        .filter(|s| s.user_id.as_deref() == Some(user_id))
        .filter(|s| s.supports_remote_control == Some(true) && s.device_id.as_deref() != Some(own_device))
        .filter_map(|s| {
            let client_name = s.client.unwrap_or_default();
            Some(RemoteSession {
                session_id: s.id.filter(|id| !id.is_empty())?,
                device_name: s.device_name.filter(|n| !n.is_empty()).unwrap_or_else(|| client_name.clone()),
                is_lantern: client_name.eq_ignore_ascii_case(CLIENT_NAME),
                client_name,
            })
        })
        .collect();
    // (stable: the server's order is kept otherwise)
    targets.sort_by_key(|t| !t.is_lantern);
    targets
}

/// Speed asked for by the text of a `SendString` command: brought within `RATES`. `None` for
/// any other text, or a value that is no speed at all.
pub(super) fn parse_rate(text: &str) -> Option<f64> {
    let rate: f64 = text.strip_prefix(RATE_PREFIX)?.trim().parse().ok()?;
    (rate.is_finite() && rate > 0.).then(|| rate.clamp(*RATES.start(), *RATES.end()))
}

/// Body of `Client::send_playback_rate`.
pub(super) fn rate_body(rate: f64) -> serde_json::Value {
    json!({ "Name": "SendString", "Arguments": { "String": format!("{RATE_PREFIX}{rate}") } })
}

impl Client {
    /// The other devices of this account that can be driven, Lantern's first.
    pub fn list_sessions(&self) -> Result<Vec<RemoteSession>> {
        let s = self.session();
        let sessions = self.get_json("/Sessions", &[("controllableByUserId", &s.user_id)])?;
        Ok(targets(sessions, &s.device_id, &s.user_id))
    }

    /// Makes the session `session_id` play an item at once. `subtitle_stream_index`: see
    /// `NO_SUBTITLE`.
    pub fn send_play_command(
        &self,
        session_id: &str,
        item_id: &str,
        start_position_ticks: i64,
        media_source_id: Option<&str>,
        audio_stream_index: Option<i32>,
        subtitle_stream_index: Option<i32>,
    ) -> Result<()> {
        let mut query = vec![
            ("PlayCommand", "PlayNow".to_string()),
            ("ItemIds", item_id.to_string()),
            ("StartPositionTicks", start_position_ticks.max(0).to_string()),
        ];
        query.extend(media_source_id.map(|id| ("MediaSourceId", id.to_string())));
        query.extend(audio_stream_index.map(|i| ("AudioStreamIndex", i.to_string())));
        query.extend(subtitle_stream_index.map(|i| ("SubtitleStreamIndex", i.to_string())));
        self.post_query(&format!("/Sessions/{session_id}/Playing"), &query)
    }

    /// Sets the playback speed of another Lantern.
    pub fn send_playback_rate(&self, session_id: &str, rate: f64) -> Result<()> {
        self.post(&format!("/Sessions/{session_id}/Command"), Some(&rate_body(rate)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_other_devices_are_listed_with_lantern_first() {
        let sessions = r#"[
            {"Id":"web","UserId":"u1","DeviceId":"d1","DeviceName":"Firefox","Client":"Jellyfin Web","SupportsRemoteControl":true},
            {"Id":"me","UserId":"u1","DeviceId":"own","DeviceName":"PC","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"dlna","UserId":"u1","DeviceId":"d2","DeviceName":"Old","Client":"Lantern","SupportsRemoteControl":false},
            {"Id":"tv","UserId":"u1","DeviceId":"d3","DeviceName":"Salon","Client":"Lantern","SupportsRemoteControl":true,"NowPlayingItem":{"Id":"x"}},
            {"Id":"phone","UserId":"u1","DeviceId":"d4","DeviceName":null,"Client":"Jellyfin Android","SupportsRemoteControl":true},
            {"Id":null,"UserId":"u1","DeviceId":"d5","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"other","UserId":"u2","DeviceId":"d6","DeviceName":"Chambre","Client":"Lantern","SupportsRemoteControl":true},
            {"Id":"nobody","DeviceId":"d7","Client":"Lantern","SupportsRemoteControl":true}]"#;
        let found = targets(serde_json::from_str(sessions).unwrap(), "own", "u1");
        let shown: Vec<_> =
            found.iter().map(|t| (t.session_id.as_str(), t.device_name.as_str(), t.is_lantern)).collect();
        assert_eq!(shown, [("tv", "Salon", true), ("web", "Firefox", false), ("phone", "Jellyfin Android", false)]);
        assert_eq!(found[1].client_name, "Jellyfin Web");
        assert!(targets(Vec::new(), "own", "u1").is_empty());
    }

    #[test]
    fn a_speed_is_read_within_limits() {
        for (text, rate) in [("1.5", 1.5), ("0.25", 0.25), ("2", 2.), ("0.1", 0.25), ("16", 2.)] {
            assert_eq!(parse_rate(&format!("lantern:rate:{text}")), Some(rate), "{text}");
        }
        for text in ["", "fast", "NaN", "inf", "-inf", "1e999", "0", "-1"] {
            assert_eq!(parse_rate(&format!("lantern:rate:{text}")), None, "{text}");
        }
        assert_eq!(parse_rate("1.5"), None);
    }

    #[test]
    fn a_speed_sent_is_read_back() {
        let body = rate_body(1.25);
        assert_eq!(body, json!({ "Name": "SendString", "Arguments": { "String": "lantern:rate:1.25" } }));
        assert_eq!(parse_rate(body["Arguments"]["String"].as_str().unwrap()), Some(1.25));
        // the normal speed is sent too
        assert_eq!(parse_rate(rate_body(1.)["Arguments"]["String"].as_str().unwrap()), Some(1.));
    }
}
