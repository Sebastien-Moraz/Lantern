# Troubleshooting

[← Documentation](README.md)

- [Connection and certificates](#connection-and-certificates)
- [Linux](#linux)
- [Windows](#windows)
- [Android TV](#android-tv)
- [Server plugin](#server-plugin)
- [Logs and bug reports](#logs-and-bug-reports)

## Connection and certificates

### The server is not found

- Discovery only works on the same local network (UDP broadcast, port **7359**). Type the address instead.
- Include the port if it is not the default for the scheme, for example `<server address>:8096`.
- Without `http://` or `https://`, Lantern uses `http://`.

### HTTPS fails, or a self-signed certificate

Lantern verifies certificates, and there is no option to turn verification off (video playback runs with `tls-verify=yes`).

| Platform | Which authorities are trusted |
|---|---|
| Desktop | Server requests use a built-in list of public authorities; playback uses TLS verification too |
| Android TV | The device's **system** authorities only; certificates you install yourself are ignored |

So a self-signed certificate or a private authority does not work. Options:

- Use a certificate from a public authority (Let's Encrypt, or your VPN's HTTPS feature if it has one).
- On a trusted home network only, use `http://`. Passwords and tokens then travel unencrypted.

Also check that the certificate is not expired, matches the host name you typed, and that the device's clock is right.

### "Session expired: sign in again"

The server revoked the token (password change, removed device). Sign in again.

## Linux

### Lantern does not start

- A **Wayland** session is required. `echo $XDG_SESSION_TYPE` should print `wayland`.
- Install `libmpv`: `sudo dnf install mpv-libs` (Fedora) or `sudo apt install libmpv2` (Debian / Ubuntu).
- With the AppImage, your `libmpv` must have the same major version as the one it was built with, and your system must be recent enough. Otherwise [build from source](../README.md#linux).

Start it from a terminal to read the error.

### "NVIDIA driver updated: restart the computer"

The driver was upgraded without rebooting. Lantern falls back to slow software rendering, without shaders. Restart the computer.

### Black picture, stutter or high CPU use

1. Press <kbd>i</kbd> and look at dropped frames.
2. Choose a lighter [shader preset](desktop.md#which-preset), or **None**.
3. Compare rendering paths: `PLAYER_RENDER=readback lantern`, or `PLAYER_RENDER=sw lantern`.
4. Capture mpv's log: `PLAYER_MPV_LOG=1 lantern`.
5. Lower the **Quality** if the network is the bottleneck (watch the cache line in the statistics).

Hardware decoding uses NVDEC or VA-API: check that the driver for your GPU is installed.

### Flatpak cannot open my file

The sandbox only reads your Videos and Downloads folders.

## Windows

### Windows SmartScreen warns about the installer

Windows may warn about a new or unsigned program. Download only from [GitHub Releases](https://github.com/Sebastien-Moraz/Lantern/releases/latest), check the SHA-256:

```powershell
Get-FileHash .\Lantern-<version>-setup.exe -Algorithm SHA256
```

Compare it with the line in `SHA256SUMS.txt`. If they match and you trust the release, choose **More info → Run anyway**.

### Video problems

Video is drawn with Direct3D 11, on the high-performance GPU when there are two. Update your graphics driver, then try a lighter shader preset. With the portable `.zip`, keep `lantern.exe`, `libmpv-2.dll` and `libunwind.dll` together.

### "Lantern cannot modify …" when updating

Lantern cannot write in its own folder. Move the portable folder somewhere you can write to, or run the installer of the new version.

## Android TV

| Problem | What to do |
|---|---|
| `adb connect` fails | Turn on developer options and debugging, check that both are on the same network, accept the prompt on the TV |
| "Signatures do not match" when installing | The installed app was signed with another key, for instance a build of yours versus the GitHub release. Uninstall first (this removes the saved accounts), then install |
| Update cannot be installed | Allow Lantern to install unknown apps in Android's settings, then press **Install** again |
| No Dolby / DTS option | The published APK has no passthrough. See [Sound](android-tv.md#sound) |
| Passthrough gives no sound | Choose **Decoded by the device**. Check the formats your amplifier supports |
| Volume keys do nothing | Expected with passthrough: use the TV or amplifier |
| Nothing in the home screen row | See the [known limitation](android-tv.md#tv-home-screen-row) |

## Server plugin

### The plugin is not in the catalog or does not load

Check that the server is Jellyfin **12.4 or later**, the repository URL is exact, and that you restarted Jellyfin.

### Quote search finds nothing

1. Is there a **Quotes** row at all? If not, the plugin is not active: see above, then sign in again or restart Lantern.
2. Has the task **Lantern: Index subtitles (Quotes)** finished at least once?
3. Does the title have **text** subtitles? Image subtitles are not indexed.
4. Is the indexed language the one you are typing? One track per title: check **Preferred subtitle languages**.
5. Look for extraction errors in Jellyfin's log. For very large files, raise the **extraction timeout**.

### Indexing seems stuck

It waits while anyone is playing something, and reads at 30 MB/s by default. See [Settings](server-plugin.md#settings).

## Logs and bug reports

To get details on desktop, start Lantern from a terminal:

```sh
RUST_LOG=warn PLAYER_MPV_LOG=1 lantern
```

Open an issue on [GitHub](https://github.com/Sebastien-Moraz/Lantern/issues) with:

- Lantern version (**About**), platform and GPU,
- Jellyfin version, and whether the plugin is installed,
- steps to reproduce, and the statistics panel contents for playback problems,
- the relevant part of the log.

> [!WARNING]
> Logs can contain server addresses, file names and playback URLs with access tokens. Remove them before posting. Never attach `jellyfin.json` or `accounts.json`.
