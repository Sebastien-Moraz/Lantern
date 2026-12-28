//! Looks for a newer release of Lantern on GitHub and, when the user asks for it, installs
//! it in place of this one.
//!
//! The download is written next to the installed file, and nothing is unpacked or replaced
//! before its SHA-256 matches the release's `SHA256SUMS.txt`. Three installations are known:
//! the AppImage, the executable of the Linux archive, and the folder of the Windows archive.
//! Any other release or computer only gets the link to the page of the release.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::i18n::tr;

/// Version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const LATEST: &str = "https://api.github.com/repos/Sebastien-Moraz/Lantern/releases/latest";

/// Name of the checksums among the files of a release.
const SUMS: &str = "SHA256SUMS.txt";
/// Largest file accepted, downloaded or unpacked.
const MAX_SIZE: u64 = 250 * 1024 * 1024;
/// Start of the name of the temporary files, written next to what they replace.
const TEMP_PREFIX: &str = ".lantern-update-";
/// Given to the new version: the process it takes over from.
const RESTARTED_FROM: &str = "LANTERN_RESTARTED_FROM";

/// What GitHub says of a release (the fields used here).
#[derive(Deserialize, Debug)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize, Debug)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// How Lantern was installed, hence the file of the release that updates it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)] // (each system only builds its own)
enum Kind {
    AppImage,
    LinuxArchive,
    WindowsArchive,
}

impl Kind {
    /// Name of its file among those of the release.
    fn asset(self, version: &str) -> String {
        match self {
            Kind::AppImage => format!("Lantern-{version}-x86_64.AppImage"),
            Kind::LinuxArchive => format!("Lantern-{version}-linux-x86_64.tar.gz"),
            Kind::WindowsArchive => format!("Lantern-{version}-windows-x86_64.zip"),
        }
    }
}

/// The installed file an update replaces: the AppImage or the executable.
#[derive(Clone, Debug, PartialEq)]
struct Target {
    kind: Kind,
    path: PathBuf,
}

/// What is needed to install a release.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    target: Target,
    name: String,
    url: String,
    sums_url: String,
}

/// Outcome of a check.
#[derive(Clone, Debug, PartialEq)]
pub enum Check {
    UpToDate,
    /// A newer version, the page to get it from, and how to install it when that is possible
    /// from here.
    Available {
        version: String,
        url: String,
        package: Option<Package>,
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

/// Reads GitHub's description of the latest release. `target`: the installation to update.
fn evaluate(current: &str, json: &str, target: Option<Target>) -> Check {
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
    let version = tag.strip_prefix('v').unwrap_or(tag).to_string();
    let package = target.and_then(|t| package(&release.assets, &version, t));
    Check::Available { version, url: release.html_url, package }
}

/// The file of the release for this installation, with its checksums. `None` if either is
/// missing or not served over HTTPS.
fn package(assets: &[Asset], version: &str, target: Target) -> Option<Package> {
    let url = |name: &str| {
        let url = &assets.iter().find(|a| a.name == name)?.browser_download_url;
        is_https(url).then(|| url.clone())
    };
    let name = target.kind.asset(version);
    Some(Package { url: url(&name)?, sums_url: url(SUMS)?, name, target })
}

fn is_https(url: &str) -> bool {
    url.starts_with("https://")
}

/// This installation, `None` if no file of the releases can update it.
fn installed() -> Option<Target> {
    // (the only architecture of the releases)
    if !cfg!(target_arch = "x86_64") {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    #[cfg(target_os = "linux")]
    {
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        linux_target(var("APPIMAGE"), var("APPDIR"), exe)
    }
    #[cfg(windows)]
    {
        Some(Target { kind: Kind::WindowsArchive, path: exe })
    }
}

/// The AppImage if Lantern runs from one, otherwise its executable. Links are followed: the
/// file is replaced, not the link.
#[cfg(target_os = "linux")]
fn linux_target(appimage: Option<PathBuf>, appdir: Option<PathBuf>, exe: PathBuf) -> Option<Target> {
    // Started by another program that is itself an AppImage, Lantern inherits these
    // variables: that program must not be the one replaced. Fail closed if APPDIR is
    // absent or empty.
    let inside = appdir
        .filter(|d| !d.as_os_str().is_empty())
        .is_some_and(|dir| exe.starts_with(dir.canonicalize().unwrap_or(dir)));
    let appimage = appimage.filter(|p| inside && p.is_file());
    let (kind, path) = match appimage {
        Some(path) => (Kind::AppImage, path),
        None => (Kind::LinuxArchive, exe),
    };
    // (an executable already replaced or deleted has no path any more)
    let path = path.canonicalize().ok().filter(|p| p.is_file())?;
    Some(Target { kind, path })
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
            Ok(json) => evaluate(VERSION, &json, installed()),
            Err(_) => Check::Offline,
        },
        Err(ureq::Error::StatusCode(404)) => Check::NoRelease,
        Err(ureq::Error::StatusCode(_)) => Check::Failed,
        Err(_) => Check::Offline,
    }
}

/// Where an installation stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Bytes received, out of the total when the server gives it.
    Downloading {
        done: u64,
        total: Option<u64>,
    },
    Verifying,
    Installing,
}

