//! Statistics: measurements from mpv, the renderer, the GPU and the process.

use super::*;
use crate::i18n::{decimal, tr};

/// Lines of the panel: name, value.
pub(super) type Stats = Vec<(&'static str, String)>;

/// Previous sample, used to compute rates (frames/s, CPU…).
struct StatSample {
    at: Instant,
    mpv_frames: u64,
    redraws: u64,
    cpu_ticks: u64,
}

/// Windows: memory in use and CPU time (in hundredths of a second, like Linux ticks) of
/// our process. The thread count is not read (0).
#[cfg(windows)]
fn proc_self() -> (u64, u64, u64) {
    #[repr(C)]
    #[derive(Default)]
    struct MemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota: [usize; 4],
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut MemoryCounters, size: u32) -> i32;
        fn GetProcessTimes(process: isize, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64)
        -> i32;
    }
    let mut mem = MemoryCounters { cb: size_of::<MemoryCounters>() as u32, ..Default::default() };
    // FILETIME: two 32-bit halves, same layout as a little-endian u64, in units of 100 ns
    let (mut creation, mut exit, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
    unsafe {
        let process = GetCurrentProcess();
        K32GetProcessMemoryInfo(process, &mut mem, mem.cb);
        GetProcessTimes(process, &mut creation, &mut exit, &mut kernel, &mut user);
    }
    (mem.working_set_size as u64, (kernel + user) / 100_000, 0)
}

/// Reads the RSS (bytes), CPU time (ticks) and thread count of our process.
#[cfg(not(windows))]
fn proc_self() -> (u64, u64, u64) {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // the fields after the process name "(…)"
    let f: Vec<&str> = stat.rsplit_once(')').map(|x| x.1).unwrap_or("").split_whitespace().collect();
    let num = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    // f[0] = state (field 3): utime = field 14 → f[11], stime → f[12], threads = field 20 → f[17],
    // rss = field 24 → f[21]
    (num(21) * 4096, num(11) + num(12), num(17))
}

/// Number at the start of `s` (up to the next `,`, `}` or `]`).
fn leading_number(s: &str) -> Option<f64> {
    s.split([',', '}', ']']).next()?.trim().parse().ok()
}

/// Numeric value `"key":number` (first occurrence) in a JSON text from mpv.
fn json_number(json: &str, key: &str) -> Option<f64> {
    leading_number(json.split(&format!("\"{key}\":")).nth(1)?)
}

/// Seconds of already watched video still in the cache (start of the cached range → position).
fn cache_behind(m: &Mpv) -> f64 {
    let (Some(pos), Some(state)) = (m.get_f64("time-pos"), m.get_string("demuxer-cache-state")) else {
        return 0.;
    };
    // the cached range that contains the current position (JSON: "seekable-ranges":[{"start":…,"end":…}])
    state
        .split("\"start\":")
        .skip(1)
        .filter_map(|range| Some((leading_number(range)?, json_number(range, "end")?)))
        .find(|&(start, end)| start <= pos && pos <= end + 1.)
        .map_or(0., |(start, _)| pos - start)
}

/// What the interface knows, handed over with each measurement.
struct StatContext {
    redraws: u64,
    fullscreen: bool,
    /// Prints them to the terminal too.
    log: bool,
    /// Quality transcoded by the server, during Jellyfin playback.
    jellyfin: Option<Option<String>>,
    untitled: bool,
    shaders: String,
    audio_track: Option<String>,
    sound: Option<(crate::audio::Sound, String)>,
    spatial: bool,
}

/// Measures in the background: mpv, the graphics driver and the system all take their time.
#[derive(Default)]
pub(super) struct StatSampler {
    /// GPU usage measurement, opened the first time the statistics are shown.
    gpu: Option<Option<gpu::Gpu>>,
    prev: Option<StatSample>,
}

impl Player {
    /// The panel is opened: what was measured before says nothing about now.
    pub(super) fn restart_stats(&mut self) {
        if let Some(s) = &mut self.stat_sampler {
            s.prev = None;
        }
    }

