//! Statistiques : mesures de mpv, du rendu, du GPU et du processus.

use super::*;

/// Échantillon précédent, pour calculer des débits (images/s, CPU…).
pub(super) struct StatSample {
    at: Instant,
    mpv_frames: u64,
    redraws: u64,
    cpu_ticks: u64,
}

/// Lit RSS (octets), temps CPU (ticks) et nombre de threads de notre processus.
fn proc_self() -> (u64, u64, u64) {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    // les champs après le nom du processus « (…) »
    let f: Vec<&str> = stat.rsplit_once(')').map(|x| x.1).unwrap_or("").split_whitespace().collect();
    let num = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    // f[0] = état (champ 3) : utime = champ 14 → f[11], stime → f[12], threads = champ 20 → f[17], rss = champ 24 → f[21]
    (num(21) * 4096, num(11) + num(12), num(17))
}

/// Nombre au début de `s` (jusqu'au prochain `,`, `}` ou `]`).
fn leading_number(s: &str) -> Option<f64> {
    s.split([',', '}', ']']).next()?.trim().parse().ok()
}

/// Valeur numérique `"clé":nombre` (première occurrence) dans un texte JSON de mpv.
fn json_number(json: &str, key: &str) -> Option<f64> {
    leading_number(json.split(&format!("\"{key}\":")).nth(1)?)
}

/// Secondes de vidéo déjà vue encore en cache (début de la plage en cache → position).
fn cache_behind(m: &Mpv) -> f64 {
    let (Some(pos), Some(state)) = (m.get_f64("time-pos"), m.get_string("demuxer-cache-state")) else {
        return 0.;
    };
    // la plage en cache qui contient la position actuelle (JSON : "seekable-ranges":[{"start":…,"end":…}])
    state
        .split("\"start\":")
        .skip(1)
        .filter_map(|range| Some((leading_number(range)?, json_number(range, "end")?)))
        .find(|&(start, end)| start <= pos && pos <= end + 1.)
        .map_or(0., |(start, _)| pos - start)
}