impl Progress {
    /// Sentence shown to the user.
    pub fn message(&self) -> String {
        let mb = |bytes: u64| bytes / 1_000_000;
        match *self {
            Progress::Downloading { done, total: Some(total) } => {
                trf!("Téléchargement… {} Mo sur {}", "Downloading… {} MB of {}", mb(done), mb(total))
            }
            Progress::Downloading { done, total: None } => {
                trf!("Téléchargement… {} Mo", "Downloading… {} MB", mb(done))
            }
            Progress::Verifying => tr("Vérification du fichier…", "Verifying the file…").into(),
            Progress::Installing => tr("Installation…", "Installing…").into(),
        }
    }

    /// Part of the work done, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        match *self {
            Progress::Downloading { done, total: Some(total) } if total > 0 => done as f32 / total as f32,
            Progress::Downloading { .. } => 0.,
            Progress::Verifying | Progress::Installing => 1.,
        }
    }
}

/// Downloads, verifies and installs a release; `progress` is told of each step. Returns the
/// file to start, or the reason of the failure, for the user; nothing is changed then.
/// Blocking: to run off the interface's thread.
pub fn install(package: &Package, progress: impl Fn(Progress)) -> Result<PathBuf, String> {
    let target = &package.target;
    let dir = target.path.parent().ok_or_else(|| not_writable(&target.path))?;
    remove_stale_temps(dir);
    // (first, so that a folder that cannot be written to is known before the download)
    let (temp, mut file) = Temp::create(dir, "download").map_err(|e| write_error(dir, &e))?;
    progress(Progress::Downloading { done: 0, total: None });

    let agent: ureq::Agent = ureq::Agent::config_builder()
        // (redirections included)
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(60)))
        .user_agent(format!("Lantern/{VERSION}"))
        .build()
        .into();
    let mut sums = String::new();
    let (mut body, _) = open(&agent, &package.sums_url, 1024 * 1024)?;
    body.read_to_string(&mut sums).map_err(|e| interrupted(&e))?;
    let expected = checksum(&sums, &package.name).ok_or_else(|| {
        tr("La somme de contrôle de la mise à jour est introuvable.", "The checksum of the update is missing.")
            .to_string()
    })?;

    // (one byte more than allowed: `receive` then refuses the file, instead of cutting it)
    let (mut body, total) = open(&agent, &package.url, MAX_SIZE + 1)?;
    receive(&mut body, &mut file, total, MAX_SIZE, &progress)?;
    file.sync_all().map_err(|e| write_error(dir, &e))?;
    drop(file);

    progress(Progress::Verifying);
    verify(&temp.0, &expected)?;

    progress(Progress::Installing);
    apply(target, dir, temp)?;
    Ok(target.path.clone())
}

/// Puts the verified file `temp` in place.
#[cfg(target_os = "linux")]
fn apply(target: &Target, dir: &Path, temp: Temp) -> Result<(), String> {
    let new = match target.kind {
        Kind::AppImage => temp,
        _ => extract_tar(&temp.0, dir)?,
    };
    replace(new, &target.path).map_err(|e| write_error(dir, &e))
}