    /// Asks for new statistics (about twice a second while they are displayed). They are
    /// measured in the background, unless the previous ones still are.
    pub(super) fn update_stats(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(m) = self.mpv.clone() else { return };
        let Some(mut sampler) = self.stat_sampler.take() else { return };
        let context = StatContext {
            redraws: self.redraws,
            fullscreen: window.is_fullscreen(),
            log: self.log_stats,
            jellyfin: self.jellyfin.as_ref().map(|j| j.transcoded.map(|q| q.label())),
            untitled: self.st.title.is_empty(),
            shaders: self.shaders_label(),
            audio_track: if self.jellyfin.is_some() {
                self.jellyfin_track_label(TrackKind::Audio)
            } else {
                self.tracks.iter().find(|t| t.kind == TrackKind::Audio && t.selected).map(|t| t.label.clone())
            },
            sound: self.sound_applied.clone(),
            spatial: self.spatial_available,
        };
        cx.spawn(async move |this, cx| {
            let measure = async move {
                let stats = sampler.sample(&m, &context);
                (sampler, stats)
            };
            let (sampler, stats) = cx.background_executor().spawn(measure).await;
            let _ = this.update(cx, |this, cx| {
                this.stat_sampler = Some(sampler);
                if let Some(stats) = stats {
                    this.stats = stats;
                    if this.show_stats {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

impl StatSampler {
    /// Nothing the first time: rates are between two measurements. (blocking)
    fn sample(&mut self, m: &Mpv, context: &StatContext) -> Option<Stats> {
        let now = Instant::now();
        let rs = m.render_stats();
        let (rss, cpu_ticks, threads) = proc_self();
        let redraws = context.redraws;
        let prev = self.prev.replace(StatSample { at: now, mpv_frames: rs.frames, redraws, cpu_ticks })?;
        let dt = (now - prev.at).as_secs_f64().max(1e-3);
        let per_s = |a: u64, b: u64| a.saturating_sub(b) as f64 / dt;
        let clk = 100.; // sysconf(_SC_CLK_TCK) is 100 on Linux

        let gs = |k: &str| m.get_string(k).unwrap_or_else(|| "—".into());
        let gf = |k: &str| m.get_f64(k);
        let gi = |k: &str| m.get_i64(k).unwrap_or(0);
        let hw = gs("hwdec-current");
        let gpu_line = match self.gpu.get_or_insert_with(gpu::Gpu::open) {
            None => tr("non mesurable", "not measurable").to_string(),
            Some(g) => {
                let u = g.sample();
                let mib = |b: u64| b as f64 / 1048576.;
                let mut parts = Vec::new();
                if let Some(sm) = u.process {
                    parts.push(trf!("lecteur {sm} %", "player {sm}%"));
                }
                parts.push(trf!("total {} %", "total {}%", u.total));
                if let Some(d) = u.decoder {
                    parts.push(trf!("décodeur vidéo {d} %", "video decoder {d}%"));
                }
                match (u.process_vram, u.vram) {
                    (Some(p), Some((used, tot))) => parts.push(trf!(
                        "VRAM {:.0} Mo (total {:.1}/{:.0} Go)",
                        "VRAM {:.0} MB (total {:.1}/{:.0} GB)",
                        mib(p),
                        mib(used) / 1024.,
                        mib(tot) / 1024.
                    )),
                    (None, Some((used, tot))) => parts.push(trf!(
                        "VRAM {:.1}/{:.0} Go",
                        "VRAM {:.1}/{:.0} GB",
                        mib(used) / 1024.,
                        mib(tot) / 1024.
                    )),
                    _ => {}
                }
                parts.join(" · ")
            }
        };

        // Playback: direct / transcoded / local file (never the URL: it contains the token)
        let playback = match &context.jellyfin {
            Some(Some(quality)) => {
                trf!("Transcodée par le serveur · {quality}", "Transcoded by the server · {quality}")
            }
            Some(None) => tr("Directe, sans transcodage", "Direct, no transcoding").into(),
            None if context.untitled => tr("Fichier local", "Local file").into(),
            None => trf!("Fichier local · {}", "Local file · {}", gs("filename")),
        };
        let fps = |f: f64| decimal(format!("{f:.3}").trim_end_matches('0').trim_end_matches('.').to_string());
        let video = trf!(
            "{} · {}×{} · {} i/s",
            "{} · {}×{} · {} fps",
            gs("video-format").to_uppercase(),
            gi("video-params/w"),
            gi("video-params/h"),
            fps(gf("container-fps").unwrap_or(0.))
        );
        // (Windows direct mode: mpv draws by itself, the size is the one of its window)
        let (out_w, out_h) =
            if rs.width > 0 { (rs.width as i64, rs.height as i64) } else { (gi("osd-width"), gi("osd-height")) };
        let output = format!("{out_w}×{out_h} · {}", context.shaders);
        let audio = format!(
            "{} → {}",
            context.audio_track.clone().unwrap_or_else(|| trf!(
                "{} {} canaux",
                "{} {} channels",
                gs("audio-codec-name"),
                gi("audio-params/channel-count")
            )),
            match gs("current-ao").as_str() {
                "pipewire" => "PipeWire".to_string(),
                "pulse" => "PulseAudio".to_string(),
                "alsa" => "ALSA".to_string(),
                other => other.to_string(),
            }
        );
        // what the "Son" setting does to this track ("5.1(side) → casque spatialisé · nuit")
        let sound = match &context.sound {
            Some((sound, layout)) if !layout.is_empty() => {
                let af = crate::audio::filters(*sound, layout, context.spatial);
                let mut parts: Vec<&str> = Vec::new();
                for (filter, what) in [
                    ("sofalizer", tr("casque spatialisé", "spatialized headphones")),
                    ("pan=", tr("dialogues renforcés", "boosted dialogue")),
                    ("acompressor", tr("mode nuit", "night mode")),
                    ("loudnorm", tr("normalisé", "normalized")),
                ] {
                    if af.contains(filter) {
                        parts.push(what);
                    }
                }
                format!(
                    "{layout} → {}",
                    if parts.is_empty() { tr("sans traitement", "no processing").into() } else { parts.join(" · ") }
                )
            }
            _ => "—".into(),
        };
        let frames = gi("estimated-frame-number").max(rs.frames as i64);
        let dropped = gi("frame-drop-count") + gi("decoder-frame-drop-count");
        let rate = gf("video-bitrate").unwrap_or(0.) + gf("audio-bitrate").unwrap_or(0.);
        let decoding = if hw == "no" || hw == "—" {
            tr("décodage logiciel", "software decoding").to_string()
        } else {
            trf!("décodage {}", "{} decoding", hw.trim_end_matches("-copy").to_uppercase())
        };
        let gpu = format!("{gpu_line} · {decoding}");

        let mut v: Stats = vec![
            (tr("Lecture", "Playback"), playback),
            (tr("Vidéo", "Video"), video),
            (tr("Sortie", "Output"), output),
            ("Audio", audio),
            (tr("Son", "Sound"), sound),
            (
                tr("Images perdues", "Dropped frames"),
                trf!("{dropped} sur {}", "{dropped} of {}", thousands(frames.max(0) as u32)),
            ),
            (tr("Débit", "Bitrate"), if rate > 0. { fmt_rate(rate) } else { "—".into() }),
            (
                "Cache",
                trf!(
                    "{:.0} s en avance · {:.0} s en arrière",
                    "{:.0} s ahead · {:.0} s behind",
                    gf("demuxer-cache-duration").unwrap_or(0.),
                    cache_behind(m)
                ),
            ),
            ("GPU", gpu),
            (
                "RAM / CPU",
                trf!(
                    "{:.0} Mo · {:.0} % · {} threads",
                    "{:.0} MB · {:.0}% · {} threads",
                    rss as f64 / 1048576.,
                    per_s(cpu_ticks, prev.cpu_ticks) / clk * 100.,
                    threads
                ),
            ),
        ];
        if context.log {
            // extra technical details, in the terminal only
            v.push((tr("Moteur", "Engine"), m.backend()));
            v.push((
                tr("Rendu mpv", "mpv rendering"),
                trf!(
                    "rendu+synchro {:.1} ms · présentation {:.1} ms · {:.1} img/s · interface {:.1} redessins/s",
                    "render+sync {:.1} ms · present {:.1} ms · {:.1} fps · interface {:.1} redraws/s",
                    rs.render_ms,
                    rs.copy_ms,
                    per_s(rs.frames, prev.mpv_frames),
                    per_s(redraws, prev.redraws)
                ),
            ));
        }
        if cfg!(debug_assertions) {
            v.push(("Build", tr("debug (lent : utilise --release)", "debug (slow: use --release)").into()));
        }
        if context.log {
            let keys = [
                tr("Lecture", "Playback"),
                tr("Moteur", "Engine"),
                tr("Son", "Sound"),
                tr("Images perdues", "Dropped frames"),
                "GPU",
                "RAM / CPU",
                tr("Rendu mpv", "mpv rendering"),
            ];
            let line: Vec<String> =
                v.iter().filter(|(k, _)| keys.contains(k)).map(|(k, val)| format!("{k}: {val}")).collect();
            eprintln!("[stats] fullscreen={} | {}", context.fullscreen, line.join(" | "));
        }
        Some(v)
    }
}
