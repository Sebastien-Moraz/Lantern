// The player: the video fills the screen, the controls appear over it.
//
// Remote: OK pauses, left/right seek, down reaches the buttons (audio, subtitles,
// quality, next episode), back hides the controls then leaves. The progress is reported
// to Jellyfin (resume position, "watched").
//
// The original file is played as is. A lower quality, an image subtitle or a format the
// device cannot decode goes through the server instead, which transcodes the video.
package app.lantern.tv.ui

import android.app.Activity
import android.view.KeyEvent as AndroidKeyEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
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
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onKeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import app.lantern.tv.App
import app.lantern.tv.PlayerScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueVersion
import app.lantern.tv.jellyfin.Carry
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.MediaSegment
import app.lantern.tv.jellyfin.MediaSource
import app.lantern.tv.jellyfin.MediaStream
import app.lantern.tv.jellyfin.PlaybackReport
import app.lantern.tv.jellyfin.QUALITIES
import app.lantern.tv.jellyfin.Quality
import app.lantern.tv.jellyfin.TICKS_PER_SEC
import app.lantern.tv.jellyfin.Tracks
import app.lantern.tv.jellyfin.randomId
import app.lantern.tv.leftScreen
import app.lantern.tv.player.Mpv
import app.lantern.tv.player.PASSTHROUGH_IN_MPV
import app.lantern.tv.player.Sound
import app.lantern.tv.player.passthroughFormats
import app.lantern.tv.player.Track
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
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
    var segments by mutableStateOf<List<MediaSegment>>(emptyList())
    var next by mutableStateOf<Item?>(null)
    val audio = source.streams("Audio")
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

    /** Tracks to start with (see `Tracks.pick`): never an image subtitle, which would need a transcode. */
    fun defaults(): Wish {
        val (a, s) = Tracks.pick(source, carry())
        return Wish(a, s?.takeIf { !it.isImageSubtitle })
    }

    /** Subtitle going with the audio track `a` (forced for French audio, full otherwise). */
    fun subtitleFor(a: MediaStream): MediaStream? =
        Tracks.pick(source, Carry(audio = Tracks.lang(a))).second?.takeIf { !it.isImageSubtitle }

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

private enum class Menu { Audio, Subtitles, Quality, Sound }

/** A line of a menu. */
private class Choice(val label: String, val current: Boolean, val onClick: () -> Unit)

