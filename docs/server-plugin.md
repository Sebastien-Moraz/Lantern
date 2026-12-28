# Server plugin: `Lantern.Server`

[← Documentation](README.md)

The plugin is optional. Lantern works without it; with it you get:

- **Subtitle quote search:** find a movie or episode from a line of dialogue.
- **SyncPlay events and reactions:** see who paused, resumed or seeked, and react.

- [Requirements](#requirements)
- [Install](#install)
- [First indexing](#first-indexing)
- [Settings](#settings)
- [Subtitle quote search](#subtitle-quote-search)
- [SyncPlay events and reactions](#syncplay-events-and-reactions)
- [Maintenance](#maintenance)

## Requirements

- **Jellyfin 12.4 or later.**
- Text subtitles (SRT, ASS/SSA, WebVTT, MOV text), embedded or external, for the titles you want to search.
- A Linux server for the read-rate limit and instant pausing. On other systems, see [Settings](#settings).

## Install

### From the dashboard

1. Open **Dashboard → Plugins → Manage Repositories** and add:

   ```text
   https://raw.githubusercontent.com/Sebastien-Moraz/Lantern/master/manifest.json
   ```

2. Install **Lantern** from the catalog.
3. Restart Jellyfin.

Jellyfin downloads later versions itself and applies them at the next restart.

### By hand

1. Download `Lantern.Server-<version>.zip` from [GitHub Releases](https://github.com/Sebastien-Moraz/Lantern/releases/latest), or build it with `scripts/build-plugin.sh` (needs `curl` and `zip`).
2. Extract it into `<Jellyfin data dir>/plugins/Lantern_<version>/`.
3. Restart Jellyfin.

## First indexing

The library is indexed by the scheduled task **Lantern: Index subtitles (Quotes)** (category **Lantern**), which runs daily at 03:00. To start right away, open **Dashboard → Scheduled Tasks** and run it. The first run on a large library can take a long time; the Jellyfin log ends with a count of indexed, unchanged, failed and removed items.

Newly added movies and episodes are also indexed about two minutes after they appear.

## Settings

**Dashboard → Plugins → Lantern**:

| Setting | Default | Meaning |
|---|---|---|
| **Preferred subtitle languages** | `fre,eng` | Three-letter codes, most preferred first. The server's metadata language comes next, then any text track. Changing it re-indexes at the next run |
| **Extraction timeout (minutes per file)** | `10` (1–120) | How long `ffmpeg` may take on one file. Pauses do not count |
| **Maximum read rate (MB/s)** | `30` | Keeps the disks available while indexing. `0` removes the limit. Linux only |
| **Pause indexing while someone is playing something** | On | Linux suspends at once, even mid-file; other systems wait until the current file is done. A paused player does not count |

For an English-first library, set the languages to `eng,fre`.

## Subtitle quote search

### How indexing works

- **One text track** is indexed per movie or episode, chosen by your preferred languages. Forced tracks come last; regular tracks come before hearing-impaired ones; external files before embedded ones.
- Image subtitles (PGS, VobSub, DVB) cannot be indexed: there is no OCR.
- Embedded tracks require `ffmpeg` to read the whole file. It runs at low priority, one file at a time.
- Lines are stored in a local SQLite full-text (FTS5) index, `lantern/quotes.db` in Jellyfin's data folder. Nothing is sent outside your server.
- Items whose video or subtitle files have not changed are skipped. Temporary errors are retried at the next run; a broken track is not extracted again until the item changes.

### Searching

In Lantern (desktop or TV), open **Search** and type at least two characters. Matches appear in the **Quotes** row, with exact phrases before lines that merely contain all the words. The last word may be incomplete. Choosing a result starts playback 2 seconds before the line.

You only see results from titles your account is allowed to see, including parental restrictions.

## SyncPlay events and reactions

In a [SyncPlay group](desktop.md#syncplay), the plugin tells Lantern players:

- who paused, resumed or seeked (Jellyfin alone does not say who),
- quick reactions: 😂 😮 ❤️ 🔥.

Nothing to configure. Only group members using Lantern receive these messages; other Jellyfin clients stay in sync but do not show them.

## Maintenance

| Task | How |
|---|---|
| Index now | Run the scheduled task |
| Change the schedule | Edit the task's triggers in the dashboard |
| Re-index after changing languages | Run the task |
| Rebuild from scratch | Stop Jellyfin, delete `lantern/quotes.db` (and any `quotes.db-*` files beside it), start Jellyfin, run the task |
| See errors | Jellyfin's log |

The plugin limits how many searches and reactions it accepts at once, to protect the server.

See also [Troubleshooting](troubleshooting.md#quote-search-finds-nothing).
