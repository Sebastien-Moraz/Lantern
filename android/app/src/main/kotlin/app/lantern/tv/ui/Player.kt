// The player: the video fills the screen, the controls appear over it.
//
// Remote: OK pauses, left/right seek, down reaches the buttons (audio, subtitles,
// quality, next episode), back hides the controls then leaves. The progress is reported
// to Jellyfin (resume position, "watched").
//
// The original file is played as is. A lower quality, an image subtitle or a format the
// device cannot decode goes through the server instead, which transcodes the video.
package app.lantern.tv.ui

import androidx.compose.animation.ExitTransition
import androidx.compose.animation.EnterTransition
import android.app.Activity
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.LinearEasing
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Size
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import app.lantern.tv.freeImages
import app.lantern.tv.player.COUNTDOWN
import app.lantern.tv.player.CutRetry
import app.lantern.tv.player.MediaNow
import app.lantern.tv.player.SystemMedia
import app.lantern.tv.player.prepareStart
import android.view.KeyEvent as AndroidKeyEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.Image
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.layout.ContentScale
import app.lantern.tv.decimal
import app.lantern.tv.jellyfin.trickplayFor
import app.lantern.tv.player.Trickplay
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.runtime.key
import java.time.LocalTime
import java.time.format.DateTimeFormatter
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.text.BasicText
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import app.lantern.tv.App
import app.lantern.tv.FloatingReaction
import app.lantern.tv.GroupSocial
import app.lantern.tv.SOCIAL_SHOWN
import app.lantern.tv.PlayerScreen
import app.lantern.tv.attempt
import app.lantern.tv.ScreenHold
import app.lantern.tv.catalogueChanged
import app.lantern.tv.catalogueStale
import app.lantern.tv.jellyfin.AskedTracks
import app.lantern.tv.jellyfin.Carry
import app.lantern.tv.jellyfin.Chapter
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.JellyfinException
import app.lantern.tv.jellyfin.MediaSegment
import app.lantern.tv.jellyfin.MediaSource
import app.lantern.tv.jellyfin.MediaStream
import app.lantern.tv.jellyfin.NO_SUBTITLE
import app.lantern.tv.jellyfin.PlaybackReport
import app.lantern.tv.jellyfin.QUALITIES
import app.lantern.tv.jellyfin.REACTIONS
import app.lantern.tv.jellyfin.RemoteCommand
import app.lantern.tv.jellyfin.RemoteSession
import app.lantern.tv.jellyfin.Quality
import app.lantern.tv.jellyfin.TICKS_PER_SEC
import app.lantern.tv.jellyfin.Tracks
import app.lantern.tv.jellyfin.currentAt
import app.lantern.tv.jellyfin.label
import app.lantern.tv.jellyfin.nextAfter
import app.lantern.tv.jellyfin.previousBefore
import app.lantern.tv.jellyfin.randomId
import app.lantern.tv.jellyfin.sameId
import app.lantern.tv.jellyfin.toTicks
import app.lantern.tv.leftScreen
import app.lantern.tv.screenHold
import app.lantern.tv.player.GroupPlayer
import app.lantern.tv.player.Mpv
import app.lantern.tv.player.PASSTHROUGH_IN_MPV
import app.lantern.tv.player.Sound
import app.lantern.tv.player.UpNext
import app.lantern.tv.player.triggerStart
import app.lantern.tv.player.passthroughFormats
import app.lantern.tv.player.Track
import app.lantern.tv.tr
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** A stream of the item: the original file, or a version transcoded by the server. */
private class Stream(
    val url: String,
    val sessionId: String,
    /** `null`: the original file, played as is. */
    val quality: Quality?,
    /** Transcoded stream: its only audio track. */
    val audio: MediaStream?,
    /** Transcoded stream: the image subtitle the server draws into the picture. */
    val burned: MediaStream?,
    /** Subtitles available as separate files: Jellyfin index → address. */
    val subtitleUrls: Map<Int, String>,
)

/** Tracks to select once the stream is opened. */
private class Wish(val audio: MediaStream?, val subtitle: MediaStream?)

/** Quality used when the server must transcode although the original was asked for. */
private val FALLBACK_QUALITY = Quality(1920, 1080, 20_000_000)

/** What is being played, and what Jellyfin knows about it. */
private class Playback(val client: Client, val item: Item, val source: MediaSource) {
    var stream by mutableStateOf<Stream?>(null)
    var wish: Wish? = null

    /** Where the stream being prepared starts, in seconds. */
    var opensAt = 0.0
    var segments by mutableStateOf<List<MediaSegment>>(emptyList())
    var next by mutableStateOf<Item?>(null)

    /** The next episode with its files, made ready near the end of this one. */
    var nextFiles: Item? = null

    /** Card announcing the next episode. */
    var upNext by mutableStateOf(UpNext())
    val audio = source.streams("Audio")

    /** The GPU of a TV box can draw this video (and the subtitles over it): 1080p at most, SDR. */
    val gpuCanDraw: Boolean = source.streams("Video").firstOrNull().let { v ->
        v != null && (v.height ?: 0) in 1..1088 && (v.width ?: 0) <= 1920 &&
            v.videoRangeType.orEmpty().uppercase().let { it.isEmpty() || it == "SDR" }
    }
    val subtitles = source.streams("Subtitle")

    /**
     * Prepares a stream: the original file when `quality` does not require less, and no
     * image subtitle (`burn`) has to be drawn by the server; a transcoded one otherwise
     * (`force`: transcoded in any case, the device cannot decode the original).
     */
    suspend fun prepare(quality: Quality?, start: Double, audio: MediaStream?, burn: MediaStream?, force: Boolean): Stream {
        val q = quality?.takeIf { it.needsTranscode(source) } ?: if (burn != null || force) quality ?: FALLBACK_QUALITY else null
        if (q == null) {
            val session = randomId()
            return Stream(
                url = client.streamUrl(item.id, source.id, session),
                sessionId = session,
                quality = null,
                audio = null,
                burned = null,
                subtitleUrls = subtitles.filter { it.isExternal }.associate { it.index to client.subtitleUrl(item.id, source.id, it) },
            )
        }
        val chosen = audio ?: this.audio.firstOrNull { it.index == source.defaultAudioStreamIndex } ?: this.audio.firstOrNull()
        val (transcoded, session) = client.transcodeInfo(item.id, source.id, q, start, chosen?.index, burn?.index)
        return Stream(
            url = client.absoluteUrl(transcoded.transcodingUrl.orEmpty()) + "&SegmentLength=2",
            sessionId = session,
            quality = q,
            audio = chosen,
            burned = burn,
            subtitleUrls = transcoded.mediaStreams
                .filter { it.kind == "Subtitle" && it.deliveryMethod == "External" && it.deliveryUrl != null }
                .associate { it.index to client.absoluteUrl(it.deliveryUrl!!) },
        )
    }

    /** A subtitle was chosen by hand: it no longer follows the audio track. */
    var subByHand = false

    /** Choices made by hand earlier in this series. */
    private fun carry(): Carry? = App.carry?.takeIf { it.first == item.seriesId }?.second

    /**
     * Tracks to start with, from the choices made in the series, otherwise the settings (see
     * `Tracks.pick`): never an image subtitle, which would need a transcode.
     */
    fun defaults(): Wish {
        val prefs = App.prefs
        val (a, s) = Tracks.pick(source, carry(), prefs.audio, prefs.subtitles, prefs.subLang)
        return Wish(a, s?.takeIf { !it.isImageSubtitle })
    }

    /** The tracks being played (or about to be), for another device. */
    fun tracksNow(tracks: List<Track>): AskedTracks {
        // (until the stream is open, mpv knows nothing of its tracks)
        val wish = wish
        if (wish == null && tracks.isEmpty()) return AskedTracks()
        val a = wish?.audio ?: currentAudio(tracks)
        val s = if (wish != null) stream?.burned ?: wish.subtitle else currentSubtitle(tracks)
        return AskedTracks(a?.index, s?.index ?: NO_SUBTITLE)
    }

    /** Subtitle going with the audio track `a`, by the settings (see `Tracks.subtitle`). */
    fun subtitleFor(a: MediaStream): MediaStream? {
        val prefs = App.prefs
        return Tracks.subtitle(source, a, null, prefs.audio, prefs.subtitles, prefs.subLang).takeIf { it?.isImageSubtitle != true }
    }

    /** A track chosen by hand: kept for the next episodes of the series. */
    fun rememberAudio(a: MediaStream) {
        val series = item.seriesId ?: return
        App.carry = series to (carry() ?: Carry()).copy(audio = Tracks.lang(a) ?: carry()?.audio)
    }

    fun rememberSubtitle(s: MediaStream?) {
        subByHand = true
        val series = item.seriesId ?: return
        App.carry = series to (carry() ?: Carry()).copy(sub = Tracks.subWish(s))
    }

    fun report(mpv: Mpv, finished: Boolean = false) = PlaybackReport(
        itemId = item.id,
        mediaSourceId = source.id,
        playSessionId = stream?.sessionId.orEmpty(),
        // at the end of the file, the full duration: the server marks the item "watched"
        positionTicks = ((if (finished && mpv.duration > 0) mpv.duration else mpv.pos) * TICKS_PER_SEC).toLong(),
        isPaused = mpv.paused,
        playMethod = if (stream?.quality != null) "Transcode" else "DirectStream",
    )

    /** mpv track of a text subtitle, `null` if it is a separate file not added yet. */
    private fun mpvSubtitle(stream: MediaStream, tracks: List<Track>): Track? {
        val subs = tracks.filter { it.type == "sub" }
        val url = this.stream?.subtitleUrls?.get(stream.index)
        if (url != null) return subs.firstOrNull { it.external == url }
        if (this.stream?.quality != null) return null // embedded tracks are absent from a transcoded stream
        val pos = subtitles.filterNot { it.isExternal }.indexOf(stream)
        return subs.filter { it.external == null }.getOrNull(pos)
    }

    /**
     * The tracks mpv opens the file with (its "aid" and "sid"), so that none changes once it
     * plays: a change then restarts the audio, which can lock mpv up with the direct hardware
     * decoder (The Grand Tour, whose sound starts late). `null`: its own choice.
     */
    fun startTracks(stream: Stream, wish: Wish): Pair<String?, String> {
        val aid = if (stream.quality == null) wish.audio?.let { audio.indexOf(it) }?.takeIf { it >= 0 }?.let { "${it + 1}" } else null
        val sub = wish.subtitle?.takeIf { stream.burned == null && stream.quality == null && !it.isExternal }
        val sid = sub?.let { subtitles.filterNot { s -> s.isExternal }.indexOf(it) }?.takeIf { it >= 0 }?.let { "${it + 1}" } ?: "no"
        return aid to sid
    }

