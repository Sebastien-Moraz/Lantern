// libmpv on Android: one player, drawing into the surface it is given.
//
// The device's hardware decoder (MediaCodec) draws the video into the surface by itself
// ("mediacodec_embed"): at the video's own resolution, in HDR, without going through the
// GPU, which is too small on a TV box for 4K HDR. mpv therefore cannot draw over the
// video: the text of the subtitles is handed to the interface (`subtitle`).
// mpv's state is mirrored into Compose state: its events arrive on its own thread and
// are forwarded to the main thread.
package app.lantern.tv.player

import android.content.Context
import android.hardware.display.DisplayManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.jdtech.mpv.MPVLib
import java.io.File
import java.util.concurrent.Executors
import kotlin.math.abs

/** A track of the file being played, as mpv sees it. */
data class Track(
    val id: Int,
    /** "video", "audio" or "sub". */
    val type: String,
    val selected: Boolean,
    /** Address of a subtitle added as a separate file, `null` for the file's own tracks. */
    val external: String?,
)

class Mpv(private val context: Context) : MPVLib.EventObserver {
    private val lib = MPVLib.create(context) ?: error("libmpv could not be created")
    private val main = Handler(Looper.getMainLooper())

    /** Runs the commands that wait for the network, then the destruction of the player. */
    private val slow = Executors.newSingleThreadExecutor()

    @Volatile
    private var destroyed = false

    // file being opened: between START_FILE and FILE_LOADED (mpv's thread only)
    private var opening = false
    private var opened = false

    /** Position and duration in seconds. */
    var pos by mutableDoubleStateOf(0.0)
    var duration by mutableDoubleStateOf(0.0)
    var paused by mutableStateOf(false)

    /** Waiting for the network (or the file is not opened yet). */
    var buffering by mutableStateOf(true)

    /** The file is opened: tracks are known, seeking works. */
    var loaded by mutableStateOf(false)

    /** The end of the file was reached. */
    var ended by mutableStateOf(false)

    /** The file could not be opened. */
    var failed by mutableStateOf(false)
    var tracks by mutableStateOf<List<Track>>(emptyList())

    /** Text of the subtitle to show now (empty: none): the interface draws it. */
    var subtitle by mutableStateOf("")

    /** Width / height of the picture: the surface is given this shape. */
    var aspect by mutableStateOf(16f / 9f)

    /** Frame rate of the video (0 while unknown), and the surface it is drawn into. */
    private var fps = 0.0
    private var surface: Surface? = null