impl Player {
    /// Recalcule les statistiques (environ deux fois par seconde quand elles sont affichées).
    pub(super) fn update_stats(&mut self, window: &Window) {
        let Some(m) = &self.mpv else { return };
        let now = Instant::now();
        let rs = m.render_stats();
        let (rss, cpu_ticks, threads) = proc_self();
        let prev =
            self.stat_sample.replace(StatSample { at: now, mpv_frames: rs.frames, redraws: self.redraws, cpu_ticks });
        let Some(prev) = prev else { return };
        let dt = (now - prev.at).as_secs_f64().max(1e-3);
        let per_s = |a: u64, b: u64| a.saturating_sub(b) as f64 / dt;
        let clk = 100.; // sysconf(_SC_CLK_TCK) vaut 100 sous Linux

        let gs = |k: &str| m.get_string(k).unwrap_or_else(|| "—".into());
        let gf = |k: &str| m.get_f64(k);
        let gi = |k: &str| m.get_i64(k).unwrap_or(0);
        let hw = gs("hwdec-current");
        let gpu_line = match self.gpu.get_or_insert_with(gpu::Gpu::open) {
            None => "non mesurable".to_string(),
            Some(g) => {
                let u = g.sample();
                let mo = |b: u64| b as f64 / 1048576.;
                let mut parts = Vec::new();
                if let Some(sm) = u.process {
                    parts.push(format!("lecteur {sm} %"));
                }
                parts.push(format!("total {} %", u.total));
                if let Some(d) = u.decoder {
                    parts.push(format!("décodeur vidéo {d} %"));
                }
                match (u.process_vram, u.vram) {
                    (Some(p), Some((used, tot))) => parts.push(format!(
                        "VRAM {:.0} Mo (total {:.1}/{:.0} Go)",
                        mo(p),
                        mo(used) / 1024.,
                        mo(tot) / 1024.
                    )),
                    (None, Some((used, tot))) => {
                        parts.push(format!("VRAM {:.1}/{:.0} Go", mo(used) / 1024., mo(tot) / 1024.))
                    }
                    _ => {}
                }
                parts.join(" · ")
            }
        };
        let _ = window;

        // Lecture : directe / transcodée / fichier local (jamais l'URL : elle contient le jeton)
        let playback = match &self.jellyfin {
            Some(j) => match j.transcoded {
                Some(q) => format!("Transcodée par le serveur · {}", q.label()),
                None => "Directe, sans transcodage".into(),
            },
            None if self.st.title.is_empty() => "Fichier local".into(),
            None => format!("Fichier local · {}", gs("filename")),
        };
        let fps = |f: f64| format!("{f:.3}").trim_end_matches('0').trim_end_matches('.').replace('.', ",");
        let video = format!(
            "{} · {}×{} · {} i/s",
            gs("video-format").to_uppercase(),
            gi("video-params/w"),
            gi("video-params/h"),
            fps(gf("container-fps").unwrap_or(0.))
        );
        let output = format!("{}×{} · {}", rs.width, rs.height, self.shaders_label());
        let audio_track = if self.jellyfin.is_some() {
            self.jellyfin_track_label(TrackKind::Audio)
        } else {
            self.tracks.iter().find(|t| t.kind == TrackKind::Audio && t.selected).map(|t| t.label.clone())
        };
        let audio = format!(
            "{} → {}",
            audio_track.unwrap_or_else(|| format!(
                "{} {} canaux",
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
        let frames = gi("estimated-frame-number").max(rs.frames as i64);
        let dropped = gi("frame-drop-count") + gi("decoder-frame-drop-count");
        let rate = gf("video-bitrate").unwrap_or(0.) + gf("audio-bitrate").unwrap_or(0.);
        let decoding = if hw == "no" || hw == "—" {
            "décodage logiciel".to_string()
        } else {
            format!("décodage {}", hw.trim_end_matches("-copy").to_uppercase())
        };
        let gpu = format!("{gpu_line} · {decoding}");

        let mut v: Vec<(&'static str, String)> = vec![
            ("Lecture", playback),
            ("Vidéo", video),
            ("Sortie", output),
            ("Audio", audio),
            ("Images perdues", format!("{dropped} sur {}", thousands(frames.max(0) as u32))),
            ("Débit", if rate > 0. { fmt_rate(rate) } else { "—".into() }),
            (
                "Cache",
                format!(
                    "{:.0} s en avance · {:.0} s en arrière",
                    gf("demuxer-cache-duration").unwrap_or(0.),
                    cache_behind(m)
                ),
            ),
            ("GPU", gpu),
            (
                "RAM / CPU",
                format!(
                    "{:.0} Mo · {:.0} % · {} threads",
                    rss as f64 / 1048576.,
                    per_s(cpu_ticks, prev.cpu_ticks) / clk * 100.,
                    threads
                ),
            ),
        ];
        if self.log_stats {
            // détails techniques en plus, dans le terminal seulement
            v.push(("Moteur", m.backend()));
            v.push((
                "Rendu mpv",
                format!(
                    "rendu+synchro {:.1} ms · présentation {:.1} ms · {:.1} img/s · interface {:.1} redessins/s",
                    rs.render_ms,
                    rs.copy_ms,
                    per_s(rs.frames, prev.mpv_frames),
                    per_s(self.redraws, prev.redraws)
                ),
            ));
        }
        if cfg!(debug_assertions) {
            v.push(("Build", "debug (lent : utilise --release)".into()));
        }
        if self.log_stats {
            let keys = ["Lecture", "Moteur", "Images perdues", "GPU", "RAM / CPU", "Rendu mpv"];
            let line: Vec<String> =
                v.iter().filter(|(k, _)| keys.contains(k)).map(|(k, val)| format!("{k}: {val}")).collect();
            eprintln!("[stats] fullscreen={} | {}", window.is_fullscreen(), line.join(" | "));
        }
        self.stats = v;
    }
}