    /** Original file only: a transcoded stream has a single audio track. */
    fun selectAudio(mpv: Mpv, stream: MediaStream) {
        mpv.tracks.filter { it.type == "audio" }.getOrNull(audio.indexOf(stream))?.let { mpv.selectAudio(it.id) }
    }

    /** Shows a text subtitle (`null`: none). */
    fun selectText(mpv: Mpv, stream: MediaStream?) {
        if (stream == null) return mpv.selectSubtitle(null)
        val track = mpvSubtitle(stream, mpv.tracks)
        val url = this.stream?.subtitleUrls?.get(stream.index)
        when {
            track != null -> mpv.selectSubtitle(track.id)
            url != null -> mpv.addSubtitle(url, stream.label, stream.language.orEmpty())
        }
    }

    fun currentAudio(tracks: List<Track>): MediaStream? =
        stream?.audio ?: audio.getOrNull(tracks.filter { it.type == "audio" }.indexOfFirst { it.selected })

    fun currentSubtitle(tracks: List<Track>): MediaStream? =
        stream?.burned ?: subtitles.firstOrNull { !it.isImageSubtitle && mpvSubtitle(it, tracks)?.selected == true }
}

/** The title asked of the player last, to try it again. */
private class Asked(val itemId: String, val start: Double?, val sourceId: String?, val tracks: AskedTracks)

/** Devices the playback can go on on, or why they are not known. */
private class Devices(val found: List<RemoteSession>, val error: String? = null)

/** What the player is busy with, in the app's scope: it can outlive the page, or be given up. */
private class Work {
    /** A title or another quality is being opened: one at a time, the last one asked for. */
    var opening: Job? = null

    /** Segments and next episode of the title. */
    var extras: Job? = null

    /** The server is being told that a stream is over. */
    var closing: Job? = null
    var asked: Asked? = null

    /** Paused since the last title was asked for (by the user, the system, or left): what is being opened starts paused. */
    var stayPaused = false
}

private val HOUR = DateTimeFormatter.ofPattern("HH:mm")

/** Segments with a "Passer" button, and those skipped by themselves (setting). */
private val SKIPPABLE = setOf("Intro", "Outro", "Recap")
private val AUTO_SKIPPED = setOf("Intro", "Recap")

/** Subtitles with a style of their own (see `Mpv.drawSubtitles`). */
private val STYLED = setOf("ass", "ssa")

private enum class Menu { Audio, Subtitles, Settings, Quality, Sound, Speed, Chapters, Group, Devices }

/** Menus opened from "Réglages": back returns to it. */
private val SUBMENUS = setOf(Menu.Quality, Menu.Sound, Menu.Speed, Menu.Chapters, Menu.Group, Menu.Devices)

/** Playback speeds on offer. */
internal val SPEEDS = listOf(0.5, 0.75, 1.0, 1.25, 1.5, 2.0)

/** "1,25×", "1×". */
internal fun fmtSpeed(speed: Double) = decimal(speed.toString().removeSuffix(".0")) + "×"

/**
 * A line of a menu. `detail`: second line (current value); `opens`: leads to another
 * menu (`id`: which one) instead of closing; `stays`: a switch, the menu stays open.
 */
internal class Choice(
    val label: String,
    val current: Boolean,
    val detail: String? = null,
    val opens: Boolean = false,
    val id: Any? = null,
    val stays: Boolean = false,
    val onClick: () -> Unit,
)

