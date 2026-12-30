# Desktop manual (Linux & Windows)

[← Documentation](README.md)

- [The window](#the-window)
- [Home and browsing](#home-and-browsing)
- [Search](#search)
- [Sorting and filters](#sorting-and-filters)
- [Detail pages](#detail-pages)
- [Video player](#video-player)
- [Upscaling shaders](#upscaling-shaders)
- [Offline downloads](#offline-downloads)
- [Local files and URLs](#local-files-and-urls)
- [SyncPlay](#syncplay)
- [Remote control](#remote-control)
- [Handoff](#handoff)
- [Preferences](#preferences)
- [Keyboard and mouse](#keyboard-and-mouse)
- [Command line](#command-line)
- [Where your data is kept](#where-your-data-is-kept)

![Lantern Desktop home page](../assets/screenshots/desktop-home.png)

## The window

The sidebar holds **Home**, **Search**, **SyncPlay**, your **Libraries**, **This computer** (**Downloads** and **Local files**), **Preferences** and your account. In a narrow window it shrinks to icons.

On Linux, media keys and the desktop's media controls (MPRIS) work, and the computer does not go to sleep during playback. On Windows, media keys and the media overlay work too.

## Home and browsing

The home page shows a banner for what you were watching (or what comes next), then these rows:

| Row | Content |
|---|---|
| **Continue Watching** | Titles you started |
| **Next up** | The next episode of your series |
| **Favorites** | Your favorites |
| **Recently added** | One row per movie, TV or mixed library, with **See all** |

- On the wide cards of **Continue Watching** and **Next up**, a click plays; a click on the title opens its page.
- A click on a poster opens its page. Badges show the number of unwatched episodes, or a check for watched titles.
- Right-click a card, or click its **···** button, to mark it as watched or unwatched, add it to or remove it from favorites, or **Remove from Continue Watching** (this forgets the resume point without marking the title as watched).
- Changes made on other devices appear without reloading.

Libraries include your Jellyfin collections and playlists. A playlist keeps its own order, without sorting or filters.

If the server cannot be reached, Lantern retries by itself and lets you open **Downloads**, switch account or server, or play a local file.

## Search

Open **Search** and type. Results appear as you go:

- movies, series and episodes,
- **People** (actors and directors): their page lists what they appear in on your server,
- **Quotes**, if the server has the [Lantern plugin](server-plugin.md#subtitle-quote-search). Type at least two characters. Each card shows the line, the title and the time; clicking it starts playback 2 seconds before the line.

## Sorting and filters

At the top of a library:

- **Sort by:** Name, Date added, Year, Rating, Duration or Random, with a button to reverse the order (except Random).
- **Filters:** a panel whose button shows how many filters are active.

| Filter | Choices |
|---|---|
| Status & quality | Unwatched, Favorites, 4K, HDR (4K and HDR in libraries with movies) |
| Minimum rating | All, 6+, 7+, 8+ |
| Decade | All, a decade, then a year within it |
| Genres | One or several |

Filters apply immediately. **Reset filters** clears them. They start fresh each time you open a library.

## Detail pages

![Lantern Desktop detail page](../assets/screenshots/desktop-detail.png)

**Movies and episodes** offer:

| Button or section | What it does |
|---|---|
| **Resume at …** / **From the beginning** / **Play** | Start playback |
| **Mark as watched / unwatched** | Update your watched state |
| **Favorite** / **Remove from favorites** | Manage favorites |
| **Download** | [Keep a copy on this computer](#offline-downloads), if your account may download |
| **Trailer** | Opens the trailer in your web browser |
| **Version** | Pick a file when the title has several |
| **Technical information** | Video, audio and subtitle tracks, file path and size |
| **In the collection** | The saga or collection the movie belongs to |
| **Cast**, **Similar titles** | Browse further |

**Series** pages add season tabs, **Mark season as watched / unwatched**, and an episode list. Click an episode to play it; its buttons restart it, toggle its watched state, or open its own page (where you can download it).

## Video player

![Lantern Desktop player](../assets/screenshots/desktop-player.png)

### On-screen controls

The bar at the bottom has the seek bar (with buffered range and preview thumbnails when your server has generated them), play/pause, −10 s, +10 s, next episode, volume (up to 130 %), the time (click it to show the remaining time), subtitles, the settings gear and fullscreen.

The gear menu holds: **Continue on…** ([Handoff](#handoff)), **Quality**, **Chapters** (if [enabled](#preferences)), **Audio**, **Subtitles**, **Sound**, **Speed** (0.25× to 2×), **Shaders**, **Statistics**, **Keyboard shortcuts** and **Start over**. In a SyncPlay group it also shows the group.

### Direct play and transcoding

By default Lantern plays the original file as it is. **Quality** lets you ask the server to convert it, from 4K at 60 Mbps down to 360p, for a slow or metered connection. Playback resumes at the same position, and the choice is remembered.

- If the original cannot be played, Lantern asks the server to convert it (1080p, 20 Mbps).
- While transcoding, image-based subtitles (PGS, VobSub, DVB) are **burned in by the server**. Some other embedded subtitles are only available in original quality.
- If playback fails, the dialog offers **Retry**, **Try direct playback** or **Back to the catalog**.

### Audio and subtitle tracks

Lantern picks tracks from your [preferences](#preferences). It never picks audio description or commentary by itself. With subtitles on **Automatic**, you get only the forced lines when the audio is already in your subtitle language, and full subtitles otherwise. A track you choose by hand is carried over to the next episodes of the series.

### Sound

| Setting | Effect |
|---|---|
| **Output: Speakers / Headphones** | Headphones places 5.1 and 7.1 channels around you (MIT KEMAR) |
| **Dialogue boost** | Raises the center channel of surround tracks |
| **Night mode** | Narrows the gap between quiet and loud passages |
| **Volume normalization** | Same loudness from one video to another |

If your `libmpv` cannot spatialize, the menu says so. The desktop app has no HDMI passthrough option.

### Intros, credits and next episode

If your Jellyfin server provides media segments, buttons appear: **Skip intro**, **Skip recap**, **Skip credits**. Near the end of an episode, a **Next episode** card counts down 10 seconds, with **Play now** and **Cancel**. Intros and recaps can also be skipped automatically.

### Statistics

Press <kbd>i</kbd> for playback method (direct, transcoded or local), video and audio formats, output size and shaders, dropped frames, bitrate, cache, GPU, memory and processor use.

Your position is reported to the server every 10 seconds. If the connection drops, what could not be sent is sent at the next launch.

## Upscaling shaders

Shaders are small GPU programs that enlarge the picture more sharply than plain scaling. They are built into Lantern; there is nothing to download. They need GPU rendering and have no effect in software rendering.

### Choose the defaults

In **Preferences → Playback — defaults** there are two settings:

| Setting | Applies to | Choices | Default |
|---|---|---|---|
| **Anime upscaling** | Libraries whose name contains `anim` | None, Anime4K A, A+A, B, C, FSRCNNX | Anime4K A+A |
| **Movie and series upscaling** | Everything else | None, FSRCNNX + Krig, FSRCNNX only | FSRCNNX + Krig |

Movie and series upscaling only activates when the picture is enlarged by more than 1.3×. For local files, Lantern uses the anime setting if the path contains `anime`.

### Change them while watching

Open **gear → Shaders**:

- **Presets** applies a ready-made chain.
- **Combine: add / remove** builds your own chain file by file, applied in the order shown.

The change is remembered for that category (anime, or movies and series).

### Which preset?

| Preset | Meant for |
|---|---|
| Anime4K A (HQ) | Blurry or compressed 1080p |
| Anime4K B (HQ) | 720p, soft restoration |
| Anime4K C (HQ) | 480p or noisy sources: denoise and upscale |
| Anime4K A+A, B+B, C+A (HQ) | A second restoration pass on top; heavier |
| Anime4K A / B / C (fast) | Weaker GPUs |
| Movies and series (FSRCNNX + KrigBilateral) | Live action: **FSRCNNX** sharpens brightness edges, **KrigBilateral** reconstructs color |
| FSRCNNX x2 | Neural upscaling of edges only |
| FSRCNNX + Anime4K A+A | A combined chain |
| Thinner + darker lines | Line art |
| Light denoising | Mild grain or noise |

If you see dropped frames in the statistics panel, pick a **fast** preset or **None**.

## Offline downloads

1. Open a movie or episode page and choose **Download**.
2. Follow progress in **Downloads**.
3. Play it from there, with or without a connection.

- The original file is downloaded, with its external subtitles and poster. Two downloads run at once.
- Downloads belong to the account that made them. The page shows the space used.
- What you watch offline is recorded and sent to the server when it is reachable again.
- A download still in progress when you quit Lantern is abandoned; start it again.

## Local files and URLs

**Local files** needs no server:

- **Open a file…**
- **Paste a URL** takes the address on your clipboard (a direct link to a video; web pages such as video sites are not supported).
- Drop a video on the drop zone of that page.
- Reopen one of the last 12 from **Recent**.

## SyncPlay

Watch together with other people on the same server.

1. Open **SyncPlay**.
2. **Create a group**, or **Join** one of the open groups.
3. Start a movie or episode from the catalog: it starts for everyone.

Play, pause and seek are shared by the group. Everyone watches at normal speed: Lantern only changes it slightly (up to 5%, pitch kept) while it catches up with the group. **Leave the group** from the SyncPlay page or the player's gear menu. Your account must be allowed to use SyncPlay.

With the [server plugin](server-plugin.md#syncplay-events-and-reactions), you also see who paused, resumed or seeked, and can send quick reactions (😂 😮 ❤️ 🔥).

**Remote server (HTTPS):** SyncPlay needs a live WebSocket connection to Jellyfin's `/socket` address. If Lantern reports that it is not established while everything else works, configure your reverse proxy to forward WebSocket upgrades (with nginx: `proxy_http_version 1.1` and the `Upgrade` and `Connection` headers).

## Remote control

While Lantern is open and signed in, Jellyfin Web or the mobile app can pick it as a playback device and send it a video, then play, pause, stop, seek or jump to the next episode. Volume cannot be controlled remotely.

## Handoff

Start on the computer, finish on the TV, or the other way round. During playback, open **gear → Continue on…** and pick a device: playback stops here and continues there from the same position, with the same version, audio track and subtitles.

- The other device must be signed in to the same Jellyfin server with its app open. Lantern devices are listed first. No server plugin is needed.
- Other Jellyfin clients that accept remote control are listed too. The playback speed only follows to another Lantern.
- **Continue on…** is not shown for local files, nor in a SyncPlay group.

## Preferences

These choices apply to each new playback; the player's menu only changes the current video. **Restore defaults** resets them (language and last library are kept).

| Section | Setting | Choices (default first where relevant) |
|---|---|---|
| Appearance | Player color | Seven swatches or your own hex value |
| Playback — defaults | Quality | Original, 1080p 10 Mbps, 720p 4 Mbps, 480p 2 Mbps |
| | Audio language | French, English, Japanese, Spanish, German, Italian, Portuguese, Korean, Original |
| | Subtitles | Automatic, Full, Forced only, None |
| | Subtitle language | For Automatic and Full |
| | Speed | 1×; 0.5× to 2× |
| | Anime / Movie and series upscaling | See [shaders](#upscaling-shaders) |
| | Resume where I left off | On |
| | Skip intros automatically | Off (also skips recaps) |
| | Continue with the next episode | On |
| | Hide controls after | 1.5 s, 3 s, 5 s |
| Sound | Output, dialogue boost, night mode, normalization | See [sound](#sound) |
| Interface | Interface language | Français, English |
| | Open Lantern on | Home, Last library, Local files |
| | Start playback in fullscreen | |
| | Show statistics at launch | |
| | Show chapters | **Off.** Turn on for chapter marks, the chapters menu and chapter keys |
| Keyboard shortcuts | | See below |
| Server and accounts | Server status, accounts | See [accounts](getting-started.md#several-accounts-and-servers) |
| About | Version, updates, GitHub | See [updates](getting-started.md#updates) |

## Keyboard and mouse

| Action | Default keys |
|---|---|
| Play / pause | <kbd>Space</kbd>, <kbd>k</kbd> |
| Back / forward 5 s | <kbd>←</kbd> / <kbd>→</kbd> |
| Back / forward 10 s | <kbd>j</kbd> / <kbd>l</kbd> |
| Previous / next chapter | <kbd>PageUp</kbd>, <kbd>[</kbd> / <kbd>PageDown</kbd>, <kbd>]</kbd> |
| Skip intro or credits | <kbd>s</kbd> |
| Volume up / down | <kbd>↑</kbd> / <kbd>↓</kbd> |
| Mute | <kbd>m</kbd> |
| Next subtitles | <kbd>c</kbd> |
| Fullscreen | <kbd>f</kbd>, <kbd>F11</kbd> |
| Playback statistics | <kbd>i</kbd> |
| Shortcuts help | <kbd>?</kbd>, <kbd>F1</kbd> |
| Close the video | <kbd>Backspace</kbd>, <kbd>Ctrl</kbd>+<kbd>W</kbd> |
| Quit Lantern | <kbd>q</kbd>, <kbd>Ctrl</kbd>+<kbd>Q</kbd> |

Fixed keys: <kbd><</kbd> <kbd>></kbd> change the speed, <kbd>0</kbd>–<kbd>9</kbd> jump to 0–90 %, <kbd>Esc</kbd> closes a menu or panel, leaves fullscreen or goes back. Chapter keys need **Show chapters**.

**To rebind:** in **Preferences → Keyboard shortcuts**, click a shortcut and press the new key (<kbd>Esc</kbd> cancels). The new key replaces the old ones, and is removed from any other action. Reset one row with its reset icon, or everything with **Restore shortcuts**. Shortcuts are inactive while you type in a text field.

**Mouse:** click the video to play or pause, double-click for fullscreen, scroll to change the volume.

## Command line

```text
lantern [options] [file or URL]
```

| Option | Effect |
|---|---|
| `--fullscreen`, `-f` | Start in fullscreen |
| `--jellyfin-login <server>` | Sign in with Quick Connect from the terminal |
| `--jellyfin-test` | Check the connection to the server |
| `--jellyfin-play <id> [seconds]` | Play an item by its Jellyfin id |
| `--jellyfin-probe <id>`, `--jellyfin-tracks <id>` | Diagnostics for an item |

| Environment variable | Effect |
|---|---|
| `PLAYER_RENDER=readback` or `sw` | Force another rendering path (graphics troubleshooting) |
| `PLAYER_MPV_OPTS="key=value,key=value"` | Extra mpv options |
| `PLAYER_MPV_LOG=1` | Print mpv's log |
| `PLAYER_STATS=1` | Print statistics to the terminal |
| `RUST_LOG=warn` | Print application warnings |

Lantern does not read your own `mpv.conf` or mpv scripts.

## Where your data is kept

| Data | Linux | Windows |
|---|---|---|
| Preferences, accounts, recent files | `~/.local/state/lantern/` | `%APPDATA%\Lantern` |
| Offline downloads | `~/.local/share/lantern/offline/` | `%APPDATA%\Lantern\offline` |
| Extracted shaders | `~/.local/share/lantern/shaders/` | `%APPDATA%\Lantern\shaders` |
| Image cache | `~/.cache/lantern/` | `%LOCALAPPDATA%\Lantern` |

The `XDG_STATE_HOME`, `XDG_DATA_HOME` and `XDG_CACHE_HOME` variables are honored.

> [!WARNING]
> `jellyfin.json` and `accounts.json` contain your access tokens. Never share them, and remove them from anything you attach to a bug report.
