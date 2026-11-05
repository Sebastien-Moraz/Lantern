//! Mise en forme des durées, vitesses et débits.

pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

pub fn fmt_speed(s: f64) -> String {
    if (s - 1.).abs() < 1e-3 { "Normale".into() } else { format!("{s}×") }
}

pub fn fmt_rate(bits_per_s: f64) -> String {
    if bits_per_s >= 1e6 { format!("{:.1} Mb/s", bits_per_s / 1e6) } else { format!("{:.0} kb/s", bits_per_s / 1e3) }
}