@Composable
fun Player(screen: PlayerScreen) {
    val context = LocalContext.current
    val mpv = remember { Mpv(context) }
    // opened by the SyncPlay group: pauses, seeks and stops go through it while it is followed
    val group = remember { screen.entry?.let { entry -> App.sync?.let { GroupPlayer(it, entry, mpv) } } }
    fun followed(): GroupPlayer? = group?.takeIf { it.following }
    var playback by remember { mutableStateOf<Playback?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    val work = remember { Work() }
    val cutRetry = remember { CutRetry() }
    val lifecycle = LocalLifecycleOwner.current.lifecycle

    var controls by remember { mutableStateOf(true) }
    var menu by remember { mutableStateOf<Menu?>(null) }
    // the menu just left for the settings: its line has the focus there
    var menuLeft by remember { mutableStateOf<Menu?>(null) }
    // any key press restarts the delay before the controls hide
    var activity by remember { mutableIntStateOf(0) }
    // position being chosen with left/right, applied once the presses stop
    var seekTarget by remember { mutableStateOf<Double?>(null) }
    // the time and preview above the bar stay a moment after the last left/right press
    var seekPulse by remember { mutableIntStateOf(0) }
    var seeking by remember { mutableStateOf(false) }
    LaunchedEffect(seekPulse) {
        if (seekPulse == 0) return@LaunchedEffect
        seeking = true
        delay(1600)
        seeking = false
    }
    var rootFocused by remember { mutableStateOf(false) }
    // the video, or a control over it, has the focus
    var focusInside by remember { mutableStateOf(false) }
    val retryFocus = remember { FocusRequester() }
    // statistics panel: `null` when hidden
    var stats by remember { mutableStateOf<List<Pair<String, String>>?>(null) }
    var showStats by remember { mutableStateOf(App.prefs.statsAtLaunch) }
    var wantButtons by remember { mutableStateOf(false) }
    // short message at the top right (quality change…)
    var notice by remember { mutableStateOf<String?>(null) }
    val root = remember { FocusRequester() }
    val buttons = remember { FocusRequester() }
    val skipFocus = remember { FocusRequester() }
    val upNextFocus = remember { FocusRequester() }
    // the skip button shows by itself for a few seconds when a segment starts, then only
    // with the controls
    var skipFresh by remember { mutableStateOf(false) }
    // segments already skipped automatically: seeking back into one does not skip it again
    val autoSkipped = remember { mutableSetOf<Pair<String, Double>>() }

    // devices of the "Continuer sur…" menu: `null` while they are looked for
    var devices by remember { mutableStateOf<Devices?>(null) }

    var leaving by remember { mutableStateOf(false) }

    /** Ends a stream on the server: final position, and the transcoding if there is one. */
    suspend fun close(p: Playback, report: PlaybackReport) {
        if (runCatching { p.client.reportStopped(report) }.isFailure) App.keepPendingStop(p.client.session, report)
        if (report.playMethod == "Transcode") p.client.stopTranscoding(report.playSessionId)
    }

    /**
     * The current stream of `p` is over: the server is told, whatever becomes of the player.
     * From then on `p` has no stream, so its end is told only once.
     */
    fun closeStream(p: Playback, report: PlaybackReport): Job {
        p.stream = null
        val before = work.closing
        return App.scope.launch {
            before?.join()
            close(p, report)
            catalogueStale = true
        }.also { work.closing = it }
    }

    /** Opens a stream of `p` at `pos` seconds, in place of the current one. */
    suspend fun open(p: Playback, quality: Quality?, pos: Double, audio: MediaStream?, burn: MediaStream?, wish: Wish, force: Boolean = false) {
        p.opensAt = pos
        val old = p.stream?.let { p.report(mpv) }
        val stream = p.prepare(quality, pos, audio, burn, force)
        // (the page was left meanwhile: the server must not hear of a playback that never ends)
        if (!mpv.alive || leaving) return
        if (old != null) {
            val closing = closeStream(p, old)
            // (the server's encoder is freed before another one is asked for)
            if (old.playMethod == "Transcode") closing.join()
            if (!mpv.alive || leaving) return
        }
        p.stream = stream
        p.wish = wish
        // the output chosen before the file opens: switching it after starts the decoder again
        mpv.closeFile()
        mpv.drawSubtitles(stream.quality == null && stream.burned == null && p.gpuCanDraw &&
            wish.subtitle?.codec?.lowercase() in STYLED)
        val shared = followed()
        shared?.opening(again = old != null)
        mpv.load(stream.url, pos, p.startTracks(stream, wish), startPaused = shared != null || work.stayPaused)
        // (the end of the stream before must not reach the server after this start)
        work.closing?.join()
        runCatching { p.client.reportStart(p.report(mpv)) }
    }

    /**
     * Opens an item (its version `sourceId`): its record (`known` if it is already there), the
     * stream, and meanwhile the extras (segments, next episode). `tracks`: those to play it
     * with, in place of the default ones.
     */
    fun play(
        itemId: String,
        start: Double?,
        sourceId: String? = null,
        finished: Boolean = mpv.ended,
        known: Item? = null,
        tracks: AskedTracks = AskedTracks(),
    ) {
        work.opening?.cancel()
        work.extras?.cancel()
        work.asked = Asked(itemId, start, sourceId, tracks)
        work.stayPaused = false
        cutRetry.reset()
        error = null
        val previous = playback
        val ending = previous?.stream?.let { previous.report(mpv, finished) }
        val closing = if (previous != null && ending != null) closeStream(previous, ending) else null
        work.opening = App.scope.launch {
            // (the server's encoder is freed first)
            if (ending?.playMethod == "Transcode") closing?.join()
            val client = App.client
            attempt({ error = it }) {
                val item = known?.takeIf { sameId(it.id, itemId) && it.mediaSources.isNotEmpty() } ?: client.playerItem(itemId)
                val source = item.source(sourceId)
                if (source == null) {
                    error = tr("aucun fichier lisible pour cet élément", "no playable file for this item")
                    return@attempt
                }
                val p = Playback(client, item, source)
                playback = p
                // (a version is an item of its own for the server: its cut has its own timings)
                val timed = if (item.mediaSources.size > 1) source.id else item.id
                work.extras = App.scope.launch {
                    launch { runCatching { p.segments = client.mediaSegments(timed) } }
                    if (item.kind == "Episode") launch { runCatching { p.next = client.nextEpisode(item) } }
                }
                val (audio, sub) = p.defaults().let { tracks.over(it.audio to it.subtitle, source) }
                // (an image subtitle can only have been asked for: the server draws it)
                val burn = sub?.takeIf { it.isImageSubtitle }
                open(p, App.quality, start ?: if (App.prefs.resume) item.resumeSecs else 0.0, audio, burn, Wish(audio, sub.takeIf { burn == null }))
            }
        }
    }

    /** After an error: from where the video stopped, or what could not be opened again. */
    fun retry() {
        val p = playback
        val asked = work.asked ?: return
        if (p?.stream != null) play(p.item.id, mpv.pos, p.source.id, finished = false, known = p.item, tracks = asked.tracks)
        else play(asked.itemId, asked.start, asked.sourceId, finished = false, tracks = asked.tracks)
    }

    /**
     * Goes on to the next episode (for the whole group if there is one). `finished`: the
     * current one reached its end, it is reported as watched. It is paused while the next
     * one is prepared.
     */
    fun playNext(finished: Boolean = false) {
        val p = playback ?: return
        val next = p.next ?: return
        val sync = App.sync
        if (sync != null) {
            // (the group may refuse it: it can be asked for again then)
            if (!sync.launching) {
                p.upNext = p.upNext.start()
                sync.launch(next.id, null, null)
            }
            return
        }
        // (asked for twice, by the countdown and a key for instance)
        if (p.upNext.started) return
        p.upNext = p.upNext.start()
        mpv.pause(true)
        play(next.id, null, finished = finished, known = p.nextFiles)
    }

    fun pause(value: Boolean) {
        work.stayPaused = value
        val shared = followed()
        if (shared != null) shared.askPause(value) else mpv.pause(value)
    }

    fun seekTo(secs: Double) {
        val shared = followed() ?: return mpv.seekTo(secs)
        shared.askSeek(secs)
        // (the bar goes there at once; the group follows in a moment)
        mpv.pos = secs
    }

    /** Reopens the current item at the current position with another quality or track. */
    fun reload(quality: Quality?, audio: MediaStream?, burn: MediaStream?, subtitle: MediaStream?, message: String, force: Boolean = false) {
        val p = playback ?: return
        // (the next episode is on its way)
        if (p.upNext.started && App.sync == null) return
        notice = message
        work.stayPaused = false
        cutRetry.opened()
        val pos = if (p.stream != null) mpv.pos else p.opensAt
        work.opening?.cancel()
        work.opening = App.scope.launch {
            attempt({ notice = tr("Changement impossible : $it", "Could not change: $it") }) {
                open(p, quality, pos, audio, burn, Wish(audio, subtitle), force)
            }
        }
    }

    fun cutMessage() = tr("la lecture s'est arrêtée à ${fmtTime(mpv.pos)} : la connexion au serveur a sans doute été perdue", "playback stopped at ${fmtTime(mpv.pos)}: the connection to the server was probably lost")

    /**
     * The stream was cut (or could not be opened again after a cut): opened again in a moment
     * where it stopped, with the same tracks. `false` when it has been tried enough (see `CutRetry`).
     */
    fun recover(): Boolean {
        val p = playback ?: return false
        val stream = p.stream ?: return false
        // (the next episode is on its way)
        if (leaving || (p.upNext.started && App.sync == null)) return false
        // (paused between two tries: it stays so)
        val first = !cutRetry.pending
        val wait = cutRetry.next(mpv.pos) ?: return false
        if (first) work.stayPaused = false
        val wish = p.wish ?: Wish(p.currentAudio(mpv.tracks), p.currentSubtitle(mpv.tracks)?.takeIf { !it.isImageSubtitle })
        followed()?.opening(again = true)
        mpv.buffering = true
        notice = tr("Connexion perdue, reprise de la lecture…", "Connection lost, resuming playback…") + " (${cutRetry.tries}/${cutRetry.max})"
        work.opening?.cancel()
        work.opening = App.scope.launch {
            delay(wait)
            attempt({ if (!recover()) error = cutMessage() }) {
                // (`mpv.pos`: the user may have moved meanwhile)
                open(p, stream.quality, mpv.pos, wish.audio, stream.burned, wish, force = stream.quality != null)
            }
        }
        return true
    }

    // the surface is given back first (a moment), then the page closes
    fun leave() {
        if (leaving) return
        leaving = true
        work.opening?.cancel()
        followed()?.stop()
        App.scope.launch {
            mpv.letGo()
            // (another playback may have taken its place meanwhile: it stays)
            if (App.stack.lastOrNull() === screen) App.back()
        }
    }

    /**
     * Goes on with the playback on another device: paused here, and closed once the server has
     * passed it on (left open, its reports would put the resume point back to where it stands here).
     */
    fun handOff(target: RemoteSession) {
        val p = playback ?: return
        val pos = seekTarget ?: if (p.stream != null) mpv.pos else p.opensAt
        val tracks = p.tracksNow(mpv.tracks)
        val speed = mpv.speed
        pause(true)
        notice = tr("Envoi vers ${target.deviceName}…", "Sending to ${target.deviceName}…")
        App.scope.launch {
            if (p.stream != null) runCatching { p.client.reportProgress(p.report(mpv)) }
            try {
                p.client.sendPlayCommand(target.sessionId, p.item.id, toTicks(pos), p.source.id, tracks.audio, tracks.subtitle)
            } catch (e: JellyfinException) {
                notice = tr("Envoi impossible : ${e.message}", "Could not send: ${e.message}")
                return@launch
            }
            // (it plays all the same without its speed)
            // (1× too: the other may be playing faster, or start so by default)
            if (target.isLantern) runCatching { p.client.sendPlaybackRate(target.sessionId, speed) }
            App.say(tr("La lecture continue sur ${target.deviceName}", "Playback continues on ${target.deviceName}"))
            // (unless something else plays by now)
            if (mpv.alive && playback === p) leave()
        }
    }

    /** A command that does not come from the remote: another Jellyfin client, or the system. */
    fun obey(command: RemoteCommand) {
        if (leaving) return
        when (command) {
            RemoteCommand.PlayPause -> pause(!mpv.paused)
            RemoteCommand.Pause -> pause(true)
            RemoteCommand.Unpause -> pause(false)
            RemoteCommand.Stop -> leave()
            RemoteCommand.NextTrack -> playNext()
            is RemoteCommand.Seek -> if (mpv.loaded) {
                // (takes the place of a position being chosen with left/right)
                seekTarget = null
                seekTo(if (mpv.duration > 0) command.secs.coerceAtMost((mpv.duration - 1).coerceAtLeast(0.0)) else command.secs)
                seekPulse++
            }
            else -> {} // (see `App.onRemote`)
        }
        activity++
        controls = true
    }

    val system = remember {
        SystemMedia(context) { command ->
            // (nothing starts while another app is on the screen, nor behind an error)
            val allowed = when (command) {
                RemoteCommand.Pause, RemoteCommand.Stop -> true
                else -> error == null && lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)
            }
            if (allowed) obey(command)
        }
    }

    // the "Son" setting, applied before the first file and each time it changes
    val formats = remember { passthroughFormats(context) }
    LaunchedEffect(App.sound) { mpv.applySound(App.sound, formats) }

    LaunchedEffect(Unit) {
        runCatching { root.requestFocus() }
        freeImages(context)
        mpv.applySound(App.sound, formats)
        // (once: the next episodes keep the speed chosen in the menu)
        // (a group plays at the normal speed)
        if (group == null) mpv.setSpeed(screen.rate?.value ?: App.prefs.speed)
        play(screen.itemId, screen.start, screen.sourceId, known = screen.item, tracks = screen.tracks)
    }

    // another device hands its playback off with its speed, or changes it
    LaunchedEffect(screen.rate) {
        val rate = screen.rate ?: return@LaunchedEffect
        if (group == null) mpv.setSpeed(rate.value)
    }

    // the devices the playback can go on on, looked for each time their menu opens
    LaunchedEffect(menu == Menu.Devices) {
        devices = null
        if (menu != Menu.Devices) return@LaunchedEffect
        val client = playback?.client ?: return@LaunchedEffect
        devices = try {
            Devices(client.listSessions())
        } catch (e: JellyfinException) {
            Devices(emptyList(), e.message)
        }
    }

    if (group != null) {
        LaunchedEffect(group) { group.run(onStop = { leave() }) }
        // not playable here: the others go on without this player
        LaunchedEffect(error) { if (error != null && group.following) App.sync?.lost() }
        // the group is gone, and its reactions with it: one of them may have had the focus
        LaunchedEffect(App.sync == null) {
            if (App.sync != null) return@LaunchedEffect
            delay(50)
            if (!focusInside && menu == null && error == null) runCatching { root.requestFocus() }
        }
    }

    // the screen stays on during playback; the final position is sent when leaving
    DisposableEffect(Unit) {
        val window = (context as? Activity)?.window
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val hold = ScreenHold(
            release = {
                work.stayPaused = true
                // (a group would take the pause for its own: it is left in a moment)
                if (followed() == null) mpv.pause(true)
                mpv.releaseSurface()
            },
            regain = { mpv.regainSurface() },
        )
        screenHold = hold
        onDispose {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            if (screenHold === hold) screenHold = null
            work.opening?.cancel()
            work.extras?.cancel()
            system.release()
            val last = playback
            val report = last?.stream?.let { last.report(mpv, finished = mpv.ended) }
            mpv.destroy()
            if (last != null && report != null) {
                last.client.played(last.source.id, mpv.pos)
                // (until the server knows, the pages do not trust the position they have)
                catalogueStale = true
                closeStream(last, report)
            }
            // the catalogue underneath catches up, once the server has the final position
            val closing = work.closing
            if (closing != null || catalogueStale) App.scope.launch {
                closing?.join()
                catalogueChanged()
            }
        }
    }

    // the app leaves the screen (home button, standby): pause
    // (not for the times it did before this playback)
    val leftBefore = remember { leftScreen }
    LaunchedEffect(leftScreen) {
        if (leftScreen > leftBefore) {
            work.stayPaused = true
            mpv.pause(true)
        }
    }

    // once the stream is opened: the tracks asked for (the server's preferences at first)
    val current = playback
    val stream = current?.stream

    // what the system shows and drives (its position moves every second: followed out of the composition)
    LaunchedEffect(current) {
        val item = current?.item ?: return@LaunchedEffect
        snapshotFlow {
            MediaNow(
                title = item.seriesName ?: item.name,
                subtitle = if (item.kind == "Episode") listOfNotNull(item.episodeCode, item.name).joinToString(" · ") else null,
                duration = mpv.duration,
                pos = mpv.pos,
                speed = mpv.speed,
                paused = mpv.paused || error != null,
                waiting = !mpv.loaded || mpv.buffering,
                hasNext = current.next != null,
            )
        }.collect { system.update(it) }
    }

    LaunchedEffect(stream, mpv.loaded) {
        if (current == null || stream == null || !mpv.loaded) return@LaunchedEffect
        current.wish?.let { wish ->
            current.wish = null
            if (stream.quality == null) wish.audio?.let { current.selectAudio(mpv, it) }
            current.selectText(mpv, if (stream.burned == null) wish.subtitle else null)
        }
        // no hardware decoder for this format: nothing is shown, the server converts it
        if (stream.quality == null) {
            delay(2500)
            if (!mpv.hardwareDecoding()) {
                reload(App.quality, current.currentAudio(mpv.tracks), null, current.currentSubtitle(mpv.tracks),
                    tr("Format non décodé par l'appareil : conversion par le serveur", "Format not decoded by the device: converted by the server"), force = true)
            }
        }
    }

    // styled subtitles (ASS) drawn by mpv as on the desktop: only for the original file,
    // and a picture the GPU can take (1080p at most, SDR)
    val shownSub = current?.currentSubtitle(mpv.tracks)
    val styled = stream != null && stream.quality == null && shownSub != null &&
        shownSub.codec?.lowercase() in STYLED && current.gpuCanDraw
    // only for the file opened and its own tracks: while the next one opens, the tracks of the
    // last one (or none yet) would switch the output back and forth, which can lock the
    // hardware decoder up; `open` has already chosen the output of the new file
    val settled = mpv.loaded && stream != null && mpv.url == stream.url
    LaunchedEffect(styled, settled) { if (settled) mpv.drawSubtitles(styled) }

    // previews of the progress bar, shown while seeking
    val trickplay = remember(current) {
        current?.item?.trickplayFor(current.source.id)?.let { Trickplay(current.client, current.item.id, current.source.id, it) }
    }
    DisposableEffect(trickplay) { onDispose { trickplay?.close() } }
    var preview by remember(trickplay) { mutableStateOf<ImageBitmap?>(null) }
    // (what follows the position goes through `derivedStateOf`: this whole page is not to be
    // composed again every second, only when the result changes)
    val previewIndex = remember(trickplay) { derivedStateOf { if (seeking) trickplay?.index(seekTarget ?: mpv.pos) else null } }.value
    LaunchedEffect(previewIndex) {
        val t = trickplay ?: return@LaunchedEffect
        val i = previewIndex ?: return@LaunchedEffect
        // (the previous preview stays until this one is ready: no flicker while seeking)
        t.cached(i)?.let { preview = it } ?: t.thumb(i)?.let { preview = it }
    }

    // progress sent every 10 s, and right away on pause / resume
    LaunchedEffect(stream, mpv.loaded, mpv.paused) {
        if (current == null || stream == null || !mpv.loaded) return@LaunchedEffect
        while (true) {
            runCatching { current.client.reportProgress(current.report(mpv)) }
            delay(10_000)
        }
    }

    // end of the file: next episode, otherwise back to the catalogue
    LaunchedEffect(mpv.ended) {
        if (!mpv.ended) return@LaunchedEffect
        val p = playback
        val shared = followed()
        when {
            // (one player goes on with the next episode for all; the others wait for it)
            shared != null && App.sync?.leader != true -> {
                App.sync?.unfollow()
                leave()
            }
            // (the next episode is already being prepared)
            p?.upNext?.started == true -> {}
            p?.next != null && p.upNext.followsEnd && App.prefs.autoNext -> playNext(finished = true)
            else -> leave()
        }
    }

    // near the end: the next episode is made ready, to start at once
    val preparing = remember(current) {
        derivedStateOf {
            current?.next != null && mpv.loaded && mpv.url == current.stream?.url &&
                prepareStart(mpv.duration, current.segments)?.let { mpv.pos >= it } == true
        }
    }.value
    LaunchedEffect(current, preparing) {
        val next = current?.next
        if (!preparing || next == null) return@LaunchedEffect
        runCatching {
            val files = current.nextFiles ?: current.client.playerItem(next.id).also { current.nextFiles = it }
            current.client.warmUp(files, if (App.prefs.resume) files.resumeSecs else 0.0)
        }
    }

    // the "Épisode suivant" card and its countdown, in whole seconds (its bar moves by itself,
    // see `UpNextCard`)
    LaunchedEffect(Unit) {
        var last = SystemClock.elapsedRealtime()
        while (true) {
            delay(1000)
            val now = SystemClock.elapsedRealtime()
            val dt = (now - last) / 1000.0
            last = now
            val p = playback ?: continue
            // until the file is open, the position is still the previous one's
            if (!mpv.loaded || mpv.url != p.stream?.url || mpv.duration <= 0) continue
            val canAutoNext = App.prefs.autoNext && (followed() == null || App.sync?.leader == true)
            val trigger = if (p.next != null && canAutoNext) triggerStart(mpv.duration, p.segments) else null
            val running = !mpv.paused && !mpv.buffering && menu == null && seekTarget == null && error == null && !leaving
            p.upNext = p.upNext.tick(mpv.pos, trigger, dt, running)
            if (p.upNext.due) playNext(finished = true)
        }
    }

    // (`mpv.url`: a second failure may follow the first too fast for `failed` to be seen changing)
    LaunchedEffect(mpv.failed, mpv.url) {
        if (!mpv.failed) return@LaunchedEffect
        val afterCut = cutRetry.pending
        if (afterCut && recover()) return@LaunchedEffect
        error = if (afterCut) cutMessage() else tr("le fichier n'a pas pu être ouvert", "the file could not be opened")
    }

    LaunchedEffect(mpv.cutOff, mpv.url) {
        if (mpv.cutOff && !recover()) error = cutMessage()
    }
    LaunchedEffect(mpv.loaded, mpv.url) {
        if (mpv.loaded) cutRetry.opened()
    }

    // statistics refreshed every second while shown (read off the main thread)
    LaunchedEffect(showStats) {
        if (!showStats) {
            stats = null
            return@LaunchedEffect
        }
        while (true) {
            val method = when (val q = playback?.stream?.quality) {
                null -> tr("Directe, sans transcodage", "Direct, without transcoding")
                else -> tr("Transcodée par le serveur · ${q.label}", "Transcoded by the server · ${q.label}")
            }
            stats = listOf(tr("Lecture", "Playback") to method) + mpv.stats()
            delay(1000)
        }
    }

    LaunchedEffect(notice) {
        if (notice != null) {
            delay(4000)
            notice = null
        }
    }

    // left/right: the seek is sent once the presses stop
    LaunchedEffect(seekTarget) {
        val target = seekTarget ?: return@LaunchedEffect
        delay(450)
        seekTo(target)
        seekTarget = null
    }

    // the card takes the place of the "Passer" button, and the focus when it shows
    val upNextShown = remember(current) {
        derivedStateOf { current?.upNext?.visible == true && current.next != null && menu == null && error == null }
    }.value

    // the controls hide on their own while the video plays
    LaunchedEffect(activity, mpv.paused, menu, seekTarget) {
        if (mpv.paused || menu != null || seekTarget != null) return@LaunchedEffect
        delay(App.prefs.hideAfter * 1000L)
        controls = false
    }
    LaunchedEffect(controls, menu) {
        if (!controls && menu == null && error == null) runCatching { (if (upNextShown) upNextFocus else root).requestFocus() }
    }
    LaunchedEffect(wantButtons, controls) {
        if (wantButtons && controls) {
            runCatching { buttons.requestFocus() }
            wantButtons = false
        }
    }

    val segment = remember(current) {
        derivedStateOf { current?.segments?.firstOrNull { it.kind in SKIPPABLE && mpv.pos >= it.start && mpv.pos < it.end - 1 } }
    }.value
    val showChapters = App.prefs.showChapters
    // (read by the menus only)
    val chapterNow = remember(current, showChapters) {
        derivedStateOf { if (showChapters) current?.item?.chapters?.currentAt(mpv.pos) else null }
    }
    // credits running to the end of the file: skipping them ends the item
    val segmentEndsFile = segment != null && segment.kind == "Outro" && mpv.duration > 0 && segment.end >= mpv.duration - 3

    LaunchedEffect(upNextShown) {
        // (a menu keeps its own focus, and so do the controls: the user is choosing something
        // there. The card gets it once they hide, or with the up key)
        if (menu != null || error != null) return@LaunchedEffect
        if (upNextShown) {
            if (!controls && seekTarget == null) runCatching { upNextFocus.requestFocus() }
        } else {
            // (the card may have gone with the focus)
            delay(50)
            if (!controls || !focusInside) runCatching { root.requestFocus() }
        }
    }

    /** The card is dismissed: the focus it had goes back to the video. */
    fun cancelUpNext() {
        current?.let { it.upNext = it.upNext.cancel() }
        runCatching { root.requestFocus() }
    }

    // an error takes the place of the controls: the focus goes to its button, then back
    var failedOnce by remember { mutableStateOf(false) }
    LaunchedEffect(error != null) {
        if (error != null) {
            failedOnce = true
            menu = null
            runCatching { retryFocus.requestFocus() }
        } else if (failedOnce) {
            runCatching { root.requestFocus() }
        }
    }

    fun seekBy(delta: Double) {
        if (!mpv.loaded) return
        val max = (mpv.duration - 1).coerceAtLeast(0.0)
        seekTarget = ((seekTarget ?: mpv.pos) + delta).coerceIn(0.0, max)
        seekPulse++
        controls = true
    }

    /** Goes to the chapter `index` of the item, and names it. */
    fun seekToChapter(index: Int) {
        val chapters = current?.item?.chapters ?: return
        val chapter = chapters.getOrNull(index) ?: return
        if (!mpv.loaded) return
        seekTarget = null
        seekTo(chapter.startSecs)
        notice = chapters.label(index)
    }

    fun skipSegment() {
        val s = segment ?: return
        skipFresh = false
        when {
            // credits up to the end: straight to the next episode, which the button names
            segmentEndsFile && current?.next != null -> playNext(finished = true)
            // (the end of the file is handled above: back to the catalogue)
            segmentEndsFile -> if (followed() != null) leave() else mpv.ended = true
            else -> seekTo(s.end)
        }
    }

    LaunchedEffect(segment) {
        val s = segment ?: return@LaunchedEffect
        val id = (current?.item?.id ?: "") to s.start
        // (in a group, one player skips them for all)
        val mine = followed() == null || App.sync?.leader == true
        if (App.prefs.autoSkip && mine && s.kind in AUTO_SKIPPED && id !in autoSkipped) {
            autoSkipped += id
            notice = if (s.kind == "Intro") tr("Intro passée", "Intro skipped") else tr("Résumé passé", "Recap skipped")
            seekTo(s.end)
        }
    }
    // shown alone for 8 s when the segment starts, and again each time the controls hide
    LaunchedEffect(segment, controls) {
        if (segment == null) {
            skipFresh = false
            return@LaunchedEffect
        }
        skipFresh = true
        if (controls) return@LaunchedEffect
        delay(8000)
        skipFresh = false
    }

    // commands of another Jellyfin client (web, phone) driving this one
    LaunchedEffect(Unit) {
        App.remoteCommands.collect { obey(it) }
    }

    /** Keys while the video itself has the focus (no button, no menu). */
    fun videoKey(event: KeyEvent): Boolean {
        if (event.type != KeyEventType.KeyDown || error != null) return false
        activity++
        // held key: larger and larger steps
        val step = 10.0 * (1 + event.nativeKeyEvent.repeatCount / 6).coerceAtMost(6)
        when (event.key) {
            Key.DirectionCenter, Key.Enter, Key.NumPadEnter -> {
                // (the skip button, shown alone, answers OK)
                if (segment != null && skipFresh && !controls && !upNextShown) {
                    skipSegment()
                } else {
                    pause(!mpv.paused)
                    controls = true
                }
            }
            Key.DirectionLeft -> seekBy(-step)
            Key.DirectionRight -> seekBy(step)
            Key.DirectionUp -> {
                if (upNextShown) runCatching { upNextFocus.requestFocus() }
                else if (controls && segment != null) runCatching { skipFocus.requestFocus() }
                controls = true
            }
            Key.DirectionDown -> {
                controls = true
                wantButtons = true
            }
            else -> return false
        }
        return true
    }

    /** Keys of the remote dedicated to playback, whatever has the focus. */
    fun mediaKey(event: KeyEvent): Boolean {
        if (error != null) return false
        val code = event.nativeKeyEvent.keyCode
        val handled = when (code) {
            AndroidKeyEvent.KEYCODE_MEDIA_PLAY_PAUSE -> { if (event.type == KeyEventType.KeyDown) pause(!mpv.paused); true }
            AndroidKeyEvent.KEYCODE_MEDIA_PLAY -> { if (event.type == KeyEventType.KeyDown) pause(false); true }
            AndroidKeyEvent.KEYCODE_MEDIA_PAUSE -> { if (event.type == KeyEventType.KeyDown) pause(true); true }
            AndroidKeyEvent.KEYCODE_MEDIA_STOP -> { if (event.type == KeyEventType.KeyDown) leave(); true }
            AndroidKeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> { if (event.type == KeyEventType.KeyDown) seekBy(30.0); true }
            AndroidKeyEvent.KEYCODE_MEDIA_REWIND -> { if (event.type == KeyEventType.KeyDown) seekBy(-30.0); true }
            AndroidKeyEvent.KEYCODE_MEDIA_NEXT -> { if (event.type == KeyEventType.KeyDown) playNext(); true }
            // chapters: only on remotes (or keyboards) that have these keys, the others use the menu
            AndroidKeyEvent.KEYCODE_PAGE_UP, AndroidKeyEvent.KEYCODE_MEDIA_SKIP_BACKWARD -> {
                if (event.type == KeyEventType.KeyDown && showChapters) current?.item?.chapters?.previousBefore(seekTarget ?: mpv.pos)?.let { seekToChapter(it) }
                showChapters
            }
            AndroidKeyEvent.KEYCODE_PAGE_DOWN, AndroidKeyEvent.KEYCODE_MEDIA_SKIP_FORWARD -> {
                if (event.type == KeyEventType.KeyDown && showChapters) current?.item?.chapters?.nextAfter(seekTarget ?: mpv.pos)?.let { seekToChapter(it) }
                showChapters
            }
            else -> false
        }
        if (handled) {
            activity++
            controls = true
        }
        return handled
    }

    BackHandler {
        when {
            menu in SUBMENUS -> {
                menuLeft = menu
                menu = Menu.Settings
            }
            menu != null -> {
                menu = null
                wantButtons = true
            }
            upNextShown -> cancelUpNext()
            controls && !mpv.paused && error == null -> controls = false
            else -> leave()
        }
    }

    Box(
        Modifier
            .fillMaxSize()
            .onPreviewKeyEvent { mediaKey(it) }
            .focusRequester(root)
            .onFocusChanged {
                rootFocused = it.isFocused
                focusInside = it.hasFocus
            }
            .focusable()
            .onKeyEvent { if (rootFocused) videoKey(it) else { if (it.type == KeyEventType.KeyDown) activity++; false } },
    ) {
        // the surface has the shape of the picture (the decoder fills it entirely)
        Box(Modifier.fillMaxSize().background(Color.Black), Alignment.Center) {
            AndroidView(
                factory = { ctx ->
                    SurfaceView(ctx).apply {
                        holder.addCallback(object : SurfaceHolder.Callback {
                            override fun surfaceCreated(holder: SurfaceHolder) = mpv.attach(holder.surface)
                            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) = mpv.resize(width, height)
                            override fun surfaceDestroyed(holder: SurfaceHolder) = mpv.detach()
                        })
                    }
                },
                modifier = Modifier.aspectRatio(mpv.aspect, matchHeightConstraintsFirst = mpv.aspect < 16f / 9f),
            )
        }

        // the subtitle is drawn here, unless mpv draws it (styled subtitles)
        if (error == null) SubtitleText(mpv, Modifier.align(Alignment.BottomCenter), raised = controls)

        val message = error
        if (message != null) {
            Box(Modifier.fillMaxSize().background(BG), Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Txt(tr("Lecture impossible", "Playback failed"), size = 22.sp, weight = FontWeight.Bold)
                    Spacer(Modifier.height(8.dp))
                    Txt(message, size = 14.sp, color = T2)
                    Spacer(Modifier.height(20.dp))
                    PillButton(tr("Réessayer", "Retry"), { retry() }, Modifier.focusRequester(retryFocus), primary = true, icon = Icon.Restart)
                    Spacer(Modifier.height(16.dp))
                    Txt(tr("Retour pour revenir au catalogue.", "Press back to return to the catalogue."), size = 13.sp, color = T3)
                }
            }
            return@Box
        }

        if (mpv.buffering) {
            Spinner(Modifier.align(Alignment.Center), size = 56.dp)
        }

        AnimatedVisibility(controls, enter = EnterTransition.None, exit = ExitTransition.None) {
            Box(lightFade()) { Controls(
                playback = current,
                mpv = mpv,
                position = { seekTarget ?: mpv.pos },
                seeking = seeking,
                preview = { preview },
                barFocused = rootFocused,
                buttons = buttons,
                onMenu = {
                    menuLeft = null
                    menu = it
                },
                onNext = { playNext() },
                onPlayPause = { pause(!mpv.paused) },
                onSeek = { seekBy(it) },
                onReact = {
                    App.sync?.react(it, toTicks(mpv.pos))
                    activity++
                },
                onUp = { runCatching { root.requestFocus() } },
            ) }
        }

        StatsPanel({ stats }, Modifier.align(Alignment.TopStart))

        GroupOverlay(controls = { controls }, notice = { notice != null })

        val nextEpisode = current?.next
        if (upNextShown && nextEpisode != null) {
            Box(Modifier.align(Alignment.BottomEnd).padding(end = EDGE, bottom = if (controls) 140.dp else 40.dp)) {
                UpNextCard(
                    nextEpisode,
                    { current.upNext },
                    playFocus = upNextFocus,
                    onPlay = { playNext(finished = true) },
                    onCancel = { cancelUpNext() },
                    onDown = { runCatching { root.requestFocus() } },
                )
            }
        }

        if (segment != null && menu == null && !upNextShown) {
            SkipOverlay(
                segment.kind,
                endsFile = segmentEndsFile,
                hasNext = current?.next != null,
                visible = controls || skipFresh,
                controls = controls,
                focus = skipFocus,
                modifier = Modifier.align(Alignment.BottomEnd),
                onSkip = { skipSegment() },
                onDown = { runCatching { root.requestFocus() } },
            )
        }

        notice?.let {
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .padding(end = EDGE, top = 30.dp)
                    .background(Color(0xD912151A), RoundedCornerShape(8.dp))
                    .padding(horizontal = 14.dp, vertical = 8.dp),
            ) {
                Txt(it, size = 13.sp, weight = FontWeight.Medium, maxLines = 1)
            }
        }

        val open = menu
        if (open != null && current != null) {
            val nowAudio = current.currentAudio(mpv.tracks)
            val nowSub = current.currentSubtitle(mpv.tracks)
            val quality = stream?.quality
            // (a text subtitle is kept through a reload, an image one is drawn by the server)
            val text = nowSub?.takeIf { !it.isImageSubtitle }
            val (title, choices) = when (open) {
                Menu.Audio -> "Audio" to current.audio.map { a ->
                    Choice(a.label, a == (nowAudio ?: current.audio.firstOrNull())) {
                        current.rememberAudio(a)
                        // subtitles follow the audio, unless chosen by hand
                        val follow = !current.subByHand
                        val sub = if (follow) current.subtitleFor(a) else text
                        when {
                            quality != null -> reload(quality, a, if (follow) null else stream.burned, sub, tr("Changement de piste audio…", "Changing audio track…"))
                            else -> {
                                current.selectAudio(mpv, a)
                                if (follow) current.selectText(mpv, sub)
                            }
                        }
                    }
                }
                Menu.Subtitles -> tr("Sous-titres", "Subtitles") to listOf(
                    Choice(tr("Désactivés", "Off"), nowSub == null) {
                        current.rememberSubtitle(null)
                        if (stream?.burned != null) reload(App.quality, nowAudio, null, null, tr("Sous-titres désactivés…", "Turning subtitles off…")) else current.selectText(mpv, null)
                    },
                ) + current.subtitles.map { sub ->
                    Choice(sub.label + if (sub.isImageSubtitle) tr(" (incrusté par le serveur)", " (burned in by the server)") else "", sub == nowSub) {
                        current.rememberSubtitle(sub)
                        when {
                            // image subtitle: only the server can draw it, into a transcoded picture
                            sub.isImageSubtitle -> reload(quality ?: App.quality, nowAudio, sub, null, tr("Sous-titres incrustés par le serveur…", "Subtitles burned in by the server…"))
                            stream?.burned != null -> reload(App.quality, nowAudio, null, sub, tr("Changement de sous-titres…", "Changing subtitles…"))
                            else -> current.selectText(mpv, sub)
                        }
                    }
                }
                Menu.Sound -> {
                    val sound = App.sound
                    val amp = tr("Ampli / barre de son : flux d'origine · ", "Amplifier / sound bar: original stream · ") +
                        if (formats.isEmpty()) tr("aucun format accepté", "no format accepted") else formats.joinToString(", ") { it.uppercase() }
                    // (the two output choices only exist when this libmpv can do passthrough)
                    val output = if (!PASSTHROUGH_IN_MPV) emptyList() else listOf(
                        Choice(tr("Décodé par l'appareil", "Decoded by the device"), !sound.passthrough || sound.decoded) {
                            App.chooseSound(sound.copy(passthrough = false))
                        },
                        // (the treatments need the decoded sound: they are turned off)
                        Choice(
                            amp,
                            sound.passthrough && !sound.decoded,
                            tr("Volume et muet gérés par la TV ou l'ampli uniquement", "Volume and mute controlled by the TV or amplifier only"),
                        ) {
                            App.chooseSound(Sound(passthrough = true))
                        },
                    )
                    // (without the audio filters, the treatments go through a stereo mix)
                    val stereo = if (PASSTHROUGH_IN_MPV) "" else tr(" (stéréo)", " (stereo)")
                    tr("Son", "Sound") to output + listOf(
                        Choice(tr("Renfort des dialogues$stereo", "Dialogue boost$stereo"), sound.dialogue, stays = true) {
                            App.chooseSound(sound.copy(dialogue = !sound.dialogue))
                        },
                        Choice(tr("Mode nuit$stereo", "Night mode$stereo"), sound.night, stays = true) {
                            App.chooseSound(sound.copy(night = !sound.night))
                        },
                        Choice(
                            tr("Normalisation du volume", "Volume normalization"),
                            sound.normalize,
                            if (PASSTHROUGH_IN_MPV) null else tr("Sans effet dans cette version de l'application", "No effect in this version of the app"),
                            stays = true,
                        ) {
                            App.chooseSound(sound.copy(normalize = !sound.normalize))
                        },
                    )
                }
                Menu.Settings -> tr("Réglages", "Settings") to listOfNotNull(
                    App.sync?.group?.let { g ->
                        Choice("SyncPlay", false, groupBadge(g), opens = true, id = Menu.Group) { menu = Menu.Group }
                    },
                    // (a group has its own way to share a playback)
                    if (App.sync != null) null else Choice(tr("Continuer sur…", "Continue on…"), false, opens = true, id = Menu.Devices) {
                        menu = Menu.Devices
                    },
                    Choice(tr("Qualité", "Quality"), false, quality?.label ?: tr("Originale · ${current.source.resolutionLabel.orEmpty()}", "Original · ${current.source.resolutionLabel.orEmpty()}"), opens = true, id = Menu.Quality) {
                        menu = Menu.Quality
                    },
                    current.item.chapters.takeIf { showChapters && it.isNotEmpty() }?.let { chapters ->
                        Choice(tr("Chapitres", "Chapters"), false, chapterNow.value?.let { chapters.label(it) } ?: "${chapters.size}", opens = true, id = Menu.Chapters) {
                            menu = Menu.Chapters
                        }
                    },
                    Choice(tr("Son", "Sound"), false, App.sound.label.replaceFirstChar { it.uppercase() }, opens = true, id = Menu.Sound) {
                        menu = Menu.Sound
                    },
                    // (a group plays at the normal speed)
                    if (followed() != null) null else Choice(tr("Vitesse", "Speed"), false, fmtSpeed(mpv.speed), opens = true, id = Menu.Speed) {
                        menu = Menu.Speed
                    },
                    Choice(tr("Recommencer depuis le début", "Start over"), false) { seekTo(0.0) },
                    Choice(tr("Statistiques de lecture", "Playback statistics"), showStats, if (showStats) tr("Affichées", "Shown") else tr("Masquées", "Hidden")) { showStats = !showStats },
                )
                Menu.Chapters -> {
                    val chapters = current.item.chapters
                    val now = chapterNow.value
                    tr("Chapitres", "Chapters") to chapters.mapIndexed { i, c ->
                        Choice(chapters.label(i), i == now, fmtTime(c.startSecs)) { seekToChapter(i) }
                    }
                }
                Menu.Group -> (App.sync?.group?.groupName ?: "SyncPlay") to listOf(
                    Choice(tr("Rester dans le groupe", "Stay in the group"), true, App.sync?.group?.participants?.joinToString(", ")) {},
                    Choice(tr("Quitter le groupe", "Leave the group"), false) { App.leaveGroup() },
                )
                Menu.Devices -> tr("Continuer sur…", "Continue on…") to devices.let { d ->
                    when {
                        d == null -> listOf(Choice(tr("Recherche des appareils…", "Looking for devices…"), false, stays = true) {})
                        d.error != null -> listOf(Choice(d.error, false, stays = true) {})
                        d.found.isEmpty() -> listOf(Choice(tr("Aucun autre appareil Lantern ouvert", "No other open device found"), false, stays = true) {})
                        else -> d.found.map { Choice(it.deviceName, false, it.clientName) { handOff(it) } }
                    }
                }
                Menu.Speed -> tr("Vitesse", "Speed") to SPEEDS.map { s ->
                    Choice(fmtSpeed(s), s == mpv.speed) { mpv.setSpeed(s) }
                }
                Menu.Quality -> tr("Qualité", "Quality") to listOf(
                    Choice(tr("Originale · ${current.source.resolutionLabel.orEmpty()}", "Original · ${current.source.resolutionLabel.orEmpty()}"), quality == null) {
                        App.chooseQuality(null)
                        if (quality != null) reload(null, nowAudio, null, text, tr("Passage en qualité originale…", "Switching to original quality…"))
                    },
                ) + QUALITIES.filter { it.needsTranscode(current.source) }.map { q ->
                    Choice(q.label, q == quality) {
                        App.chooseQuality(q)
                        if (q != quality) reload(q, nowAudio, stream?.burned, text, tr("Passage en ${q.label}…", "Switching to ${q.label}…"))
                    }
                }
            }
            // (the devices, once found, take the focus as a new menu does)
            key(open, devices) {
                ChoiceMenu(title, choices, wide = open == Menu.Sound || open == Menu.Settings, focusOn = menuLeft.takeIf { open == Menu.Settings }) {
                    menu = null
                    wantButtons = true
                }
            }
        }
    }
}