#[cfg(windows)]
fn apply(target: &Target, dir: &Path, temp: Temp) -> Result<(), String> {
    swap(extract_zip(&temp.0, dir, &target.path)?).map_err(|e| write_error(dir, &e))
}

/// Starts the installed version `exe`, on its own: this one must then quit.
pub fn relaunch(exe: &Path) -> io::Result<()> {
    use std::process::{Command, Stdio};
    let mut command = Command::new(exe);
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.env(RESTARTED_FROM, std::process::id().to_string());
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // those of the running AppImage: the new one sets its own
        for var in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
            command.env_remove(var);
        }
        // own session, and the signals blocked by `install_handlers` delivered again
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                let mut none: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut none);
                libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
                Ok(())
            });
        }
    }
    command.spawn().map(drop)
}

/// Started by `relaunch`: waits (a few seconds at most) for the previous version to end, as it
/// still holds the media keys. Call at the very start of `main`, before any other thread
/// is created (modifies the environment).
#[cfg(target_os = "linux")]
pub fn wait_for_previous() {
    let Some(pid) = std::env::var(RESTARTED_FROM).ok().and_then(|p| p.parse::<u32>().ok()) else { return };
    unsafe { std::env::remove_var(RESTARTED_FROM) };
    let process = PathBuf::from(format!("/proc/{pid}"));
    let start = Instant::now();
    while process.exists() && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Deletes what the last update left next to the executable: Windows cannot delete the files
/// of a program that is running. Blocking: retries while the previous version ends.
#[cfg(windows)]
pub fn remove_old_files() {
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    let start = Instant::now();
    while !remove_old(dir, &exe) && start.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

// ------------------------------------------------------------ download

/// Starts the download of `url`, of `limit` bytes at most: its content, and its size if known.
fn open(agent: &ureq::Agent, url: &str, limit: u64) -> Result<(impl Read + use<>, Option<u64>), String> {
    if !is_https(url) {
        return Err(tr(
            "Adresse de téléchargement refusée (HTTPS exigé).",
            "Download address refused (HTTPS required).",
        )
        .into());
    }
    // (compressed on the way, the announced size would not be that of the file)
    let response = agent.get(url).header("Accept-Encoding", "identity").call().map_err(|e| match e {
        ureq::Error::StatusCode(code) => {
            trf!("GitHub a refusé le téléchargement ({code}).", "GitHub refused the download ({code}).")
        }
        e => interrupted(&e),
    })?;
    let body = response.into_body();
    let total = body.content_length();
    Ok((body.into_with_config().limit(limit).reader(), total))
}

/// Copies `body` into `file`, `max` bytes at most, telling `progress` now and then.
fn receive(
    body: &mut impl Read,
    file: &mut impl Write,
    total: Option<u64>,
    max: u64,
    progress: &impl Fn(Progress),
) -> Result<(), String> {
    let too_large = || tr("Le fichier de mise à jour est trop gros.", "The update file is too large.").to_string();
    if total.is_some_and(|t| t > max) {
        return Err(too_large());
    }
    let mut buffer = vec![0; 64 * 1024];
    let mut done = 0;
    let mut told: Option<Instant> = None;
    loop {
        let n = match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(interrupted(&e)),
        };
        done += n as u64;
        if done > max {
            return Err(too_large());
        }
        file.write_all(&buffer[..n])
            .map_err(|e| trf!("Écriture de la mise à jour impossible : {e}", "Could not write the update: {e}"))?;
        if told.is_none_or(|t| t.elapsed() >= Duration::from_millis(100)) {
            told = Some(Instant::now());
            progress(Progress::Downloading { done, total });
        }
    }
    Ok(())
}

/// SHA-256 of the file `name` in a list written by `sha256sum`, in lowercase.
fn checksum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, rest) = line.trim_end().split_at_checked(64)?;
        // ("*": file read in binary mode)
        let file = rest.strip_prefix("  ").or_else(|| rest.strip_prefix(" *"))?;
        (file == name && sum.bytes().all(|b| b.is_ascii_hexdigit())).then(|| sum.to_ascii_lowercase())
    })
}