@Composable
fun Player(screen: PlayerScreen) {
    val context = LocalContext.current
    val mpv = remember { Mpv(context) }
    var playback by remember { mutableStateOf<Playback?>(null) }
    var error by remember { mutableStateOf<String?>(null) }

    var controls by remember { mutableStateOf(true) }
    var menu by remember { mutableStateOf<Menu?>(null) }
    // any key press restarts the delay before the controls hide
    var activity by remember { mutableIntStateOf(0) }
    // position being chosen with left/right, applied once the presses stop
    var seekTarget by remember { mutableStateOf<Double?>(null) }
    var rootFocused by remember { mutableStateOf(false) }
    // statistics panel: `null` when hidden
    var stats by remember { mutableStateOf<List<Pair<String, String>>?>(null) }
    var showStats by remember { mutableStateOf(false) }
    var wantButtons by remember { mutableStateOf(false) }
    // short message at the top right (quality change…)
    var notice by remember { mutableStateOf<String?>(null) }
    val root = remember { FocusRequester() }
    val buttons = remember { FocusRequester() }

    /** Ends a stream on the server: final position, and the transcoding if there is one. */
    suspend fun close(p: Playback, report: PlaybackReport) {
        if (runCatching { p.client.reportStopped(report) }.isFailure) App.keepPendingStop(report)
        if (report.playMethod == "Transcode") p.client.stopTranscoding(report.playSessionId)
    }

    /** Opens a stream of `p` at `pos` seconds, in place of the current one. */
    suspend fun open(p: Playback, quality: Quality?, pos: Double, audio: MediaStream?, burn: MediaStream?, wish: Wish, force: Boolean = false) {
        val old = p.stream?.let { p.report(mpv) }
        val stream = p.prepare(quality, pos, audio, burn, force)
        if (old != null) close(p, old)
        p.stream = stream
        p.wish = wish
        mpv.load(stream.url, pos)
        runCatching { p.client.reportStart(p.report(mpv)) }
    }

    /** Opens an item: its record, the stream, then the extras (segments, next episode). */
    fun play(itemId: String, start: Double?) {
        val previous = playback
        val ending = previous?.stream?.let { previous.report(mpv, finished = mpv.ended) }
        App.scope.launch {
            if (previous != null && ending != null) {
                close(previous, ending)
                catalogueVersion++
            }
            val client = App.client
            attempt({ error = it }) {
                val item = client.item(itemId)
                val source = item.mediaSources.firstOrNull()
                if (source == null) {
                    error = "aucun fichier lisible pour cet élément"
                    return@attempt
                }
                val p = Playback(client, item, source)
                playback = p
                val wish = p.defaults()
                open(p, App.quality, start ?: item.resumeSecs, wish.audio, null, wish)
                launch { runCatching { p.segments = client.mediaSegments(item.id) } }
                if (item.kind == "Episode") launch { runCatching { p.next = client.nextEpisode(item) } }
            }
        }
    }

    /** Reopens the current item at the current position with another quality or track. */
    fun reload(quality: Quality?, audio: MediaStream?, burn: MediaStream?, subtitle: MediaStream?, message: String, force: Boolean = false) {
        val p = playback ?: return
        notice = message
        App.scope.launch {
            attempt({ notice = "Changement impossible : $it" }) {
                open(p, quality, mpv.pos, audio, burn, Wish(audio, subtitle), force)
            }
        }
    }

    fun leave() {
        App.back()
    }

    // the "Son" setting, applied before the first file and each time it changes
    val formats = remember { passthroughFormats(context) }
    LaunchedEffect(App.sound) { mpv.applySound(App.sound, formats) }

    LaunchedEffect(Unit) {
        runCatching { root.requestFocus() }
        mpv.applySound(App.sound, formats)
        play(screen.itemId, screen.start)
    }

    // the screen stays on during playback; the final position is sent when leaving
    DisposableEffect(Unit) {
        val window = (context as? Activity)?.window
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        onDispose {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            val last = playback
            val report = last?.stream?.let { last.report(mpv, finished = mpv.ended) }
            mpv.destroy()
            if (last != null && report != null) {
                App.scope.launch {
                    close(last, report)
                    catalogueVersion++
                }
            }
        }
    }

    // the app leaves the screen (home button, standby): pause
    LaunchedEffect(leftScreen) {
        if (leftScreen > 0) mpv.pause(true)
    }

    // once the stream is opened: the tracks asked for (the server's preferences at first)
    val current = playback
    val stream = current?.stream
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
                    "Format non décodé par l'appareil : conversion par le serveur", force = true)
            }
        }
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
        val next = playback?.next
        if (next != null) play(next.id, null) else leave()
    }

    LaunchedEffect(mpv.failed) {
        if (mpv.failed) error = "le fichier n'a pas pu être ouvert"
    }

    LaunchedEffect(mpv.cutOff) {
        if (mpv.cutOff) error = "la lecture s'est arrêtée à ${fmtTime(mpv.pos)} : la connexion au serveur a sans doute été perdue"
    }

    // statistics refreshed every second while shown (read off the main thread)
    LaunchedEffect(showStats) {
        if (!showStats) {
            stats = null
            return@LaunchedEffect
        }
        while (true) {
            val method = when (val q = playback?.stream?.quality) {
                null -> "Directe, sans transcodage"
                else -> "Transcodée par le serveur · ${q.label}"
            }
            stats = listOf("Lecture" to method) + withContext(Dispatchers.Default) { mpv.stats() }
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
        mpv.seekTo(target)
        seekTarget = null
    }

    // the controls hide on their own while the video plays
    LaunchedEffect(activity, mpv.paused, menu, seekTarget) {
        if (mpv.paused || menu != null || seekTarget != null) return@LaunchedEffect
        delay(4500)
        controls = false
    }
    LaunchedEffect(controls, menu) {
        if (!controls && menu == null) runCatching { root.requestFocus() }
    }
    LaunchedEffect(wantButtons, controls) {
        if (wantButtons && controls) {
            runCatching { buttons.requestFocus() }
            wantButtons = false
        }
    }

    val segment = current?.segments?.firstOrNull {
        it.kind in setOf("Intro", "Outro", "Recap") && mpv.pos >= it.start && mpv.pos < it.end - 1
    }
    // credits running to the end of the file: skipping them ends the item
    val segmentEndsFile = segment != null && segment.kind == "Outro" && mpv.duration > 0 && segment.end >= mpv.duration - 3

    fun seekBy(delta: Double) {
        if (!mpv.loaded) return
        val max = (mpv.duration - 1).coerceAtLeast(0.0)
        seekTarget = ((seekTarget ?: mpv.pos) + delta).coerceIn(0.0, max)
        controls = true
    }

    fun skipSegment() {
        val s = segment ?: return
        // (the end of the file is handled above: next episode, or back to the catalogue)
        if (segmentEndsFile) mpv.ended = true else mpv.seekTo(s.end)
    }

    /** Keys while the video itself has the focus (no button, no menu). */
    fun videoKey(event: KeyEvent): Boolean {
        if (event.type != KeyEventType.KeyDown) return false
        activity++
        // held key: larger and larger steps
        val step = 10.0 * (1 + event.nativeKeyEvent.repeatCount / 6).coerceAtMost(6)
        when (event.key) {
            Key.DirectionCenter, Key.Enter, Key.NumPadEnter -> {
                if (segment != null && !controls) skipSegment() else mpv.pause(!mpv.paused)
                controls = true
            }
            Key.DirectionLeft -> seekBy(-step)
            Key.DirectionRight -> seekBy(step)
            Key.DirectionUp -> controls = true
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
        val code = event.nativeKeyEvent.keyCode
        val handled = when (code) {
            AndroidKeyEvent.KEYCODE_MEDIA_PLAY_PAUSE -> { if (event.type == KeyEventType.KeyDown) mpv.pause(!mpv.paused); true }
            AndroidKeyEvent.KEYCODE_MEDIA_PLAY -> { if (event.type == KeyEventType.KeyDown) mpv.pause(false); true }
            AndroidKeyEvent.KEYCODE_MEDIA_PAUSE -> { if (event.type == KeyEventType.KeyDown) mpv.pause(true); true }
            AndroidKeyEvent.KEYCODE_MEDIA_STOP -> { if (event.type == KeyEventType.KeyDown) leave(); true }
            AndroidKeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> { if (event.type == KeyEventType.KeyDown) seekBy(30.0); true }
            AndroidKeyEvent.KEYCODE_MEDIA_REWIND -> { if (event.type == KeyEventType.KeyDown) seekBy(-30.0); true }
            AndroidKeyEvent.KEYCODE_MEDIA_NEXT -> { if (event.type == KeyEventType.KeyDown) current?.next?.let { play(it.id, null) }; true }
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
            menu != null -> {
                menu = null
                wantButtons = true
            }
            controls && !mpv.paused && error == null -> controls = false
            else -> leave()
        }
    }

    Box(
        Modifier
            .fillMaxSize()
            .onPreviewKeyEvent { mediaKey(it) }
            .focusRequester(root)
            .onFocusChanged { rootFocused = it.isFocused }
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

        // the subtitle is drawn here: mpv cannot draw over the video
        if (mpv.subtitle.isNotBlank() && error == null) {
            BasicText(
                mpv.subtitle.trim(),
                Modifier.align(Alignment.BottomCenter).padding(start = 110.dp, end = 110.dp, bottom = if (controls) 150.dp else 40.dp),
                style = TextStyle(
                    color = Color.White,
                    fontSize = 25.sp,
                    lineHeight = 31.sp,
                    fontWeight = FontWeight.SemiBold,
                    fontFamily = figtree(),
                    textAlign = TextAlign.Center,
                    shadow = Shadow(Color.Black, Offset(0f, 2f), blurRadius = 8f),
                ),
            )
        }

        val message = error
        if (message != null) {
            Box(Modifier.fillMaxSize().background(BG), Alignment.Center) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Txt("Lecture impossible", size = 22.sp, weight = FontWeight.Bold)
                    Spacer(Modifier.height(8.dp))
                    Txt(message, size = 14.sp, color = T2)
                    Spacer(Modifier.height(8.dp))
                    Txt("Retour pour revenir au catalogue.", size = 13.sp, color = T3)
                }
            }
            return@Box
        }

        if (mpv.buffering) {
            Spinner(Modifier.align(Alignment.Center), size = 56.dp)
        }

        AnimatedVisibility(controls, enter = fadeIn(), exit = fadeOut()) {
            Controls(
                playback = current,
                mpv = mpv,
                seekTarget = seekTarget,
                barFocused = rootFocused,
                buttons = buttons,
                onMenu = { menu = it },
                onNext = { current?.next?.let { play(it.id, null) } },
                onRestart = { mpv.seekTo(0.0) },
                onStats = { showStats = !showStats },
                onUp = { runCatching { root.requestFocus() } },
            )
        }

        stats?.let { lines ->
            Column(
                Modifier
                    .align(Alignment.TopStart)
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

        if (segment != null && menu == null) {
            val label = when {
                segment.kind == "Intro" -> "Passer l'intro"
                segment.kind == "Recap" -> "Passer le résumé"
                segmentEndsFile && current?.next != null -> "Épisode suivant"
                segmentEndsFile -> "Terminer"
                else -> "Passer le générique"
            }
            if (!controls) {
                Row(
                    Modifier
                        .align(Alignment.BottomEnd)
                        .padding(end = EDGE, bottom = 44.dp)
                        .background(T1, RoundedCornerShape(8.dp))
                        .padding(horizontal = 16.dp, vertical = 9.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Txt(label, size = 14.sp, weight = FontWeight.SemiBold, color = BG)
                    Txt("OK", size = 11.sp, weight = FontWeight.Bold, color = T3)
                }
            }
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
                            quality != null -> reload(quality, a, if (follow) null else stream.burned, sub, "Changement de piste audio…")
                            else -> {
                                current.selectAudio(mpv, a)
                                if (follow) current.selectText(mpv, sub)
                            }
                        }
                    }
                }
                Menu.Subtitles -> "Sous-titres" to listOf(
                    Choice("Désactivés", nowSub == null) {
                        current.rememberSubtitle(null)
                        if (stream?.burned != null) reload(App.quality, nowAudio, null, null, "Sous-titres désactivés…") else current.selectText(mpv, null)
                    },
                ) + current.subtitles.map { sub ->
                    Choice(sub.label + if (sub.isImageSubtitle) " (incrusté par le serveur)" else "", sub == nowSub) {
                        current.rememberSubtitle(sub)
                        when {
                            // image subtitle: only the server can draw it, into a transcoded picture
                            sub.isImageSubtitle -> reload(quality ?: App.quality, nowAudio, sub, null, "Sous-titres incrustés par le serveur…")
                            stream?.burned != null -> reload(App.quality, nowAudio, null, sub, "Changement de sous-titres…")
                            else -> current.selectText(mpv, sub)
                        }
                    }
                }
                Menu.Sound -> {
                    val sound = App.sound
                    val amp = "Ampli / barre de son : flux d'origine · " +
                        if (formats.isEmpty()) "aucun format accepté" else formats.joinToString(", ") { it.uppercase() }
                    // (the two output choices only exist when this libmpv can do passthrough)
                    val output = if (!PASSTHROUGH_IN_MPV) emptyList() else listOf(
                        Choice(amp, sound.passthrough && !sound.decoded) {
                            App.chooseSound(Sound(passthrough = true))
                        },
                        Choice("Décodé par l'appareil", !sound.passthrough && !sound.decoded) {
                            App.chooseSound(Sound(passthrough = false))
                        },
                    )
                    "Son" to output + listOf(
                        Choice("Renfort des dialogues (stéréo)", sound.dialogue) {
                            App.chooseSound(sound.copy(dialogue = !sound.dialogue))
                        },
                        Choice("Mode nuit (stéréo)", sound.night) {
                            App.chooseSound(sound.copy(night = !sound.night))
                        },
                    )
                }
                Menu.Quality -> "Qualité" to listOf(
                    Choice("Originale · ${current.source.resolutionLabel.orEmpty()}", quality == null) {
                        App.chooseQuality(null)
                        if (quality != null) reload(null, nowAudio, null, text, "Passage en qualité originale…")
                    },
                ) + QUALITIES.filter { it.needsTranscode(current.source) }.map { q ->
                    Choice(q.label, q == quality) {
                        App.chooseQuality(q)
                        if (q != quality) reload(q, nowAudio, stream?.burned, text, "Passage en ${q.label}…")
                    }
                }
            }
            ChoiceMenu(title, choices, wide = open == Menu.Sound) {
                menu = null
                wantButtons = true
            }
        }
    }
}