/**
 * Over the video: title and clock at the top; at the bottom the progress bar, the times,
 * then round buttons (their name shows on the focused one), as on the desktop: playback
 * on the left, tracks and settings on the right.
 */
@Composable
private fun Controls(
    playback: Playback?,
    mpv: Mpv,
    position: () -> Double,
    seeking: Boolean,
    preview: () -> ImageBitmap?,
    barFocused: Boolean,
    buttons: FocusRequester,
    onMenu: (Menu) -> Unit,
    onNext: () -> Unit,
    onPlayPause: () -> Unit,
    onSeek: (Double) -> Unit,
    onReact: (String) -> Unit,
    onUp: () -> Unit,
) {
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxWidth().height(140.dp).background(TOP_VEIL))
        Box(
            Modifier
                .align(Alignment.BottomStart)
                .fillMaxWidth()
                .height(220.dp)
                .background(BOTTOM_VEIL),
        )

        Row(Modifier.fillMaxWidth().padding(start = EDGE, end = EDGE, top = 26.dp), verticalAlignment = Alignment.Top) {
            val item = playback?.item
            Column(Modifier.weight(1f)) {
                if (item != null) {
                    if (item.kind == "Episode") item.episodeCode?.let { Overline(it) }
                    Spacer(Modifier.height(2.dp))
                    Txt(item.seriesName ?: item.name, size = 20.sp, weight = FontWeight.ExtraBold, maxLines = 1)
                    if (item.kind == "Episode") {
                        Txt(item.name, size = 13.sp, color = T2, weight = FontWeight.Medium, maxLines = 1)
                    }
                }
            }
            Column(horizontalAlignment = Alignment.End) {
                Clock(mpv, position)
                GroupMembers()
            }
        }

        Column(Modifier.align(Alignment.BottomStart).padding(start = EDGE, end = EDGE, bottom = 22.dp)) {
            SeekBar(position, mpv.duration, active = barFocused, seeking = seeking, preview = preview, chapters = if (App.prefs.showChapters) playback?.item?.chapters.orEmpty() else emptyList())
            Spacer(Modifier.height(4.dp))
            TimeLabels(position, mpv.duration)
            Spacer(Modifier.height(10.dp))
            Row(
                Modifier
                    .fillMaxWidth()
                    .onPreviewKeyEvent {
                        if (it.key == Key.DirectionUp) {
                            if (it.type == KeyEventType.KeyDown) onUp()
                            true
                        } else {
                            false
                        }
                    }
                    .focusGroup(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RoundButton(
                    if (mpv.paused) Icon.Play else Icon.Pause,
                    if (mpv.paused) tr("Lecture", "Play") else "Pause",
                    onPlayPause,
                    Modifier.focusRequester(buttons),
                    big = true,
                )
                RoundButton(Icon.Back10, "−10 s", { onSeek(-10.0) })
                RoundButton(Icon.Fwd10, "+10 s", { onSeek(10.0) })
                if (playback?.next != null) {
                    RoundButton(Icon.Next, tr("Épisode suivant", "Next episode"), onNext)
                }
                ReactionButtons(onReact)
                Spacer(Modifier.weight(1f))
                if (playback != null && playback.audio.size > 1) {
                    RoundButton(Icon.Audio, "Audio", { onMenu(Menu.Audio) })
                }
                if (playback != null && playback.subtitles.isNotEmpty()) {
                    RoundButton(Icon.Subtitles, tr("Sous-titres", "Subtitles"), { onMenu(Menu.Subtitles) })
                }
                RoundButton(Icon.Settings, tr("Réglages", "Settings"), { onMenu(Menu.Settings) })
            }
        }
    }
}