/// Fails unless `expected` is the SHA-256 of the file.
fn verify(path: &Path, expected: &str) -> Result<(), String> {
    let unreadable = |e: io::Error| trf!("Mise à jour illisible : {e}", "Unreadable update: {e}");
    let mut file = File::open(path).map_err(unreadable)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => hash.update(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(unreadable(e)),
        }
    }
    let actual: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if actual == expected {
        return Ok(());
    }
    Err(tr(
        "Le fichier téléchargé est corrompu (somme de contrôle différente) : rien n'a été installé.",
        "The downloaded file is corrupted (checksum mismatch): nothing was installed.",
    )
    .into())
}

fn interrupted(error: &dyn std::fmt::Display) -> String {
    trf!("Téléchargement interrompu : {error}", "Download interrupted: {error}")
}

// ------------------------------------------------------------ files

/// A temporary file, deleted when dropped (once renamed, there is nothing left to delete).
struct Temp(PathBuf);

impl Temp {
    fn create(dir: &Path, role: &str) -> io::Result<(Temp, File)> {
        let path = dir.join(format!("{TEMP_PREFIX}{}-{role}", std::process::id()));
        // (left by an earlier process of the same number)
        let _ = fs::remove_file(&path);
        // (`create_new`: never through a link)
        let file = OpenOptions::new().write(true).create_new(true).open(&path)?;
        Ok((Temp(path), file))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Deletes the temporary files of an installation that was cut short (power cut, `kill`). The
/// recent ones may belong to another Lantern, installing right now.
fn remove_stale_temps(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with(TEMP_PREFIX);
        let age = || SystemTime::now().duration_since(entry.metadata().ok()?.modified().ok()?).ok();
        if ours && age().is_some_and(|a| a > Duration::from_secs(3600)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn not_writable(dir: &Path) -> String {
    trf!(
        "Lantern ne peut pas modifier {} : installe la mise à jour comme tu as installé Lantern (gestionnaire de paquets…).",
        "Lantern cannot modify {}: install the update the way you installed Lantern (package manager…).",
        dir.display()
    )
}

fn write_error(dir: &Path, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => not_writable(dir),
        _ => trf!("Installation impossible : {error}", "Could not install: {error}"),
    }
}

fn bad_archive(error: &dyn std::fmt::Display) -> String {
    trf!("Archive de mise à jour illisible : {error}", "Unreadable update archive: {error}")
}

fn missing_entry(name: &str) -> String {
    trf!("{name} est absent de l'archive de mise à jour.", "{name} is missing from the update archive.")
}

/// Is `path`, in an archive, the file `name` at its root or in its only folder?
fn is_entry(path: &Path, name: &str) -> bool {
    let mut parts = path.components().filter(|c| *c != Component::CurDir);
    let last = match (parts.next(), parts.next()) {
        (Some(file), None) => file,
        (Some(Component::Normal(_)), Some(file)) => file,
        _ => return false,
    };
    parts.next().is_none() && last == Component::Normal(name.as_ref())
}

/// Unpacks one file of an archive into a temporary one.
fn unpack(mut content: impl Read, size: u64, dir: &Path, role: &str) -> Result<Temp, String> {
    let too_large = || bad_archive(&tr("fichier trop gros", "file too large"));
    if size > MAX_SIZE {
        return Err(too_large());
    }
    let (temp, mut file) = Temp::create(dir, role).map_err(|e| write_error(dir, &e))?;
    // (the announced size may be wrong)
    let written = io::copy(&mut (&mut content).take(MAX_SIZE + 1), &mut file).map_err(|e| bad_archive(&e))?;
    if written > MAX_SIZE {
        return Err(too_large());
    }
    file.sync_all().map_err(|e| write_error(dir, &e))?;
    Ok(temp)
}

/// Unpacks the executable of the Linux archive into a temporary file of `dir`.
#[cfg(target_os = "linux")]
fn extract_tar(archive: &Path, dir: &Path) -> Result<Temp, String> {
    let file = File::open(archive).map_err(|e| bad_archive(&e))?;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for entry in archive.entries().map_err(|e| bad_archive(&e))? {
        let entry = entry.map_err(|e| bad_archive(&e))?;
        let wanted = entry.header().entry_type().is_file() && entry.path().is_ok_and(|p| is_entry(&p, "lantern"));
        if wanted {
            let size = entry.size();
            return unpack(entry, size, dir, "lantern");
        }
    }
    Err(missing_entry("lantern"))
}

/// Puts `new` in place of `target`, in one step: at any time, `target` is a whole file.
#[cfg(target_os = "linux")]
fn replace(new: Temp, target: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&new.0, fs::Permissions::from_mode(0o755))?;
    fs::rename(&new.0, target)
}

/// Files of the Windows archive: the executable, then what it needs next to it.
#[cfg(any(windows, test))]
const WINDOWS_FILES: [&str; 3] = ["lantern.exe", "libmpv-2.dll", "libunwind.dll"];

/// Unpacks the files of the Windows archive into temporary files of `dir`, each with the one
/// it replaces (`exe` for the executable, which may have been renamed).
#[cfg(any(windows, test))]
fn extract_zip(archive: &Path, dir: &Path, exe: &Path) -> Result<Vec<(Temp, PathBuf)>, String> {
    let file = File::open(archive).map_err(|e| bad_archive(&e))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| bad_archive(&e))?;
    let mut files = Vec::new();
    for name in WINDOWS_FILES {
        let target = if name == WINDOWS_FILES[0] { exe.to_path_buf() } else { dir.join(name) };
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| bad_archive(&e))?;
            if entry.is_file() && entry.enclosed_name().is_some_and(|p| is_entry(&p, name)) {
                let size = entry.size();
                files.push((unpack(entry, size, dir, name)?, target));
                break;
            }
        }
        if files.is_empty() {
            return Err(missing_entry(name));
        }
    }
    Ok(files)
}