/** Title at the top; progress bar, times and buttons at the bottom. */
@Composable
private fun Controls(
    playback: Playback?,
    mpv: Mpv,
    seekTarget: Double?,
    barFocused: Boolean,
    buttons: FocusRequester,
    onMenu: (Menu) -> Unit,
    onNext: () -> Unit,
    onRestart: () -> Unit,
    onStats: () -> Unit,
    onUp: () -> Unit,
) {
    Box(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxWidth().height(130.dp).background(Brush.verticalGradient(listOf(Color(0xB3000000), Color.Transparent))))
        Box(
            Modifier
                .align(Alignment.BottomStart)
                .fillMaxWidth()
                .height(220.dp)
                .background(Brush.verticalGradient(listOf(Color.Transparent, Color(0xD9000000)))),
        )
        val item = playback?.item
        if (item != null) {
            Column(Modifier.padding(start = EDGE, end = EDGE, top = 30.dp)) {
                Txt(item.seriesName ?: item.name, size = 22.sp, weight = FontWeight.Bold, maxLines = 1)
                if (item.kind == "Episode") {
                    Txt("${item.episodeCode.orEmpty()} · ${item.name}", size = 14.sp, color = T2, maxLines = 1)
                }
            }
        }
        Column(Modifier.align(Alignment.BottomStart).padding(start = EDGE, end = EDGE, bottom = 30.dp)) {
            val shown = seekTarget ?: mpv.pos
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Txt(if (mpv.paused) "❙❙" else "▶", size = 13.sp, color = T1)
                Txt(fmtTime(shown), size = 14.sp, weight = FontWeight.SemiBold)
                Spacer(Modifier.weight(1f))
                if (mpv.duration > 0) Txt(fmtTime(mpv.duration), size = 14.sp, color = T2)
            }
            Spacer(Modifier.height(8.dp))
            // (thicker while the remote's left/right keys act on it)
            val thick = if (barFocused) 8.dp else 4.dp
            Box(Modifier.fillMaxWidth().height(8.dp), Alignment.CenterStart) {
                Box(Modifier.fillMaxWidth().height(thick).background(Color(0x4DFFFFFF), RoundedCornerShape(50)))
                val fraction = if (mpv.duration > 0) (shown / mpv.duration).toFloat().coerceIn(0f, 1f) else 0f
                Box(Modifier.fillMaxWidth(fraction).height(thick).background(ACCENT, RoundedCornerShape(50)))
            }
            Spacer(Modifier.height(14.dp))
            Row(
                Modifier.onPreviewKeyEvent {
                    if (it.key == Key.DirectionUp) {
                        if (it.type == KeyEventType.KeyDown) onUp()
                        true
                    } else {
                        false
                    }
                },
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                var first = true
                fun slot(): Modifier = if (first) Modifier.focusRequester(buttons).also { first = false } else Modifier
                if (playback != null && playback.audio.size > 1) {
                    PillButton("Audio", { onMenu(Menu.Audio) }, slot())
                }
                if (playback != null && playback.subtitles.isNotEmpty()) {
                    PillButton("Sous-titres", { onMenu(Menu.Subtitles) }, slot())
                }
                PillButton("Qualité", { onMenu(Menu.Quality) }, slot())
                PillButton("Son", { onMenu(Menu.Sound) })
                PillButton("Recommencer", onRestart)
                if (playback?.next != null) {
                    PillButton("Épisode suivant", onNext)
                }
                PillButton("Statistiques", onStats)
            }
        }
    }
}