// The SyncPlay group: each piece reads the state of the group for itself, so that its news
// never compose the page (nor all the controls) again.

/** Names shown beside the clock; the others are counted. */
private const val MEMBERS_SHOWN = 4

/** The group and who is in it, under the clock. */
@Composable
private fun GroupMembers() {
    val group = App.sync?.group ?: return
    Column(Modifier.padding(top = 6.dp), Arrangement.spacedBy(6.dp), Alignment.End) {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            IconView(Icon.Users, 14.dp, ACCENT)
            Txt(groupBadge(group), size = 12.sp, color = T2, weight = FontWeight.SemiBold, maxLines = 1)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            val more = group.participants.size - MEMBERS_SHOWN
            for (name in group.participants.take(MEMBERS_SHOWN) + if (more > 0) listOf("+$more") else emptyList()) {
                Txt(
                    name,
                    Modifier
                        .widthIn(max = 96.dp)
                        .background(Color(0x2EFFFFFF), RoundedCornerShape(50))
                        .padding(horizontal = 8.dp, vertical = 2.dp),
                    size = 11.sp,
                    weight = FontWeight.SemiBold,
                    maxLines = 1,
                )
            }
        }
    }
}

/** The four reactions, among the buttons of the player; nothing outside a group. */
@Composable
private fun ReactionButtons(onReact: (String) -> Unit) {
    if (App.sync == null) return
    Spacer(Modifier.width(8.dp))
    for (emoji in REACTIONS) {
        Focusable({ onReact(emoji) }, shape = RoundedCornerShape(50), scale = 1.12f) { focused ->
            Box(Modifier.size(36.dp).background(if (focused) T1 else Color(0x2EFFFFFF)), Alignment.Center) {
                Txt(emoji, size = 16.sp, maxLines = 1)
            }
        }
    }
}