/// Puts each new file in place of its target. Windows neither overwrites nor deletes a file in
/// use, but lets it be renamed: the current ones become `*.old`, deleted at the next start.
/// If one cannot be replaced, all are put back.
#[cfg(any(windows, test))]
fn swap(files: Vec<(Temp, PathBuf)>) -> io::Result<()> {
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    for (new, target) in files {
        let result = set_aside(&target).and_then(|old| {
            done.push((target.clone(), old));
            fs::rename(&new.0, &target)
        });
        if let Err(e) = result {
            for (target, old) in done.into_iter().rev() {
                let _ = fs::remove_file(&target);
                if let Some(old) = old {
                    let _ = fs::rename(old, target);
                }
            }
            return Err(e);
        }
    }
    Ok(())
}

/// Renames `target` to `*.old`; returns its new name, `None` if there was no such file.
#[cfg(any(windows, test))]
fn set_aside(target: &Path) -> io::Result<Option<PathBuf>> {
    if !target.exists() {
        return Ok(None);
    }
    let named = |suffix: &str| {
        let mut name = target.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    // (the previous one may still be in use by another Lantern)
    let free = |p: &PathBuf| !p.exists() || fs::remove_file(p).is_ok();
    let old = std::iter::once(named(".old"))
        .chain((1..10).map(|i| named(&format!(".{i}.old"))))
        .find(free)
        .ok_or(io::ErrorKind::AlreadyExists)?;
    fs::rename(target, &old)?;
    Ok(Some(old))
}

/// Deletes the `*.old` files of `set_aside`, and only those: the folder may hold files of the
/// user. `false` if some could not be deleted.
#[cfg(any(windows, test))]
fn remove_old(dir: &Path, exe: &Path) -> bool {
    let exe = exe.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ours = |file: &str| {
        let file = file.to_lowercase();
        WINDOWS_FILES.into_iter().chain([exe.as_str()]).filter(|n| !n.is_empty()).any(|name| {
            let number = file.strip_prefix(name).and_then(|rest| rest.strip_suffix(".old"));
            number.is_some_and(|n| {
                n.is_empty() || n.strip_prefix('.').is_some_and(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit())
            })
        })
    };
    let mut clean = true;
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if ours(&entry.file_name().to_string_lossy()) {
            clean &= fs::remove_file(entry.path()).is_ok();
        }
    }
    clean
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
            evaluate("0.2.0", &release("v0.3.0", false, false), None),
            Check::Available {
                version: "0.3.0".into(),
                url: "https://github.com/o/r/releases/tag/v0.3.0".into(),
                package: None,
            }
        );
        assert_eq!(evaluate("0.2.0", &release("v0.2.0", false, false), None), Check::UpToDate);
    }

    #[test]
    fn ignores_drafts_and_prereleases() {
        assert_eq!(evaluate("0.2.0", &release("v0.3.0", true, false), None), Check::NoRelease);
        assert_eq!(evaluate("0.2.0", &release("v0.3.0", false, true), None), Check::NoRelease);
    }

    #[test]
    fn rejects_unreadable_answers() {
        for json in ["", "[]", "{}", r#"{"tag_name":"v1.0.0"}"#] {
            assert_eq!(evaluate("0.2.0", json, None), Check::Failed, "{json}");
        }
        assert_eq!(evaluate("0.2.0", &release("latest", false, false), None), Check::Failed);
    }

    const VERSION_ASSETS: [&str; 4] = [
        "Lantern-0.3.0-x86_64.AppImage",
        "Lantern-0.3.0-linux-x86_64.tar.gz",
        "Lantern-0.3.0-windows-x86_64.zip",
        "SHA256SUMS.txt",
    ];

    /// The package found for `kind` in a release made of `names`, served by `scheme`.
    fn package_of(kind: Kind, names: &[&str], scheme: &str) -> Option<Package> {
        let assets: Vec<_> = names
            .iter()
            .map(
                |n| serde_json::json!({ "name": n, "browser_download_url": format!("{scheme}://host/{n}"), "size": 1 }),
            )
            .collect();
        let json = serde_json::json!({
            "tag_name": "v0.3.0", "html_url": "https://github.com/o/r/releases/tag/v0.3.0", "assets": assets,
        });
        let target = Target { kind, path: "/opt/lantern".into() };
        match evaluate("0.2.0", &json.to_string(), Some(target)) {
            Check::Available { package, .. } => package,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn picks_the_file_of_the_installation() {
        for (kind, name) in [Kind::AppImage, Kind::LinuxArchive, Kind::WindowsArchive].into_iter().zip(VERSION_ASSETS) {
            let p = package_of(kind, &VERSION_ASSETS, "https").unwrap();
            assert_eq!(p.name, name);
            assert_eq!(p.url, format!("https://host/{name}"));
            assert_eq!(p.sums_url, "https://host/SHA256SUMS.txt");
        }
    }

    #[test]
    fn offers_no_install_without_file_checksums_or_https() {
        assert_eq!(package_of(Kind::AppImage, &VERSION_ASSETS[1..], "https"), None);
        assert_eq!(package_of(Kind::AppImage, &VERSION_ASSETS[..3], "https"), None);
        assert_eq!(package_of(Kind::AppImage, &VERSION_ASSETS, "http"), None);
    }

    #[test]
    fn never_downloads_without_https() {
        let agent = ureq::Agent::new_with_defaults();
        for url in ["http://127.0.0.1:1/f", "file:///etc/passwd", "ftp://host/f", ""] {
            let error = open(&agent, url, 10).err().unwrap();
            assert!(error.contains("HTTPS"), "{url}: {error}");
        }
    }

    #[test]
    fn reads_checksums() {
        let (a, b) = ("a".repeat(64), "B1".repeat(32));
        let sums = format!("{a}  one.zip\r\n{b} *two.zip\nshort  three.zip\n{}  four.zip\n", "z".repeat(64));
        assert_eq!(checksum(&sums, "one.zip"), Some(a));
        assert_eq!(checksum(&sums, "two.zip"), Some("b1".repeat(32)));
        for missing in ["three.zip", "four.zip", "zip", "", "ne.zip"] {
            assert_eq!(checksum(&sums, missing), None, "{missing}");
        }
        assert_eq!(checksum(&"é".repeat(70), "x"), None);
    }

    #[test]
    fn limits_the_size_of_the_download() {
        let receive = |total, max| {
            let mut out = Vec::new();
            receive(&mut &[7u8; 100][..], &mut out, total, max, &|_| ()).map(|_| out.len())
        };
        assert_eq!(receive(Some(100), 100), Ok(100));
        assert!(receive(Some(101), 100).is_err());
        // (size not announced, or wrong)
        assert!(receive(None, 99).is_err());
        assert!(receive(Some(10), 99).is_err());
    }

    /// A new folder, deleted at the end of the test.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let dir = std::env::temp_dir().join(format!("lantern-update-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir.canonicalize().unwrap())
        }

        fn file(&self, name: &str, content: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, content).unwrap();
            path
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> =
                fs::read_dir(&self.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn verifies_the_checksum() {
        let dir = Dir::new("verify");
        let file = dir.file("f", "abc");
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(verify(&file, good), Ok(()));
        assert!(verify(&file, &good.replace('b', "c")).is_err());
        assert!(verify(&file, "").is_err());
        assert!(verify(&dir.0.join("missing"), good).is_err());
    }

    #[test]
    fn finds_only_the_expected_entries() {
        for good in ["lantern", "./lantern", "lantern-0.3.0-linux-x86_64/lantern"] {
            assert!(is_entry(Path::new(good), "lantern"), "{good}");
        }
        for bad in
            ["", "/lantern", "../lantern", "a/../lantern", "a/b/lantern", "lantern/", "lantern/README", "a/lantern2"]
        {
            // ("lantern/" is a folder, which the type of the entry tells)
            assert!(bad == "lantern/" || !is_entry(Path::new(bad), "lantern"), "{bad}");
        }
    }

    #[cfg(target_os = "linux")]
    fn tar_gz(dir: &Dir, entries: &[(&str, tar::EntryType, &str)]) -> PathBuf {
        let path = dir.0.join("update.tar.gz");
        let gz = flate2::write::GzEncoder::new(File::create(&path).unwrap(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        for (name, kind, content) in entries {
            let mut header = tar::Header::new_gnu();
            // (written as is: `set_path` would refuse "..")
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(*kind);
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append(&header, content.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap();
        path
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replaces_the_linux_executable() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        use tar::EntryType::{Directory, Regular};
        let dir = Dir::new("tar");
        let exe = dir.file("lantern", "old");
        let inode = fs::metadata(&exe).unwrap().ino();
        let folder = "lantern-0.3.0-linux-x86_64";
        let archive = tar_gz(
            &dir,
            &[
                ("../lantern", Regular, "evil"),
                (&format!("{folder}/"), Directory, ""),
                (&format!("{folder}/README.md"), Regular, "text"),
                (&format!("{folder}/lantern"), Regular, "new"),
            ],
        );
        let target = Target { kind: Kind::LinuxArchive, path: exe.clone() };
        apply(&target, &dir.0, Temp(archive)).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
        let meta = fs::metadata(&exe).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o755);
        // (another file, renamed over the first: never written in place)
        assert_ne!(meta.ino(), inode);
        assert_eq!(dir.names(), ["lantern"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_bad_linux_archive_changes_nothing() {
        use tar::EntryType::{Regular, Symlink};
        let dir = Dir::new("bad-tar");
        let exe = dir.file("lantern", "old");
        let target = Target { kind: Kind::LinuxArchive, path: exe.clone() };
        let evil = tar_gz(&dir, &[("../lantern", Regular, "evil"), ("a/lantern", Symlink, "")]);
        assert!(apply(&target, &dir.0, Temp(evil)).is_err());
        let garbage = dir.file("garbage", "not an archive");
        assert!(apply(&target, &dir.0, Temp(garbage)).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        assert_eq!(dir.names(), ["lantern"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn replaces_the_appimage() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new("appimage");
        let image = dir.file("Lantern.AppImage", "old");
        let (temp, mut file) = Temp::create(&dir.0, "download").unwrap();
        file.write_all(b"new").unwrap();
        drop(file);
        apply(&Target { kind: Kind::AppImage, path: image.clone() }, &dir.0, temp).unwrap();
        assert_eq!(fs::read_to_string(&image).unwrap(), "new");
        assert_eq!(fs::metadata(&image).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(dir.names(), ["Lantern.AppImage"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn tells_an_appimage_from_an_executable() {
        let dir = Dir::new("target");
        let (exe, image) = (dir.file("lantern", ""), dir.file("L.AppImage", ""));
        let found = |image: Option<&Path>, appdir: Option<&Path>| {
            linux_target(image.map(Into::into), appdir.map(Into::into), exe.clone()).unwrap()
        };
        let appimage = Target { kind: Kind::AppImage, path: image.clone() };
        let archive = Target { kind: Kind::LinuxArchive, path: exe.clone() };
        assert_eq!(found(Some(&image), None), archive);
        assert_eq!(found(Some(&image), Some(Path::new(""))), archive);
        assert_eq!(found(Some(&image), Some(&dir.0)), appimage);
        assert_eq!(found(None, None), archive);
        assert_eq!(found(Some(&dir.0.join("missing")), Some(&dir.0)), archive);
        // the AppImage of another program
        assert_eq!(found(Some(&image), Some(Path::new("/tmp/.mount_other"))), archive);
        // a link stays one: its file is replaced
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&image, &link).unwrap();
        assert_eq!(found(Some(&link), Some(&dir.0)), appimage);
        // executable replaced since the start
        assert_eq!(linux_target(None, None, dir.0.join("lantern (deleted)")), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_that_cannot_be_written_to_fails_before_the_download() {
        // (/proc refuses files, even to root)
        let package = Package {
            target: Target { kind: Kind::LinuxArchive, path: "/proc/lantern".into() },
            name: "f".into(),
            url: "https://host.invalid/f".into(),
            sums_url: "https://host.invalid/s".into(),
        };
        let told = std::cell::Cell::new(false);
        assert!(install(&package, |_| told.set(true)).is_err());
        assert!(!told.get());
        let denied = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(write_error(Path::new("/usr/bin"), &denied), not_writable(Path::new("/usr/bin")));
    }

    fn zip_file(dir: &Dir, entries: &[(&str, &str)]) -> PathBuf {
        let path = dir.0.join("update.zip");
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, content) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn swaps_the_windows_files() {
        let dir = Dir::new("zip");
        let exe = dir.file("Player.exe", "old exe");
        dir.file("libmpv-2.dll", "old mpv");
        dir.file("Player.exe.old", "older exe");
        dir.file("notes.old", "of the user");
        let archive = Temp(zip_file(
            &dir,
            &[
                ("Lantern/lantern.exe", "new exe"),
                ("Lantern/libmpv-2.dll", "new mpv"),
                ("Lantern/libunwind.dll", "new unwind"),
                ("Lantern/other.dll", "ignored"),
            ],
        ));
        swap(extract_zip(&archive.0, &dir.0, &exe).unwrap()).unwrap();
        drop(archive);
        let read = |name: &str| fs::read_to_string(dir.0.join(name)).unwrap();
        assert_eq!(read("Player.exe"), "new exe");
        assert_eq!(read("Player.exe.old"), "old exe");
        assert_eq!(read("libmpv-2.dll"), "new mpv");
        assert_eq!(read("libmpv-2.dll.old"), "old mpv");
        assert_eq!(read("libunwind.dll"), "new unwind");
        // the next start
        dir.file("libunwind.dll.3.old", "");
        assert!(remove_old(&dir.0, &exe));
        assert_eq!(dir.names(), ["Player.exe", "libmpv-2.dll", "libunwind.dll", "notes.old"]);
    }

    #[test]
    fn a_failed_swap_puts_everything_back() {
        let dir = Dir::new("rollback");
        let (exe, dll) = (dir.file("lantern.exe", "old exe"), dir.file("libmpv-2.dll", "old mpv"));
        let new = Temp(dir.file("new", "new exe"));
        let missing = Temp(dir.0.join("missing"));
        assert!(swap(vec![(new, exe.clone()), (missing, dll.clone())]).is_err());
        assert_eq!(fs::read_to_string(exe).unwrap(), "old exe");
        assert_eq!(fs::read_to_string(dll).unwrap(), "old mpv");
        assert_eq!(dir.names(), ["lantern.exe", "libmpv-2.dll"]);
    }

    #[test]
    fn a_windows_archive_without_the_executable_is_refused() {
        let dir = Dir::new("bad-zip");
        let archive = Temp(zip_file(&dir, &[("../lantern.exe", "evil"), ("Lantern/libmpv-2.dll", "mpv")]));
        assert!(extract_zip(&archive.0, &dir.0, &dir.0.join("lantern.exe")).is_err());
        drop(archive);
        assert!(dir.names().is_empty());
    }
}