/** Panel on the right: a list of choices, the current one having the focus. */
@Composable
private fun ChoiceMenu(title: String, choices: List<Choice>, wide: Boolean = false, onClose: () -> Unit) {
    val focus = remember { FocusRequester() }
    // (the choice that has the focus when the menu opens: it must not move afterwards)
    val initial = remember { choices.indexOfFirst { it.current }.coerceAtLeast(0) }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }

    Box(Modifier.fillMaxSize()) {
        Column(
            Modifier
                .align(Alignment.CenterEnd)
                .fillMaxHeight()
                .width(if (wide) 400.dp else 340.dp)
                .background(S1.copy(alpha = 0.96f))
                .padding(horizontal = 22.dp, vertical = 30.dp)
                .verticalScroll(rememberScrollState())
                // the focus stays in the menu: the buttons behind it are out of reach
                .focusProperties { onExit = { cancelFocusChange() } }
                .focusGroup(),
        ) {
            Txt(title, size = 20.sp, weight = FontWeight.Bold)
            Spacer(Modifier.height(14.dp))
            choices.forEachIndexed { index, choice ->
                Focusable(
                    onClick = {
                        choice.onClick()
                        onClose()
                    },
                    modifier = Modifier.padding(vertical = 3.dp).then(if (index == initial) Modifier.focusRequester(focus) else Modifier),
                    shape = RoundedCornerShape(8.dp),
                    scale = 1.02f,
                ) { focused ->
                    Row(
                        Modifier.fillMaxWidth().background(if (focused) T1 else Color.Transparent).padding(horizontal = 12.dp, vertical = 9.dp),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Txt(if (choice.current) "●" else "○", size = 10.sp, color = if (focused) BG else if (choice.current) ACCENT else T3)
                        Txt(choice.label, size = 14.sp, weight = FontWeight.Medium, color = if (focused) BG else T1, maxLines = 2)
                    }
                }
            }
        }
    }
}
