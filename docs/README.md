# Lantern documentation

Lantern is a native [Jellyfin](https://jellyfin.org) client for Linux, Windows and Android TV / Google TV, with an optional server plugin. These guides explain what it does and how to set it up.

## Guides

| Guide | What is in it |
|---|---|
| [Getting started](getting-started.md) | Install, first launch, sign in, several accounts, language, updates |
| [Desktop (Linux & Windows)](desktop.md) | Browsing, search, the video player, upscaling shaders, offline downloads, SyncPlay, shortcuts, local data |
| [Android TV / Google TV](android-tv.md) | Remote controls, browsing, playback, sound, SyncPlay, settings |
| [Server plugin](server-plugin.md) | `Lantern.Server`: subtitle quote search and SyncPlay reactions |
| [Troubleshooting](troubleshooting.md) | Certificates, graphics, installation problems, logs, bug reports |

## What is available where

| Feature | Desktop | Android TV |
|---|:---:|:---:|
| Browsing, search, sorting and filters | ✅ | ✅ |
| Quick Connect and password sign-in, several accounts | ✅ | ✅ |
| Direct play and server transcoding | ✅ | ✅ |
| Dialogue boost, night mode | ✅ | ✅ |
| Volume normalization and Dolby / DTS passthrough | Normalization only | Self-built APK only ([details](android-tv.md#sound)) |
| SyncPlay and remote control from Jellyfin | ✅ | ✅ |
| Quote search and reactions (needs the [plugin](server-plugin.md)) | ✅ | ✅ |
| Offline downloads | ✅ | — |
| Local files and URLs | ✅ | — |
| GPU upscaling shaders | ✅ | — |
| Customizable keyboard shortcuts | ✅ | — |
| "Continue watching" row of the TV home screen | — | ✅ ([limitation](android-tv.md#tv-home-screen-row)) |

> [!NOTE]
> Lantern starts in **French**. To switch to English, open **Préférences** (Settings on TV: **Réglages**) and change **Langue de l'interface**. See [Interface language](getting-started.md#interface-language). These guides use the English labels.