/** Over the video: what the group does (top right) and its reactions (bottom left). */
@Composable
private fun GroupOverlay(controls: () -> Boolean, notice: () -> Boolean) {
    val social = App.sync?.social ?: return
    Box(Modifier.fillMaxSize()) {
        ToastPill(
            social,
            // (moved when laid out: under the clock and the group, or under the player's own message)
            Modifier.align(Alignment.TopEnd).padding(end = EDGE)
                .offset { IntOffset(0, (if (controls()) 128.dp else if (notice()) 74.dp else 30.dp).roundToPx()) },
        )
        Reactions(
            social,
            Modifier.align(Alignment.BottomStart).padding(start = EDGE)
                .offset { IntOffset(0, -(if (controls()) 140.dp else 40.dp).roundToPx()) },
        )
    }
}

@Composable
private fun ToastPill(social: GroupSocial, modifier: Modifier) {
    val toast = social.toast ?: return
    // (kept from one toast to the next: a name that comes a moment later does not blink)
    val alpha = remember { Animatable(0f) }
    LaunchedEffect(toast) { alpha.fadeThrough() }
    Txt(
        toast.text,
        modifier
            .graphicsLayer { this.alpha = alpha.value }
            .widthIn(max = 360.dp)
            .background(Color(0xD912151A), RoundedCornerShape(50))
            .padding(horizontal = 14.dp, vertical = 8.dp),
        size = 13.sp,
        weight = FontWeight.Medium,
        maxLines = 1,
    )
}

