# Android TV / Google TV manual

[← Documentation](README.md)

- [Install and sign in](#install-and-sign-in)
- [Remote controls](#remote-controls)
- [Home and browsing](#home-and-browsing)
- [Detail pages](#detail-pages)
- [Playback](#playback)
- [Sound](#sound)
- [Subtitles and transcoding](#subtitles-and-transcoding)
- [SyncPlay](#syncplay)
- [Remote control from other devices](#remote-control-from-other-devices)
- [Handoff](#handoff)
- [Accounts](#accounts)
- [Settings](#settings)
- [TV home screen row](#tv-home-screen-row)

![Lantern on Android TV](../assets/screenshots/tv-home.png)

## Install and sign in

See [Getting started](getting-started.md#android-tv--google-tv) to sideload the APK and [connect to your server](getting-started.md#connect-to-your-server). **Quick Connect** is the easiest way to sign in with a remote.

## Remote controls

### While browsing

| Key | Effect |
|---|---|
| D-pad | Move the focus |
| **OK** | Open or activate |
| **Back** | Previous page |
| **Menu** | In a library: open **Filters**. On a series page, on an episode: open its menu |

Move left from the first card to open the side navigation: **Home**, **Search**, **SyncPlay**, your libraries, **Settings** and your account.

### In the player

| Key | Effect |
|---|---|
| **OK** | Play / pause. When a skip button is shown alone, it skips |
| **←** / **→** | Seek 10 s; hold to take bigger steps (up to 60 s) |
| **↑** | Show the controls; move to the skip button or next-episode card |
| **↓** | Show the controls and go to the buttons |
| **Back** | Hide the controls, then leave the player |
| Play / Pause / Stop | As labelled |
| Fast forward / Rewind | 30 s |
| Next | Next episode |
| Page up/down or skip keys | Previous / next chapter, on remotes that have them |

## Home and browsing

The home page has **Continue Watching**, **Next up**, **Favorites** and **Recently added** rows. The top of the screen describes the focused card over its backdrop.

Hold **OK** on a card (or press the **Menu** key) for its menu: play or resume, open its details, mark as watched or unwatched, add to or remove from favorites, and **Remove from Continue watching**, which forgets the resume point without marking the title as watched.

**Libraries** show a grid of posters with:

- **Sort by:** Name, Date added, Year, Rating, Runtime or Random, in either direction.
- **Filters** (or the **Menu** key): unwatched, favorites, 4K, HDR, minimum rating, decade and year, genres. Playlists have neither.

**Search** covers movies, series, episodes, actors and directors; type at least two letters. With the [server plugin](server-plugin.md#subtitle-quote-search), a **Quotes** row finds a line of dialogue and plays from just before it.

## Detail pages

![Detail page on Android TV](../assets/screenshots/tv-detail.png)

- **Movies and episodes:** resume or play, start from the beginning, mark watched or unwatched, favorite, trailer, version choice, technical information, collection, cast and similar titles.
- **Series:** season tabs and the episode list. **OK** on an episode plays it. Its menu offers play or resume, from the beginning, mark as watched or unwatched, and **Episode details**.
- **People:** an actor's or director's titles on your server.

Trailers open in an app able to play them, such as YouTube.

## Playback

The original file is played as it is, using the TV's hardware decoder. If the device cannot decode the format, the server converts it.

In the player's buttons and its **Settings** menu you find: **Continue on…** ([Handoff](#handoff)), **Quality**, **Chapters** (if enabled), **Audio**, **Subtitles**, **Sound**, **Speed** (0.5× to 2×), **Start over** and **Playback statistics**.

- The seek bar shows preview thumbnails when your server has generated them.
- **Skip intro**, **Skip recap** and **Skip credits** appear when the server provides media segments.
- A **Next episode** card counts down near the end; choose **Cancel** to stay.
- If the connection drops, Lantern tries to resume.
- Your position is sent to the server every 10 seconds and when you pause.

## Sound

Open **Sound** in the player, or **Settings → Sound**.

| Setting | Effect |
|---|---|
| **Dialogue boost** | Voices of 5.1 and 7.1 tracks stand out more |
| **Night mode** | Less difference between quiet and loud passages |
| **Volume normalization** | Same level from one video to the next |
| **Output** | **Decoded by the device**, or **Original stream (HDMI)** for an amplifier or sound bar (passthrough) |

> [!IMPORTANT]
> **Passthrough and volume normalization need a custom FFmpeg build that the APK published on GitHub Releases does not include.** With that APK, audio is decoded by the device, dialogue boost and night mode work through a stereo mix, and normalization has no effect. The app says so where it applies.

To get them, [build the APK yourself](../README.md#android-tv) after running `scripts/build-android-ffmpeg.sh`. The resulting FFmpeg libraries are GPLv3.

With passthrough (off by default):

- Settings lists the Dolby and DTS formats your HDMI output announces.
- The TV or amplifier controls volume and mute; Android TV's own controls have no effect.
- Turning on dialogue boost, night mode or normalization switches back to decoded sound.

## Subtitles and transcoding

- Text subtitles are drawn by Lantern over the video.
- Styled (ASS) subtitles keep their styling when playing the original file, for SDR video up to 1080p.
- **Image subtitles** (PGS, VobSub, DVB) are burned into the picture by the server, which transcodes the video.
- **Quality** asks the server to convert the video when the network cannot keep up.

Track choice follows your settings, as on [desktop](desktop.md#audio-and-subtitle-tracks).

## SyncPlay

1. Open **SyncPlay** in the side navigation.
2. **Create a group** or **Join** an open one.
3. Start a movie or episode: it starts for everyone.

Everyone watches at normal speed: Lantern only changes it slightly (up to 5%, pitch kept) while it catches up with the group. **Leave the group** from the SyncPlay page or the player. With the [plugin](server-plugin.md#syncplay-events-and-reactions) you also see who did what, and can send reactions (😂 😮 ❤️ 🔥).

**Remote server (HTTPS):** SyncPlay needs a live WebSocket connection to Jellyfin's `/socket` address. If Lantern reports that it is not established while everything else works, configure your reverse proxy to forward WebSocket upgrades (with nginx: `proxy_http_version 1.1` and the `Upgrade` and `Connection` headers).

## Remote control from other devices

While Lantern is open and signed in, Jellyfin Web or the mobile app can select it as a playback device, start a video and control playback.

## Handoff

During playback, open **Settings → Continue on…** in the player and pick a device: playback stops on the TV and continues there from the same position, with the same version, audio track and subtitles. It works the other way round from the [desktop app](desktop.md#handoff), as long as Lantern is on the TV's screen.

The playback speed only follows to another Lantern. An image subtitle (PGS, VobSub…) handed to the TV is burned in by the server. **Continue on…** is not shown in a SyncPlay group.

## Accounts

The account entry at the bottom of the side navigation opens **Who's watching?**, where you switch accounts or add one. Signing out (in Settings) asks for a second press.

## Settings

These apply to each new playback; the player's menus only change the current video.

| Section | Setting | Choices (default) |
|---|---|---|
| Appearance | Interface color | Color swatches |
| Playback — defaults | Quality | Original (default) or a transcoded quality |
| | Audio language | French (default) and other languages, or Original |
| | Subtitles | Automatic (default), Always full, Forced only, Off |
| | Subtitle language | French (default) and others |
| | Speed | 1× |
| | Resume where I left off | On |
| | Skip intros automatically | Off |
| | Go on to the next episode | On |
| | Hide the controls after | 3, 5 (default), 8 or 12 s |
| Sound | See [Sound](#sound) | |
| Interface | Interface language | French (default), English |
| | Open Lantern on | Home, Last library |
| | Show statistics at start | Off |
| | Show chapters | Off. Turn on for chapter markers and the chapters menu |
| Account | Server, user, **Sign out** | |
| About | [Updates](getting-started.md#updates), version, **Restore defaults** (press twice) | |

## TV home screen row

Lantern publishes titles in progress and next episodes to Android's **Continue Watching** (Watch Next) row; selecting one starts it in Lantern.

> [!NOTE]
> **Known limitation on Google TV:** on the tested Google TV device the entries are stored correctly but not shown on the home screen, apparently because Google restricts that row to selected apps. Standard Android TV launchers have not been tested.
