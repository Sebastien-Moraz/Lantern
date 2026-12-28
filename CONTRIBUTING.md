# Contributing to Lantern

Thank you for your interest in contributing to **Lantern**! This guide documents the architecture, build & test workflows, security invariants, and release conventions for both human contributors and AI coding agents.

## Architecture Overview

Lantern is a multi-platform Jellyfin ecosystem in a single repository:

| Path | Component | Stack |
|---|---|---|
| `src/` | Desktop app (Linux Wayland, Windows) | Rust (2024 edition) · GPUI · `libmpv` · `ureq`/`rustls` |
| `android/` | Android TV / Google TV app | Kotlin · Jetpack Compose · `dev.jdtech.mpv:libmpv` (`1.1.0`, FFmpeg `9.0.2`) · OkHttp |
| `server-plugin/` | Optional Jellyfin server plugin (`Lantern.Server`) | C# · .NET 10 · SQLite FTS5 |
| `shaders/` | Bundled GLSL upscaling shaders | Anime4K, FSRCNNX, KrigBilateral |
| `packaging/` | AppImage, Flatpak, Linux desktop entry, Windows Inno Setup (`lantern.iss`) | Shell / XML / ISS |
| `scripts/` | Local & CI build helpers for Linux, Windows, Android, FFmpeg, and the server plugin | Bash |
| `.github/workflows/` | CI (`ci.yml`) and multi-platform release pipeline (`release.yml`) | GitHub Actions |

## Building & Testing

### Desktop (Rust / GPUI)

Requirements: Rust (2024 edition), a Wayland session on Linux, and `libmpv` (`mpv-devel` / `libmpv-dev`).

```sh
cargo fmt --check
cargo clippy --all-targets
cargo test
```

Windows cross-compilation check from Linux:

```sh
cargo check --target x86_64-pc-windows-gnullvm
```

### Android TV

Requirements: JDK 17+, `curl`, `unzip`. Running `scripts/build-android.sh` once downloads the Android SDK into `target/android-sdk/`.

```sh
export ANDROID_HOME="$PWD/target/android-sdk"
cd android && ./gradlew testDebugUnitTest
```

- **Release signing guard**: `assembleRelease` intentionally fails if release keystore credentials (`android/keystore.properties` or `LANTERN_KEYSTORE_*` env vars) are missing, to prevent accidentally shipping debug-signed APKs. Pass `-PallowDebugSigning` explicitly when building an unsigned/debug-signed local test release.
- **FFmpeg native libraries**: `scripts/build-android-ffmpeg.sh` builds custom `libavformat.so` (HDMI passthrough) and `libavfilter.so` (audio filters) matched to the exact `dev.jdtech.mpv:libmpv` ABI (`1.1.0` → FFmpeg `9.0.2`, Mbed TLS `3.6.7`, NDK `30.0.16248370`). Re-run this script whenever `libmpv` is upgraded.

### Jellyfin Server Plugin

Requirements: .NET 10 SDK (or run `scripts/build-plugin.sh`, which installs it into `target/dotnet/`).

```sh
dotnet test -c Release server-plugin/Lantern.Server.Tests
```

## Security & Privacy Invariants

Please preserve these invariants in all changes:

1. **TLS verification in `libmpv`**:
   - Desktop (`src/mpv/mod.rs`): `tls-verify=yes` is an essential option (initialization must fail if setting it fails). Keep the regression test against an untrusted self-signed loopback server.
   - Android TV (`android/.../player/Mpv.kt` & `CaBundle.kt`): `tls-verify=yes` with `tls-ca-file` exported from **system trusted CAs only** (matching OkHttp's default trust store). Do **not** include `AndroidCAStore` user-installed CAs — Mbed TLS aborts on unsupported user CA algorithms/constraints, and trusting user CAs in mpv without OkHttp creates a trust-boundary mismatch.
2. **No credential leaks**:
   - `Session` (`src/jellyfin/session.rs`) redacts `token` in its manual `Debug` implementation.
   - Android release builds suppress `libmpv` URL logging so `api_key` is never written to logcat.
   - Never print, copy, or commit `~/.local/state/lantern/`, `android/keystore.properties`, `.env*`, `*.pem`, `*.p12`, or crash dumps (`TestResults/`, `*.dmp`).
3. **Hostile server / subtitle resilience**:
   - Desktop: bound server-controlled intervals (`live.rs`) and trickplay grid dimensions (`models.rs`, `trickplay.rs`) to avoid panics under `panic = "abort"`; null-check `glGetString` (`src/mpv/gl.rs`); load `nvml.dll` from System32 on Windows (`src/gpu.rs`).
   - Android: bound HTTP response reads via `Bounded.kt` and `peekBody`.
   - Server plugin: keep `SubtitleParser.cs` linear/timeout-bounded (no catastrophic backtracking), keep `-fs` and `-protocol_whitelist` on `ffmpeg` (`SubtitleReader.cs`), guard `Guid.Empty` before `GetUserById`, and preserve concurrency/rate limits (`RequestLimiter.cs`) and `sqlite3_interrupt` cancellation (`QuoteIndex.cs`).
4. **Supply chain & CI**:
   - Pin every GitHub Action in `.github/workflows/` to a full 40-character commit SHA (with a version comment).
   - Pin SHA-256 checksums for external downloads in `scripts/` and `android/gradle/wrapper/gradle-wrapper.properties`.

## Release Pipeline

Pushing a `v*` tag runs `.github/workflows/release.yml`:

1. **`linux`**: builds and tests on `ubuntu-24.04`, packages `.AppImage` and `.tar.gz`.
2. **`windows`**: cross-compiles on `ubuntu-24.04`, packages portable `Lantern-<version>-windows-x86_64.zip`.
3. **`windows-installer`**: runs on `windows-latest`, extracts the Windows zip, and compiles `packaging/windows/lantern.iss` with Inno Setup (`ISCC.exe`) into `Lantern-<version>-setup.exe`.
4. **`android`**: builds and signs `Lantern-tv.apk` using repository secrets, and runs unit tests.
5. **`plugin`**: builds and tests `Lantern.Server`, verifies `meta.json` matches `.csproj`, and zips the plugin.
6. **`publish`**: generates `SHA256SUMS.txt` over all artifacts, publishes the GitHub Release, and updates `manifest.json` on `master`.

## Brand & Icon Assets

The application logo ("Noyau": `#F3F4F6` rounded frame + `#FF8C2B` core dot on `#12141A`) is maintained across:

- `assets/lantern.svg` (Linux desktop, Flatpak, README)
- `assets/windows/lantern.ico` (multi-size 16–256 px Windows executable & Inno Setup icon)
- `android/app/src/main/res/drawable/ic_lantern.xml` & `values/themes.xml` (`icon_bg`)
- `android/app/src/main/res/drawable-xhdpi/banner.png` (640×360 Android TV banner using `assets/fonts/Figtree-Bold.ttf`)
- `src/icons.rs` (`Icon::Logo`) & `android/app/src/main/kotlin/app/lantern/tv/ui/Icons.kt` (in-app marks)

## Commit & PR Guidelines

- Write all code, comments, documentation, and commit messages in **English**.
- Commit format: short imperative title, followed by a concise body explaining what changed and why.
- Never include tokens, private LAN addresses, or personal e-mail addresses in commits.
- Keep pull requests focused and include regression tests for bug fixes and security changes.