@Composable
private fun Reactions(social: GroupSocial, modifier: Modifier) {
    val shown = social.reactions
    if (shown.isEmpty()) return
    Column(modifier, Arrangement.spacedBy(6.dp)) {
        for (reaction in shown) key(reaction.id) { ReactionPill(reaction) }
    }
}

/** "😂 Alice", which rises a little as it comes. */
@Composable
private fun ReactionPill(reaction: FloatingReaction) {
    val alpha = remember { Animatable(0f) }
    LaunchedEffect(Unit) { alpha.fadeThrough() }
    Row(
        Modifier
            .graphicsLayer {
                this.alpha = alpha.value
                translationY = (1 - alpha.value) * 12.dp.toPx()
            }
            .background(Color(0xB312151A), RoundedCornerShape(50))
            .padding(horizontal = 12.dp, vertical = 5.dp),
        horizontalArrangement = Arrangement.spacedBy(7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Txt(reaction.emoji, size = 18.sp, maxLines = 1)
        if (reaction.who.isNotBlank()) {
            Txt(reaction.who, Modifier.widthIn(max = 160.dp), size = 12.sp, color = T2, weight = FontWeight.SemiBold, maxLines = 1)
        }
    }
}

private const val FADE_IN = 150
private const val FADE_OUT = 400

/** Shows, waits and hides, within the time a toast stays (`SOCIAL_SHOWN`). */
private suspend fun Animatable<Float, AnimationVector1D>.fadeThrough() {
    animateTo(1f, tween(FADE_IN))
    // (gone a little before it is taken away)
    delay(SOCIAL_SHOWN - FADE_IN - FADE_OUT - 100)
    animateTo(0f, tween(FADE_OUT))
}

/** Shades behind the texts at the top of the video, and behind the controls at the bottom. */
private val TOP_VEIL = Brush.verticalGradient(listOf(Color(0xB8000000), Color.Transparent))
private val BOTTOM_VEIL = Brush.verticalGradient(listOf(Color.Transparent, Color(0x8C000000), Color(0xD9000000)))

// What follows is all that is composed again as the position moves: each piece reads it for
// itself (`position`), and as late as possible.

/** The clock, and when the video ends at this pace. */
@Composable
private fun Clock(mpv: Mpv, position: () -> Double) {
    var now by remember { mutableStateOf(LocalTime.now()) }
    LaunchedEffect(Unit) {
        while (true) {
            now = LocalTime.now()
            delay(5_000)
        }
    }
    // (the texts change once a minute)
    val time by remember { derivedStateOf { now.format(HOUR) } }
    val end by remember(position) {
        derivedStateOf {
            if (mpv.duration <= 0) null
            else now.plusSeconds(((mpv.duration - position()) / mpv.speed).coerceAtLeast(0.0).toLong()).format(HOUR)
        }
    }
    Txt(time, size = 19.sp, weight = FontWeight.Bold)
    end?.let { Txt(tr("Fin à $it", "Ends at $it"), size = 12.sp, color = T2, weight = FontWeight.Medium) }
}

/** Time gone by and time left, under the progress bar. */
@Composable
private fun TimeLabels(position: () -> Double, duration: Double) {
    val pos = position()
    Row(verticalAlignment = Alignment.CenterVertically) {
        Txt(fmtTime(pos), size = 12.sp, weight = FontWeight.SemiBold)
        Spacer(Modifier.weight(1f))
        if (duration > 0) {
            Txt("−" + fmtTime((duration - pos).coerceAtLeast(0.0)), size = 12.sp, color = T2, weight = FontWeight.Medium)
        }
    }
}

/** The subtitle of the moment, above the controls when they show (`raised`); nothing when mpv draws it. */
@Composable
private fun SubtitleText(mpv: Mpv, modifier: Modifier, raised: Boolean) {
    if (mpv.subtitle.isBlank() || mpv.drawsSubtitles) return
    BasicText(
        mpv.subtitle.trim(),
        modifier.padding(start = 110.dp, end = 110.dp, bottom = if (raised) 150.dp else 40.dp),
        style = TextStyle(
            color = Color.White,
            fontSize = 25.sp,
            lineHeight = 31.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = figtree(),
            textAlign = TextAlign.Center,
            // (a small blur: it is worked out again for each subtitle, over the video)
            shadow = Shadow(Color.Black, Offset(0f, 2f), blurRadius = 3f),
        ),
    )
}

/** Statistics of the playback (label, value), renewed every second. */
@Composable
private fun StatsPanel(stats: () -> List<Pair<String, String>>?, modifier: Modifier) {
    val lines = stats() ?: return
    Column(
        modifier
            .padding(start = EDGE, top = 96.dp)
            .background(Color(0xD912151A), RoundedCornerShape(10.dp))
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for ((label, value) in lines) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Txt(label, Modifier.width(110.dp), size = 12.sp, color = T3)
                Txt(value, size = 12.sp, color = T1, maxLines = 1)
            }
        }
    }
}

/**
 * Progress bar: thicker with a knob while left/right act on it (`active`); while a seek
 * is being chosen, the time aimed at above the knob, with the picture there (`preview`)
 * and the name of the chapter. The position is read when drawing: the bar moves without
 * being composed again.
 */
@Composable
private fun SeekBar(position: () -> Double, duration: Double, active: Boolean, seeking: Boolean, preview: () -> ImageBitmap?, chapters: List<Chapter>) {
    val thick = animateDpAsState(if (active) 6.dp else 4.dp, tween(120), label = "bar")
    Box(
        Modifier.fillMaxWidth().height(18.dp).drawBehind {
            val h = thick.value.toPx()
            val top = (size.height - h) / 2
            val round = CornerRadius(h / 2)
            val x = size.width * playedPart(position(), duration)
            drawRoundRect(Color(0x40FFFFFF), Offset(0f, top), Size(size.width, h), round)
            drawRoundRect(ACCENT, Offset(0f, top), Size(x, h), round)
            // start of each chapter (the first one, at the very beginning, needs no marker)
            if (duration > 0) {
                for (chapter in chapters) {
                    val at = (chapter.startSecs / duration).toFloat()
                    if (at > 0f && at < 1f) drawRect(Color(0xCCFFFFFF), Offset(size.width * at - 1.dp.toPx(), top), Size(2.dp.toPx(), h))
                }
            }
            if (active) {
                val r = 7.dp.toPx()
                drawCircle(T1, r, Offset(x.coerceIn(r, size.width - r), size.height / 2))
            }
        },
    ) {
        if (seeking) SeekPreview(position(), duration, preview(), chapters)
    }
}

/** Part of the video gone by (0..1). */
private fun playedPart(pos: Double, duration: Double) = if (duration > 0) (pos / duration).toFloat().coerceIn(0f, 1f) else 0f

