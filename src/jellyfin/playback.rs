//! Playback: stream addresses, warming up, transcoding, reports, SyncPlay and the chosen quality.

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use super::{
    Client, Item, MediaSource, PlaybackInfo, PlaybackReport, Quality, Result, SyncPlayGroup, TICKS_PER_SEC, UtcTime,
    random_id, syncplay,
};
use crate::i18n::tr;

/// Areas of a file of `size` bytes to read before it is played from `at` seconds: header,
/// index (at the end of an MKV), and around the resume point. In order, without overlap.
pub(super) fn warm_zones(size: u64, duration: f64, at: f64) -> Vec<(u64, u64)> {
    const M: u64 = 1 << 20;
    let Some(last) = size.checked_sub(1) else { return Vec::new() };
    let tail = (size / 1000).clamp(2 * M, 4 * M);
    let mut zones = vec![(0, (M - 1).min(last))];
    if at > 0. && duration > 0. {
        // The position in the file is estimated at the average bitrate, but the bitrate varies
        // along the film: margin of a few seconds of video.
        let pos = (size as f64 * (at / duration).clamp(0., 1.)) as u64;
        let margin = ((size as f64 / duration * 5.) as u64).clamp(4 * M, 8 * M);
        zones.push((pos.saturating_sub(margin), (pos + margin).min(last)));
    }
    zones.push((size.saturating_sub(tail), last));
    zones.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (a, b) in zones {
        match merged.last_mut() {
            Some(zone) if a <= zone.1 + 1 => zone.1 = zone.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    merged
}

impl Client {
    /// URL of the direct stream (original file, no transcoding): played by mpv.
    /// The token is in the URL: mpv does not forward our headers.
    pub fn stream_url(&self, item_id: &str, media_source_id: &str, play_session_id: &str) -> String {
        let s = &self.0.session;
        self.url(&format!(
            "/Videos/{item_id}/stream?static=true&mediaSourceId={media_source_id}&playSessionId={play_session_id}\
             &deviceId={}&api_key={}",
            s.device_id, s.token
        ))
    }

    /// Makes the server read, ahead of time, the areas of the file mpv will need to
    /// start: the beginning (header), the end (MKV index) and the resume position.
    /// The first read of a file on the server's disk takes 5 to 6 s (measured);
    /// once these areas have been read, mpv starts in 0.1 to 0.4 s. The areas are
    /// requested at the same time. Blocking: call in the background.
    /// `source`: version to read (see `Item::source`); `stop`: gives up as soon as it is set.
    pub fn warm_up(&self, item: &Item, source: Option<&str>, at: f64, stop: &AtomicBool) {
        let Some(src) = item.source(source) else { return };
        let Some(size) = src.size.filter(|s| *s > 0) else { return };
        let zones = warm_zones(size, item.runtime_secs().unwrap_or(0.), at);
        let url = self.url(&format!("/Videos/{}/stream?static=true&mediaSourceId={}", item.id, src.id));
        let auth = self.auth_header();
        std::thread::scope(|s| {
            for (a, b) in zones {
                let (url, auth) = (&url, &auth);
                s.spawn(move || {
                    let stopped = || stop.load(Ordering::Relaxed);
                    if stopped() {
                        return;
                    }
                    let req =
                        self.0.agent.get(url).header("Authorization", auth).header("Range", format!("bytes={a}-{b}"));
                    if let Ok(mut resp) = req.call() {
                        // (a server that ignores the range sends the whole file)
                        let reader = resp.body_mut().with_config().limit(u64::MAX).reader();
                        let mut reader = std::io::Read::take(reader, b - a + 1);
                        let mut buf = vec![0; 256 << 10];
                        while !stopped() && std::io::Read::read(&mut reader, &mut buf).is_ok_and(|n| n > 0) {}
                    }
                });
            }
        });
    }

    /// Server path of an external subtitle, as a file of the format `format`.
    pub fn subtitle_path(item_id: &str, source_id: &str, index: i32, format: &str) -> String {
        format!("/Videos/{item_id}/{source_id}/Subtitles/{index}/0/Stream.{format}")
    }

    /// The external subtitle `index`, as a file of the format `format`.
    pub fn subtitle(&self, item_id: &str, source_id: &str, index: i32, format: &str) -> Result<Vec<u8>> {
        self.get_bytes(&self.url(&Self::subtitle_path(item_id, source_id, index, format)))
    }

    /// Full URL (for mpv) of a server path, with the token if it is not already there.
    pub fn absolute_url(&self, path: &str) -> String {
        let lower = path.to_ascii_lowercase();
        if lower.contains("apikey=") || lower.contains("api_key=") {
            return self.url(path);
        }
        let sep = if path.contains('?') { '&' } else { '?' };
        format!("{}{sep}api_key={}", self.url(path), self.0.session.token)
    }

    /// Asks the server for a transcoded stream (HLS, H.264, SDR) limited to `quality`, starting
    /// at `start` seconds. Text subtitles are delivered as separate files; the subtitle `burn`
    /// (an image subtitle) is drawn into the picture by the server. An HDR film
    /// is converted to SDR by the server ("tone mapping", to be enabled in Jellyfin); the
    /// original quality, however, keeps HDR (converted by mpv at display time).
    pub fn transcode_info(
        &self,
        item_id: &str,
        media_source_id: &str,
        quality: Quality,
        start: f64,
        audio: Option<i32>,
        burn: Option<i32>,
    ) -> Result<(MediaSource, String)> {
        let body = transcode_body(self.user(), media_source_id, quality, start, audio, burn);
        let path = format!("/Items/{item_id}/PlaybackInfo?userId={}", self.user());
        let info: PlaybackInfo = self.post_json(&path, &body)?;
        let source = info.media_sources.into_iter().next().ok_or(tr("aucune source", "no source"))?;
        if source.transcoding_url.is_none() {
            return Err(
                tr("le serveur refuse de transcoder ce fichier", "the server refuses to transcode this file").into()
            );
        }
        Ok((source, info.play_session_id.unwrap_or_default()))
    }

    /// Stops the transcoding in progress on the server (frees the server's CPU).
    pub fn stop_transcoding(&self, play_session_id: &str) {
        let path =
            format!("/Videos/ActiveEncodings?deviceId={}&playSessionId={play_session_id}", self.0.session.device_id);
        let _ = self.0.agent.delete(self.url(&path)).header("Authorization", self.auth_header()).call();
    }

    pub fn report_start(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing", Some(&serde_json::to_value(r).unwrap()))
    }
    pub fn report_progress(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing/Progress", Some(&serde_json::to_value(r).unwrap()))
    }
    pub fn report_stopped(&self, r: &PlaybackReport) -> Result<()> {
        self.post("/Sessions/Playing/Stopped", Some(&serde_json::to_value(r).unwrap()))
    }

    /// Tells the server this session can be driven from another client ("Lire sur…").
    pub fn report_capabilities(&self) -> Result<()> {
        self.post("/Sessions/Capabilities/Full", Some(&capabilities_body()))
    }

    // ------------------------------------------------------------ SyncPlay

    /// Groups open on the server.
    pub fn sync_play_groups(&self) -> Result<Vec<SyncPlayGroup>> {
        self.get_json_within(syncplay::REQUEST_TIMEOUT, 10 << 20, "/SyncPlay/List", &[])
    }

    /// Sends a request about the group this session is in (or is to join, create).
    pub fn sync_play(&self, request: &syncplay::Request) -> Result<()> {
        self.post_within(syncplay::REQUEST_TIMEOUT, request.path(), request.body().as_ref())
    }

    /// The server's clock (see `syncplay::clock_sample`).
    pub fn utc_time(&self) -> Result<UtcTime> {
        self.get_json_within(syncplay::CLOCK_TIMEOUT, 64 << 10, "/GetUtcTime", &[])
    }

    pub fn new_play_session_id() -> String {
        random_id()
    }
}

/// Body of `Client::report_capabilities`.
pub(super) fn capabilities_body() -> serde_json::Value {
    json!({
        "PlayableMediaTypes": ["Video"],
        "SupportedCommands": ["PlayState", "Play", "PlayNext", "SendString"],
        "SupportsMediaControl": true,
        "SupportsPersistentIdentifier": true,
    })
}

/// Body of the `PlaybackInfo` request for a transcoded stream (see `Client::transcode_info`).
pub(super) fn transcode_body(
    user: &str,
    media_source_id: &str,
    quality: Quality,
    start: f64,
    audio: Option<i32>,
    burn: Option<i32>,
) -> serde_json::Value {
    let subtitle_profiles: Vec<_> =
        ["srt", "subrip", "ass", "ssa", "vtt"].iter().map(|f| json!({ "Format": f, "Method": "External" })).collect();
    let height = quality.height.to_string();
    let width = quality.width.to_string();
    let mut body = json!({
        "UserId": user,
        "MediaSourceId": media_source_id,
        "MaxStreamingBitrate": quality.bitrate,
        "StartTimeTicks": (start * TICKS_PER_SEC) as i64,
        "EnableDirectPlay": false,
        "EnableDirectStream": false,
        "EnableTranscoding": true,
        "AllowVideoStreamCopy": false,
        "AllowAudioStreamCopy": true,
        "DeviceProfile": {
            "MaxStreamingBitrate": quality.bitrate,
            "DirectPlayProfiles": [],
            "TranscodingProfiles": [{
                "Container": "ts", "Type": "Video", "VideoCodec": "h264", "AudioCodec": "aac,mp3,ac3,eac3",
                "Protocol": "hls", "Context": "Streaming", "MaxAudioChannels": "6",
                "BreakOnNonKeyFrames": true, "MinSegments": 1
            }],
            "CodecProfiles": [{
                "Type": "Video", "Codec": "h264",
                "Conditions": [
                    { "Condition": "LessThanEqual", "Property": "Height", "Value": height, "IsRequired": false },
                    { "Condition": "LessThanEqual", "Property": "Width", "Value": width, "IsRequired": false },
                    // transcoded stream always in SDR: the server converts HDR (tone mapping)
                    { "Condition": "EqualsAny", "Property": "VideoRangeType", "Value": "SDR", "IsRequired": false }
                ]
            }],
            "SubtitleProfiles": subtitle_profiles,
        },
    });
    if let Some(a) = audio {
        body["AudioStreamIndex"] = json!(a);
    }
    // no profile accepts image subtitles: the server has to burn this one in
    if let Some(b) = burn {
        body["SubtitleStreamIndex"] = json!(b);
    }
    body
}

// ------------------------------------------------------------ quality preference

fn quality_file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("jellyfin-quality.txt"))
}

/// Quality chosen last time (`None`: original).
pub fn load_quality() -> Option<Quality> {
    let text = std::fs::read_to_string(quality_file()?).ok()?;
    let (size, bitrate) = text.trim().split_once('@')?;
    let (w, h) = size.split_once('x')?;
    Some(Quality { width: w.parse().ok()?, height: h.parse().ok()?, bitrate: bitrate.parse().ok()? })
}

pub fn save_quality(q: Option<Quality>) {
    let Some(f) = quality_file() else { return };
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let text = q.map(|q| format!("{}x{}@{}", q.width, q.height, q.bitrate)).unwrap_or_default();
    let _ = std::fs::write(f, text);
}