    /**
     * The file is opened but kept paused while the screen changes its frame rate: the
     * picture goes black for a second or two, and what plays meanwhile would be lost.
     * `holdId` tells the delayed releases of an earlier file from those of this one.
     */
    private var holding = false
    private var holdId = 0
    private val displays = context.getSystemService(DisplayManager::class.java)
    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) {}
        override fun onDisplayRemoved(displayId: Int) {}

        // the new mode is set: the TV still needs a moment to lock onto the signal
        override fun onDisplayChanged(displayId: Int) {
            if (holding && fps > 0) releaseIn(1200)
        }
    }

    init {
        // the font of the subtitles: Android has no font lookup mpv can use
        val font = File(context.filesDir, "subfont.ttf")
        if (!font.exists()) {
            runCatching { context.assets.open("Figtree-Medium.ttf").use { src -> font.outputStream().use { src.copyTo(it) } } }
        }
        for ((k, v) in listOf(
            "config" to "yes",
            "config-dir" to context.filesDir.path,
            // no surface yet: the video output starts when one is attached
            "vo" to "null",
            // the hardware decoder draws into the surface by itself (see `attach`)
            "hwdec" to "mediacodec",
            "hwdec-codecs" to "h264,hevc,mpeg4,mpeg2video,vp8,vp9,av1",
            "ao" to "audiotrack,opensles",
            "force-window" to "no",
            "idle" to "yes",
            // the end of the file pauses on the last frame: we decide what comes next
            "keep-open" to "yes",
            // TV boxes have little memory
            "demuxer-max-bytes" to "64MiB",
            "demuxer-max-back-bytes" to "16MiB",
            "network-timeout" to "30",
            "sub-scale-with-window" to "yes",
            "input-default-bindings" to "no",
            "osd-level" to "0",
            // mpv's messages go to the system log, and they contain the stream address,
            // hence the Jellyfin token: silent outside of test builds
            "msg-level" to if (app.lantern.tv.BuildConfig.DEBUG) "all=warn" else "all=no",
        )) {
            lib.setOptionString(k, v)
        }
        lib.init()
        lib.addObserver(this)
        displays?.registerDisplayListener(displayListener, main)
        // (as whole seconds: one event per second instead of one per frame)
        lib.observeProperty("time-pos", MPVLib.MpvFormat.MPV_FORMAT_INT64)
        lib.observeProperty("duration", MPVLib.MpvFormat.MPV_FORMAT_DOUBLE)
        lib.observeProperty("pause", MPVLib.MpvFormat.MPV_FORMAT_FLAG)
        lib.observeProperty("paused-for-cache", MPVLib.MpvFormat.MPV_FORMAT_FLAG)
        lib.observeProperty("eof-reached", MPVLib.MpvFormat.MPV_FORMAT_FLAG)
        lib.observeProperty("track-list", MPVLib.MpvFormat.MPV_FORMAT_NONE)
        lib.observeProperty("container-fps", MPVLib.MpvFormat.MPV_FORMAT_DOUBLE)
        lib.observeProperty("video-params/aspect", MPVLib.MpvFormat.MPV_FORMAT_DOUBLE)
        lib.observeProperty("sub-text", MPVLib.MpvFormat.MPV_FORMAT_STRING)
    }

    /** Runs on the main thread, unless the player is gone. */
    private fun ui(block: () -> Unit) {
        main.post { if (!destroyed) block() }
    }

    // ------------------------------------------------------------ mpv events (its thread)

    override fun eventProperty(property: String) {
        when (property) {
            "track-list" -> readTracks()
            "sub-text" -> ui { subtitle = "" }
        }
    }

    override fun eventProperty(property: String, value: Long) {
        if (property == "time-pos") ui { pos = value.toDouble() }
    }

    override fun eventProperty(property: String, value: Double) {
        when (property) {
            "duration" -> ui { duration = value }
            "container-fps" -> ui { frameRateKnown(value) }
            "video-params/aspect" -> ui { if (value > 0.1) aspect = value.toFloat() }
        }
    }

    override fun eventProperty(property: String, value: Boolean) {
        when (property) {
            "pause" -> ui { if (!holding) paused = value }
            "paused-for-cache" -> ui { buffering = value || !loaded || holding }
            "eof-reached" -> ui { ended = value }
        }
    }

    override fun eventProperty(property: String, value: String) {
        if (property == "sub-text") {
            if (app.lantern.tv.BuildConfig.DEBUG) android.util.Log.d("lantern", "subtitle: ${value.length} characters")
            ui { subtitle = value }
        }
    }

    override fun event(eventId: Int) {
        when (eventId) {
            MPVLib.MpvEvent.MPV_EVENT_START_FILE -> {
                opening = true
                opened = false
            }
            MPVLib.MpvEvent.MPV_EVENT_FILE_LOADED -> {
                opened = true
                readTracks()
                // (0: no frame rate, an audio file for instance)
                val rate = lib.getPropertyDouble("container-fps") ?: 0.0
                ui {
                    loaded = true
                    buffering = holding
                    if (fps <= 0) frameRateKnown(rate)
                }
            }
            MPVLib.MpvEvent.MPV_EVENT_END_FILE -> {
                // ended before it was opened: unreadable file, server unreachable…
                if (opening && !opened) ui { failed = true }
                opening = false
            }
        }
    }

    private fun readTracks() {
        if (destroyed) return
        val count = lib.getPropertyInt("track-list/count") ?: 0
        val list = (0 until count).mapNotNull { i ->
            val id = lib.getPropertyInt("track-list/$i/id") ?: return@mapNotNull null
            val type = lib.getPropertyString("track-list/$i/type") ?: return@mapNotNull null
            val external = lib.getPropertyBoolean("track-list/$i/external") == true
            Track(
                id = id,
                type = type,
                selected = lib.getPropertyBoolean("track-list/$i/selected") == true,
                external = if (external) lib.getPropertyString("track-list/$i/external-filename") else null,
            )
        }
        ui { tracks = list }
    }

    /**
     * Asks the screen to run at the video's frame rate (24 images per second on a 60 Hz
     * screen stutter: every other image stays longer). The system only switches if the
     * user allows it (Settings → Display → Match content frame rate).
     */
    private fun matchFrameRate() {
        val s = surface ?: return
        if (fps < 1 || !s.isValid) return
        runCatching {
            if (Build.VERSION.SDK_INT >= 31) {
                s.setFrameRate(fps.toFloat(), Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE, Surface.CHANGE_FRAME_RATE_ALWAYS)
            } else if (Build.VERSION.SDK_INT >= 30) {
                s.setFrameRate(fps.toFloat(), Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE)
            }
        }
    }

    /** The frame rate of the opened file is known: the screen is asked to follow. */
    private fun frameRateKnown(value: Double) {
        fps = value
        matchFrameRate()
        // no change of mode to wait for: plays at once; otherwise once it is done
        // (or after a moment, should the system decide not to change)
        if (holding) releaseIn(if (modeSwitchExpected()) 2500 else 0)
    }

    /**
     * `true` when asking for the video's frame rate will make the screen change its mode
     * with a visible interruption: the user allows it, the current mode does not suit
     * the video, and another one does.
     */
    private fun modeSwitchExpected(): Boolean = runCatching {
        if (Build.VERSION.SDK_INT < 31 || fps < 1) return false
        if (displays?.matchContentFrameRateUserPreference != DisplayManager.MATCH_CONTENT_FRAMERATE_ALWAYS) return false
        val display = context.display ?: return false
        // (a multiple suits too: 30 images per second on a 60 Hz screen)
        fun suits(rate: Float) = (1..4).any { abs(rate - it * fps) < 0.02 * it }
        val mode = display.mode
        !suits(mode.refreshRate) && display.supportedModes.any {
            it.physicalWidth == mode.physicalWidth && it.physicalHeight == mode.physicalHeight && suits(it.refreshRate)
        }
    }.getOrDefault(false)

    /** Starts the playback held by `load`, in `delay` milliseconds at the latest. */
    private fun releaseIn(delay: Long) {
        val id = holdId
        main.postDelayed({
            if (!destroyed && holding && id == holdId) {
                holding = false
                buffering = !loaded
                lib.setPropertyBoolean("pause", false)
            }
        }, delay)
    }

    /** Playback statistics (label, value), read from mpv. Slow: call off the main thread. */
    fun stats(): List<Pair<String, String>> {
        if (destroyed) return emptyList()
        fun s(name: String) = runCatching { lib.getPropertyString(name) }.getOrNull()?.takeIf { it.isNotBlank() }
        fun n(name: String) = s(name)?.toDoubleOrNull()
        return buildList {
            val size = "${s("video-params/w") ?: "?"}×${s("video-params/h") ?: "?"}"
            add("Vidéo" to listOfNotNull(s("video-format")?.uppercase(), size, n("container-fps")?.let { "%.3f i/s".format(it) }).joinToString(" · "))
            s("video-params/gamma")?.let { add("Couleurs" to listOfNotNull(it, s("video-params/primaries"), s("video-params/pixelformat")).joinToString(" · ")) }
            add("Décodage" to when (val hw = s("hwdec-current")) {
                null, "no" -> "logiciel (processeur)"
                else -> "matériel ($hw)"
            })
            add("Sortie" to listOfNotNull(
                "directe, à la résolution de la vidéo",
                n("display-fps")?.let { "écran %.2f Hz".format(it) },
                n("estimated-vf-fps")?.let { "affiché %.2f i/s".format(it) },
            ).joinToString(" · "))
            add("Images perdues" to "${s("frame-drop-count") ?: "0"} à l'affichage · ${s("decoder-frame-drop-count") ?: "0"} au décodage")
            n("video-bitrate")?.let { add("Débit vidéo" to "%.1f Mb/s".format(it / 1e6)) }
            add("Audio" to listOfNotNull(s("audio-codec-name")?.uppercase(), s("audio-params/channel-count")?.let { "$it canaux" }, s("current-ao")).joinToString(" · "))
            n("demuxer-cache-duration")?.let { add("Cache" to "%.0f s en avance".format(it)) }
        }
    }

    // ------------------------------------------------------------ commands (main thread)

    /** Opens `url`, starting at `start` seconds. */
    fun load(url: String, start: Double) {
        if (destroyed) return
        loaded = false
        buffering = true
        ended = false
        failed = false
        pos = start
        fps = 0.0
        subtitle = ""
        duration = 0.0
        tracks = emptyList()
        paused = false
        // held until the frame rate of the video is known and the screen has followed
        holding = true
        holdId++
        releaseIn(6000)
        lib.setOptionString("start", if (start > 1) "%.2f".format(java.util.Locale.ROOT, start) else "none")
        lib.setPropertyBoolean("pause", true)
        lib.command(arrayOf("loadfile", url))
    }

    fun pause(value: Boolean) {
        if (destroyed) return
        // (the user decides: the playback is no longer held)
        if (holding) {
            holding = false
            buffering = !loaded
            paused = value
        }
        lib.setPropertyBoolean("pause", value)
    }

    fun seekTo(secs: Double) {
        if (destroyed) return
        pos = secs
        ended = false
        lib.command(arrayOf("seek", "%.2f".format(java.util.Locale.ROOT, secs), "absolute"))
    }

    /** `id`: an audio track of `tracks`. */
    fun selectAudio(id: Int) {
        if (!destroyed) lib.setPropertyString("aid", "$id")
    }

    /** `id`: a subtitle track of `tracks`, or `null` for none. */
    fun selectSubtitle(id: Int?) {
        if (!destroyed) lib.setPropertyString("sid", id?.toString() ?: "no")
    }

    /**
     * Adds a subtitle delivered as a separate file, and shows it once it is loaded. mpv
     * only answers once the file is downloaded, and the server may take several seconds
     * to extract it from the video: never from the main thread.
     */
    fun addSubtitle(url: String, title: String, language: String) {
        slow.execute {
            if (!destroyed) runCatching { lib.command(arrayOf("sub-add", url, "select", title, language)) }
        }
    }

    // ------------------------------------------------------------ surface

    fun attach(surface: Surface) {
        if (destroyed) return
        this.surface = surface
        matchFrameRate()
        lib.attachSurface(surface)
        lib.setOptionString("force-window", "yes")
        lib.setPropertyString("vo", "mediacodec_embed")
    }

    /** `false` when the device has no hardware decoder for this video: nothing is shown. */
    fun hardwareDecoding(): Boolean =
        destroyed || runCatching { lib.getPropertyString("hwdec-current") }.getOrNull().let { it != null && it != "no" }

    fun resize(width: Int, height: Int) {
        if (!destroyed) lib.setPropertyString("android-surface-size", "${width}x$height")
    }

    fun detach() {
        surface = null
        if (destroyed) return
        lib.setPropertyString("vo", "null")
        lib.setOptionString("force-window", "no")
        lib.detachSurface()
    }

    fun destroy() {
        if (destroyed) return
        destroyed = true
        displays?.unregisterDisplayListener(displayListener)
        lib.removeObserver(this)
        runCatching { lib.setPropertyString("vo", "null") }
        runCatching { lib.detachSurface() }
        // (ends the playback at once, and with it a subtitle download still in progress)
        runCatching { lib.command(arrayOf("stop")) }
        slow.execute { lib.destroy() }
        slow.shutdown()
    }
}