/** Above the progress bar while seeking: the picture at `pos`, the time and the chapter. */
@Composable
private fun SeekPreview(pos: Double, duration: Double, preview: ImageBitmap?, chapters: List<Chapter>) {
    BoxWithConstraints(Modifier.fillMaxSize(), contentAlignment = Alignment.CenterStart) {
        val width = maxWidth
        val fraction = playedPart(pos, duration)
        val chapter = chapters.currentAt(pos)?.let { chapters.label(it) }
        val w = if (preview != null || chapter != null) PREVIEW_W else 72.dp
        val h = if (preview != null) PREVIEW_W * preview.height / preview.width.coerceAtLeast(1) else 0.dp
        Column(
            Modifier
                .offset(x = (width * fraction - w / 2).coerceIn(0.dp, width - w), y = (-22).dp)
                // (taller than the bar: it rises above it)
                .wrapContentHeight(Alignment.Bottom, unbounded = true)
                .width(w),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            if (preview != null) {
                Image(
                    preview,
                    null,
                    Modifier
                        .size(w, h)
                        .clip(RoundedCornerShape(6.dp))
                        .border(2.dp, T1, RoundedCornerShape(6.dp)),
                    contentScale = ContentScale.Crop,
                )
                Spacer(Modifier.height(6.dp))
            }
            Row(
                Modifier.background(T1, RoundedCornerShape(5.dp)).padding(horizontal = 9.dp, vertical = 3.dp),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                Txt(fmtTime(pos), size = 13.sp, color = BG, weight = FontWeight.Bold, maxLines = 1)
                if (chapter != null) {
                    Txt(chapter, Modifier.weight(1f, fill = false), size = 13.sp, color = Color(0xFF4A515C), weight = FontWeight.Medium, maxLines = 1)
                }
            }
        }
    }
}

/** Width of the preview above the progress bar. */
private val PREVIEW_W = 220.dp

/** Round button with an icon; focused, it turns white and shows its name. */
@Composable
private fun RoundButton(icon: Icon, label: String, onClick: () -> Unit, modifier: Modifier = Modifier, big: Boolean = false) {
    val size = if (big) 42.dp else 36.dp
    Focusable(onClick, modifier, RoundedCornerShape(50), scale = 1.04f) { focused ->
        Row(
            Modifier
                .height(size)
                .widthIn(min = size)
                .background(if (focused) T1 else Color(0x2EFFFFFF))
                .padding(horizontal = if (focused) 13.dp else 0.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconView(icon, if (big) 20.dp else 17.dp, if (focused) BG else T1)
            if (focused) {
                Spacer(Modifier.width(7.dp))
                Txt(label, size = 12.sp, color = BG, weight = FontWeight.Bold, maxLines = 1)
            }
        }
    }
}

/**
 * "Épisode suivant": what follows, the countdown, and the two ways out of it. Left/right
 * move between the buttons, down goes back to the video (`onDown`).
 */
@Composable
private fun UpNextCard(
    next: Item,
    state: () -> UpNext,
    playFocus: FocusRequester,
    onPlay: () -> Unit,
    onCancel: () -> Unit,
    onDown: () -> Unit,
) {
    // Moves on to where the next second ends, and no further: a pause stops it there.
    val bar = remember { Animatable(0f) }
    val elapsed = state().elapsed
    LaunchedEffect(elapsed) { bar.animateTo(((elapsed + 1) / COUNTDOWN).toFloat().coerceAtMost(1f), tween(1000, easing = LinearEasing)) }
    Column(
        Modifier
            .width(380.dp)
            .background(Color(0xF012151A), RoundedCornerShape(12.dp))
            .border(1.dp, LINE, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            // (its size on a 1080p interface)
            Box(Modifier.size(128.dp, 72.dp)) { CardImage(App.client.landscapeUrl(next, maxWidth = 256)) }
            Column(Modifier.weight(1f)) {
                Overline(tr("Épisode suivant", "Next episode"))
                Txt(listOfNotNull(next.episodeCode, next.name).joinToString(" · "), size = 14.sp, weight = FontWeight.Bold, maxLines = 2)
                val left = state().secondsLeft
                Txt(tr("Dans $left s", "In $left s"), size = 13.sp, color = T2)
            }
        }
        MovingBar({ bar.value }, Modifier.fillMaxWidth())
        Row(
            Modifier
                .onPreviewKeyEvent {
                    if (it.key == Key.DirectionDown) {
                        if (it.type == KeyEventType.KeyDown) onDown()
                        true
                    } else {
                        false
                    }
                }
                .focusGroup(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            PillButton(tr("Lire maintenant", "Play now"), onPlay, Modifier.focusRequester(playFocus), primary = true, icon = Icon.Play)
            PillButton(tr("Annuler", "Cancel"), onCancel)
        }
    }
}

/** The skip button of a segment (its `kind`), named after what it leads to; `endsFile`: nothing follows it. */
@Composable
private fun SkipOverlay(
    kind: String,
    endsFile: Boolean,
    hasNext: Boolean,
    visible: Boolean,
    controls: Boolean,
    focus: FocusRequester,
    modifier: Modifier,
    onSkip: () -> Unit,
    onDown: () -> Unit,
) {
    val label = when {
        kind == "Intro" -> tr("Passer l'intro", "Skip intro")
        kind == "Recap" -> tr("Passer le résumé", "Skip recap")
        endsFile && hasNext -> tr("Épisode suivant", "Next episode")
        endsFile -> tr("Terminer", "Finish")
        else -> tr("Passer le générique", "Skip credits")
    }
    AnimatedVisibility(
        visible,
        modifier.padding(end = EDGE, bottom = if (controls) 140.dp else 40.dp),
        enter = EnterTransition.None,
        exit = ExitTransition.None,
    ) {
        Box(lightFade()) {
            SkipButton(label, if (endsFile && hasNext) Icon.Next else Icon.ChevronRight, reachable = controls, hint = !controls, focus = focus, onClick = onSkip, onDown = onDown)
        }
    }
}

/**
 * "Passer l'intro": alone over the video for a few seconds (OK skips, `hint`), then
 * with the controls, where up reaches it (`reachable`) and down leaves it (`onDown`).
 */
@Composable
private fun SkipButton(label: String, icon: Icon, reachable: Boolean, hint: Boolean, focus: FocusRequester, onClick: () -> Unit, onDown: () -> Unit) {
    Focusable(
        onClick,
        Modifier
            .focusRequester(focus)
            .focusProperties { canFocus = reachable }
            .onPreviewKeyEvent {
                if (it.key == Key.DirectionDown) {
                    if (it.type == KeyEventType.KeyDown) onDown()
                    true
                } else {
                    false
                }
            },
        RoundedCornerShape(8.dp),
        scale = 1.05f,
    ) { focused ->
        Row(
            Modifier
                .height(38.dp)
                .background(if (focused || hint) T1 else Color(0xCC12151A))
                .then(if (!focused && !hint) Modifier.border(1.dp, Color(0x59FFFFFF), RoundedCornerShape(8.dp)) else Modifier)
                .padding(horizontal = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val fg = if (focused || hint) BG else T1
            IconView(icon, 15.dp, fg)
            Txt(label, size = 13.sp, weight = FontWeight.Bold, color = fg, maxLines = 1)
            if (hint) {
                Box(Modifier.background(Color(0x1F000000), RoundedCornerShape(4.dp)).padding(horizontal = 6.dp, vertical = 2.dp)) {
                    Txt("OK", size = 11.sp, weight = FontWeight.ExtraBold, color = Color(0xFF4A515C))
                }
            }
        }
    }
}

/** Shade behind a menu. */
private val MENU_VEIL = Brush.horizontalGradient(0.5f to Color.Transparent, 1f to Color(0x99000000))

/**
 * Panel on the right: a list of choices, the current one having the focus (or the one whose
 * `id` is `focusOn`). Opaque, and only the choices in view are composed: a film may have fifty
 * chapters, and as many subtitles.
 */
@Composable
internal fun ChoiceMenu(title: String, choices: List<Choice>, wide: Boolean = false, focusOn: Any? = null, onClose: () -> Unit) {
    val focus = remember { FocusRequester() }
    // (the choice that has the focus when the menu opens: it must not move afterwards)
    val initial = remember {
        choices.indexOfFirst { focusOn != null && it.id == focusOn }.takeIf { it >= 0 }
            ?: choices.indexOfFirst { it.current }.coerceAtLeast(0)
    }
    val list = rememberLazyListState(initialFirstVisibleItemIndex = (initial - 2).coerceAtLeast(0))
    LaunchedEffect(Unit) {
        // (the lines are only there once the list has been laid out)
        repeat(10) {
            if (runCatching { focus.requestFocus(FocusDirection.Enter) }.getOrDefault(false)) return@LaunchedEffect
            withFrameNanos { }
        }
    }
    val submenus = choices.any { it.opens }

    Box(Modifier.fillMaxSize().background(MENU_VEIL)) {
        Column(
            Modifier
                .align(Alignment.CenterEnd)
                .padding(end = 28.dp, top = 28.dp, bottom = 28.dp)
                .width(if (wide) 420.dp else 360.dp)
                .background(S1, RoundedCornerShape(14.dp))
                .border(1.dp, LINE, RoundedCornerShape(14.dp))
                .padding(horizontal = 14.dp, vertical = 20.dp)
                // the focus stays in the menu: the buttons behind it are out of reach
                .focusProperties { onExit = { cancelFocusChange() } }
                .focusGroup(),
        ) {
            Txt(title, Modifier.padding(start = 12.dp), size = 20.sp, weight = FontWeight.ExtraBold)
            Spacer(Modifier.height(14.dp))
            LazyColumn(Modifier.weight(1f, fill = false), list) {
                itemsIndexed(choices) { index, choice ->
                    ChoiceLine(choice, submenus, if (index == initial) Modifier.focusRequester(focus) else Modifier) {
                        choice.onClick()
                        if (!choice.opens && !choice.stays) onClose()
                    }
                }
            }
        }
    }
}

/** A line of a menu. `submenus`: the menu leads to others, it has no check column. */
@Composable
private fun ChoiceLine(choice: Choice, submenus: Boolean, modifier: Modifier, onClick: () -> Unit) {
    Focusable(onClick, Modifier.padding(vertical = 2.dp).then(modifier), RoundedCornerShape(8.dp), scale = 1.02f) { focused ->
        Row(
            Modifier.fillMaxWidth().background(if (focused) T1 else Color.Transparent).padding(horizontal = 12.dp, vertical = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (!submenus) {
                Box(Modifier.size(18.dp), Alignment.Center) {
                    if (choice.current) IconView(Icon.Check, 18.dp, if (focused) BG else ACCENT)
                }
            }
            Column(Modifier.weight(1f)) {
                Txt(
                    choice.label,
                    size = 15.sp,
                    weight = if (choice.current || choice.opens) FontWeight.Bold else FontWeight.Medium,
                    color = if (focused) BG else if (choice.current || choice.opens) T1 else T2,
                    maxLines = 2,
                )
                choice.detail?.let {
                    Txt(it, size = 12.sp, color = if (focused) Color(0xFF4A515C) else T3, maxLines = 1)
                }
            }
            if (choice.opens) IconView(Icon.ChevronRight, 18.dp, if (focused) BG else T3)
        }
    }
}
