<div align="center">

<img src="assets/lantern.svg" alt="Lantern" width="96" height="96" />

# Lantern

**Native client for [Jellyfin](https://jellyfin.org) — Desktop (Linux & Windows) and Android TV.**

[![Latest Release](https://img.shields.io/github/v/release/Sebastien-Moraz/Lantern?style=flat-square&color=FF8C2B&label=release)](https://github.com/Sebastien-Moraz/Lantern/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/Sebastien-Moraz/Lantern/ci.yml?branch=master&style=flat-square&label=CI)](https://github.com/Sebastien-Moraz/Lantern/actions/workflows/ci.yml)
[![Platforms](https://img.shields.io/badge/platforms-Linux%20%C2%B7%20Windows%20%C2%B7%20Android%20TV-1f2937?style=flat-square)](#download)
[![License](https://img.shields.io/badge/license-PolyForm%20Noncommercial%201.0.0-4b5563?style=flat-square)](LICENSE)

[Documentation](docs/README.md) · [Download](#download) · [Screenshots](#screenshots) · [Features](#features) · [Server Plugin](#jellyfin-server-plugin-lanternserver) · [Shortcuts](#keyboard-shortcuts) · [Build from Source](#build-from-source) · [Contributing](CONTRIBUTING.md)

<br />

<img src="assets/screenshots/desktop-home.png" alt="Lantern Desktop — Home" width="100%" />

</div>

---

Lantern consists of two native applications powered by the same playback engine (`libmpv`), plus an optional Jellyfin server plugin. The interface is available in **English** and **French**.

| Component | Platforms | Stack | Highlights |
|---|---|---|---|
| **Lantern Desktop** | Linux (Wayland), Windows | Rust · GPUI · `libmpv` | Direct play & transcoding, local files, offline downloads, GPU shaders |
| **Lantern TV** | Android TV, Google TV | Kotlin · Jetpack Compose · `libmpv` | Remote-first UI, audio filters & HDMI passthrough *(custom FFmpeg build)* |
| **Lantern.Server** *(optional)* | Jellyfin Server 12.4+ | C# · .NET 10 | Subtitle quote search, SyncPlay group events & quick reactions |

## Download

Prebuilt binaries are available on [**GitHub Releases**](https://github.com/Sebastien-Moraz/Lantern/releases/latest), with built-in in-app updates and SHA-256 verification under *About*:

| Platform | Package | Notes |
|---|---|---|
| **Linux (x86_64)** | `.AppImage` or `.tar.gz` | Requires a Wayland session |
| **Windows (x86_64)** | `.exe` installer or `.zip` | Run the Inno Setup installer, or extract the portable `.zip` and run `lantern.exe` |
| **Android TV / Google TV** | `.apk` | Sideload via `adb` or a file manager |
| **Jellyfin Plugin** | Plugin repository | One-click install from the Jellyfin dashboard ([see below](#jellyfin-server-plugin-lanternserver)) |

## Documentation

[**Documentation index**](docs/README.md): [Getting started](docs/getting-started.md) · [Desktop](docs/desktop.md) · [Android TV](docs/android-tv.md) · [Server plugin](docs/server-plugin.md) · [Troubleshooting](docs/troubleshooting.md)

## Screenshots

<table>
  <tr>
    <td width="50%" align="center">
      <img src="assets/screenshots/desktop-detail.png" alt="Lantern Desktop — Detail page" />
      <br /><sub><b>Desktop</b> — Detail page &amp; technical info</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/screenshots/desktop-player.png" alt="Lantern Desktop — Video player" />
      <br /><sub><b>Desktop</b> — Built-in <code>libmpv</code> player</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="assets/screenshots/tv-home.png" alt="Lantern Android TV — Home" />
      <br /><sub><b>Android TV</b> — Remote-first Home</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/screenshots/tv-detail.png" alt="Lantern Android TV — Detail page" />
      <br /><sub><b>Android TV</b> — Detail page &amp; technical info</sub>
    </td>
  </tr>
</table>

## Features

### Library & Accounts
- **Home & browsing**: *Continue Watching*, *Next Up*, and *Favorites* rows, libraries, playlists, collections, and global search (titles, actors, directors, plus **subtitle quote search** jumping straight to the matching timestamp via `Lantern.Server`).
- **Sorting & filters**: sort by name, date added, year, rating, runtime, or random; unified *Filters* panel (unwatched, favorites, 4K, HDR, minimum rating, decade/year, and multi-genre).
- **Detail pages**: version picker, per-episode actions, favorites, collections/sagas, cast, similar titles, trailers, and technical media info.
- **Actor pages**: full filmography available on the server.
- **Live updates**: library additions and playback progress from other devices appear automatically without reloading.
- **Multi-account & multi-server**: switch between accounts (with avatars) across one or more servers without signing out; automatic local network discovery; sign in with Quick Connect or password.
- **Updates**: check and install updates directly from *About* (GitHub Releases).

### Playback, Audio & SyncPlay
- **Direct play or transcoding**: play the original file untouched, or transcode on the server when a lower quality is selected.
- **Audio & subtitles**: track selection (English, French, Japanese, Spanish, German, Italian, Portuguese, Korean, original; server-side image subtitle burn-in during transcoding).
- **Sound controls**: dialogue boost, night mode, loudness normalization, HDMI passthrough, playback speed, and volume *(on Android TV, HDMI passthrough and FFmpeg audio filters require building the APK with `scripts/build-android-ffmpeg.sh`; prebuilt GitHub Release APKs decode audio on-device)*.
- **Viewing comfort**: seekbar thumbnails and chapters, intro skip, and *Next Episode* countdown overlay.
- **SyncPlay**: watch together in synchronized groups across devices (with group events and quick reactions when `Lantern.Server` is installed).
- **Remote control**: control playback from Jellyfin Web or the mobile app (play, pause, seek, stop, next episode).
- **Desktop extras**: local file playback without a server, **offline downloads & playback** (progress syncs automatically when back online), GPU upscaling shaders (**Anime4K**, **FSRCNNX**) configurable per category, and customizable keyboard shortcuts.

> [!NOTE]
> - Trailers open in YouTube (web browser on desktop, YouTube app on TV).
> - **Known limitation (Google TV home screen)**: Lantern publishes in-progress titles to Android's system *Continue Watching* channel via the standard API. On the tested Google TV device, entries are stored properly but not displayed on the home screen (Google appears to restrict this row to select apps). Standard Android TV launchers have not been tested.

## Jellyfin Server Plugin (`Lantern.Server`)

Optional (requires **Jellyfin 12.4+**). Unlocks **subtitle quote search** (library subtitle indexing) and **SyncPlay group events & reactions** (*"who paused?"*, quick reactions). Indexing is gentle on disks: reads are capped at 30 MB/s and automatically pause during active playback (configurable in the plugin settings).

### Install from the Jellyfin Dashboard

1. In **Dashboard → Plugins → Manage Repositories**, add:
   ```text
   https://raw.githubusercontent.com/Sebastien-Moraz/Lantern/master/manifest.json
   ```
2. Install **Lantern** from the catalog, then restart Jellyfin.

Jellyfin automatically downloads future plugin updates and applies them on the next restart.

<details>
<summary>Manual build & publishing a new plugin release</summary>

#### Build manually

Requirements: `curl` and `zip` (the .NET 10 SDK is downloaded once into `target/`).

```sh
scripts/build-plugin.sh
```

Extract `target/plugin-dist/Lantern.Server-<version>.zip` into `<Jellyfin data dir>/plugins/Lantern_<version>/` and restart Jellyfin.

#### Publish a version

Bump the version in `server-plugin/Lantern.Server/Lantern.Server.csproj` (`Version`, `AssemblyVersion`) and `server-plugin/meta.json` (`version`, `changelog`), then push a `v*` tag. The release workflow attaches the zip to the GitHub Release and updates `manifest.json` (with its MD5 checksum) on `master`.

</details>

## Keyboard Shortcuts

Customizable in **Preferences** (unless marked *fixed*).

| Key | Action |
|---|---|
| <kbd>Space</kbd>, <kbd>K</kbd> | Play / pause |
| <kbd>←</kbd> <kbd>→</kbd> | Seek backward / forward 5 s |
| <kbd>J</kbd> <kbd>L</kbd> | Seek backward / forward 10 s |
| <kbd>↑</kbd> <kbd>↓</kbd> | Volume |
| <kbd>M</kbd> | Mute |
| <kbd>F</kbd>, <kbd>F11</kbd> | Fullscreen |
| <kbd>C</kbd> | Next subtitle track |
| <kbd>S</kbd> | Skip intro |
| <kbd>Page Up</kbd> <kbd>Page Down</kbd>, <kbd>[</kbd> <kbd>]</kbd> | Previous / next chapter |
| <kbd>I</kbd> | Playback stats |
| <kbd>?</kbd>, <kbd>F1</kbd> | Keyboard shortcuts help |
| <kbd>&lt;</kbd> <kbd>&gt;</kbd> | Decrease / increase playback speed *(fixed)* |
| <kbd>0</kbd>–<kbd>9</kbd> | Jump to 0–90% of the video *(fixed)* |
| <kbd>Esc</kbd> | Close menu, exit fullscreen, or go back *(fixed)* |
| <kbd>Backspace</kbd>, <kbd>Ctrl</kbd>+<kbd>W</kbd> | Close video |
| <kbd>Q</kbd>, <kbd>Ctrl</kbd>+<kbd>Q</kbd> | Quit |

## Build from Source

### Linux

Requirements: Rust (2024 edition), a Wayland session, and `libmpv` (`mpv-devel` on Fedora, `libmpv-dev` on Debian/Ubuntu).

```sh
cargo run --release
```

On first launch, Lantern installs its icon and desktop entry into `~/.local/share`.

### Windows (cross-compiled from Linux)

Requirements: `rustup`, `curl`, `tar`, `7z`, and `wine` (used to compile Direct3D shaders with Microsoft's `fxc.exe`). The rest of the toolchain is downloaded into `target/`.

```sh
scripts/build-windows.sh
```

Copy the entire `target/windows-dist/Lantern/` folder to Windows and run `lantern.exe`.

### Android TV

Requirements: JDK 17+, `curl`, and `unzip`. The script downloads the Android SDK into `target/` and accepts its licenses automatically. Developer mode and USB/network debugging must be enabled on the TV.

```sh
scripts/build-android.sh
adb connect <TV address>
adb install -r target/android-dist/Lantern-tv.apk
```

<details>
<summary>Android TV options: Dolby/DTS passthrough (FFmpeg) & APK signing</summary>

#### Dolby / DTS Passthrough & FFmpeg Audio Filters

To enable HDMI passthrough to an AVR or soundbar as well as FFmpeg audio filters (loudness normalization, dialogue boost, night mode without stereo downmix), build FFmpeg first:

```sh
scripts/build-android-ffmpeg.sh
scripts/build-android.sh
```

Without this step, the APK works normally but audio is decoded on the device. HDMI passthrough is disabled by default (enable it in *Settings → Audio*).

#### APK Signing (public releases)

Release builds (`assembleRelease`) require a release keystore and fail if none is configured, so distributable APKs are never silently signed with a machine-local debug key. To sign APKs with a stable release key across updates, create a keystore outside the repository and configure `android/keystore.properties` (git-ignored):

```properties
storeFile=/path/to/lantern-release.jks
storePassword=...
keyAlias=lantern
keyPassword=...
```

Or set the environment variables `LANTERN_KEYSTORE_FILE`, `LANTERN_KEYSTORE_PASSWORD`, `LANTERN_KEY_ALIAS`, and `LANTERN_KEY_PASSWORD`.

For private local sideload builds without a release keystore, opt in to the local debug key explicitly with `-PallowDebugSigning` (e.g. `./gradlew assembleRelease -PallowDebugSigning`); an APK signed with a debug key can only be updated by the machine that built it.

</details>

<details>
<summary>Packaging (AppImage, Flatpak, Windows installer) & tests</summary>

#### Packaging
- **AppImage (Linux)**: `scripts/build-appimage.sh` produces `target/appimage-dist/Lantern-<version>-x86_64.AppImage`.
- **Flatpak (Linux)**: manifest and metadata live in `packaging/flatpak/`.
- **Windows installer**: if `iscc` (Inno Setup) is on `PATH`, `scripts/build-windows.sh` also builds the installer from `packaging/windows/lantern.iss`.

#### Tests

```sh
cargo test                                      # desktop
cd android && ./gradlew testDebugUnitTest       # Android, no TV or server needed (run build-android.sh first)
scripts/build-plugin.sh                         # server plugin (.NET: builds and runs tests)
```

</details>

## Local Data

| Platform | Accounts & Preferences | Image Cache | Offline Downloads |
|---|---|---|---|
| **Linux** | `~/.local/state/lantern/` | `~/.cache/lantern/` | `~/.local/share/lantern/offline/` |
| **Windows** | `%APPDATA%\Lantern` | `%LOCALAPPDATA%\Lantern` | `%APPDATA%\Lantern\offline` |

> [!WARNING]
> `jellyfin.json` and `accounts.json` store your access tokens: never share or commit them.

## Repository Structure

| Path | Description |
|---|---|
| `src/browse` | Library browsing, detail views, accounts, SyncPlay, offline downloads, and preferences |
| `src/jellyfin` | Jellyfin API client, images, accounts, SyncPlay |
| `src/player`, `src/mpv` | Video player and `libmpv` bindings |
| `android/` | Android TV / Google TV application |
| `server-plugin/` | Jellyfin server plugin (`Lantern.Server`, C# / .NET) |
| `shaders/` | Bundled GLSL shaders (Anime4K, FSRCNNX, KrigBilateral) |
| `packaging/`, `scripts/` | Packaging (AppImage, Flatpak, Windows) and build scripts |
| `patches/` | Minimal patch to GPUI's Direct3D 11 renderer (see [patches/README.md](patches/README.md)) |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the architecture overview, build and test commands, security invariants, brand assets, and release pipeline.

## Credits & License

- **Screenshots**: Artwork and video frames from [Blender Open Movies](https://studio.blender.org/films/) (*Sintel*, *Spring*, *Sprite Fright*, *Charge*, *Wing It!*, *Caminandes*, *Cosmos Laundromat*, *Agent 327*, *Singularity*), © Blender Foundation / Blender Studio, licensed under CC BY / CC BY-SA.

- **Shaders**: Anime4K (bloc97), FSRCNNX, and KrigBilateral (igv) — see [shaders/LICENCES.md](shaders/LICENCES.md).
- **Audio**: KEMAR head measurements (W. G. Gardner & K. D. Martin, MIT Media Lab) — see [assets/audio/README.md](assets/audio/README.md).
- **Typography**: Figtree font under the SIL Open Font License — see [assets/fonts/OFL.txt](assets/fonts/OFL.txt).

Lantern is an independent project and is not affiliated with Jellyfin. Lantern's own source code is licensed under [**PolyForm Noncommercial 1.0.0**](LICENSE) (use, modification, and redistribution are permitted for noncommercial purposes only). The optional FFmpeg libraries built by `scripts/build-android-ffmpeg.sh` are licensed under **GPLv3** and must not be redistributed under more restrictive terms.
