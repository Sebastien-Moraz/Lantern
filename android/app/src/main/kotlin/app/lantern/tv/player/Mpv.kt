// libmpv on Android: one player, drawing into the surface it is given.
//
// The device's hardware decoder (MediaCodec) draws the video into the surface by itself
// ("mediacodec_embed"): at the video's own resolution, in HDR, without going through the
// GPU, which is too small on a TV box for 4K HDR. mpv then cannot draw over the video:
// the text of the subtitles is handed to the interface (`subtitle`).
// Styled subtitles (ASS: fonts, colours, positions, signs of the anime) need mpv to draw
// them as on the desktop: for them the picture goes through the GPU ("gpu"), which a
// 1080p SDR video allows (`drawSubtitles`).
// mpv's state is mirrored into Compose state: its events arrive on its own thread and
// are forwarded to the main thread.
package app.lantern.tv.player

import app.lantern.tv.channelCount
import app.lantern.tv.decimal
import app.lantern.tv.tr
import android.content.Context
import android.hardware.display.DisplayManager
import android.media.AudioManager
import android.media.audiofx.DynamicsProcessing
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Surface
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import dev.jdtech.mpv.MPVLib
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeoutOrNull
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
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

/** Time a new player waits for the previous one to close, in ms. */
private const val GATE_TIMEOUT = 3_000L

/** Time a subtitle download is given to stop before the player is left undestroyed, in seconds. */
private const val SLOW_TIMEOUT = 35L

/** Time the main thread waits for mpv to let go of a surface that is going away, in ms. */
private const val DETACH_WAIT = 250L

private const val TAG = "LanternMpv"

private val gate = PlayerGate()

class Mpv(private val context: Context) : MPVLib.EventObserver {
    /** Created on the `cmd` thread, once the previous player is closed (see `create`). */
    private lateinit var lib: MPVLib

    /** libmpv is there (`cmd` thread only). */
    private var ready = false
    private val main = Handler(Looper.getMainLooper())

    /** Runs the commands that wait for the network (subtitle files). */
    private val slow = Executors.newSingleThreadExecutor()

    /**
     * Creates the player, runs every other command, in the order asked, then destroys it. Never
     * the main thread: mpv may not answer for a while (a hardware decoder that stalls, a
     * change of output), and the whole app would freeze with it.
     */
    private val cmd = Executors.newSingleThreadExecutor()

    private fun send(block: () -> Unit) {
        if (!destroyed) runCatching { cmd.execute { if (!destroyed) runCatching(block) } }
    }

    @Volatile
    private var destroyed = false

    /** Which `load` the events of mpv are about. */
    private val loads = LoadTracker()

    /** Number of the last `load` asked for (main thread). */
    private var generation = 0

    /** Position and duration in seconds. */
    var pos by mutableDoubleStateOf(0.0)
    var duration by mutableDoubleStateOf(0.0)
    var paused by mutableStateOf(false)

    /** Playback speed, kept from one file to the next (see `setSpeed`). */
    var speed by mutableDoubleStateOf(1.0)
        private set

    /** Waiting for the network (or the file is not opened yet). */
    var buffering by mutableStateOf(true)

    /** The file is opened: tracks are known, seeking works. */
    var loaded by mutableStateOf(false)

    /** Times playback (re)started at a new place: file opened, seek finished. */
    var restarts = 0
        private set

    /** The address of the file asked for last (`loaded` is about it once true). */
    var url by mutableStateOf<String?>(null)
        private set

    /** The stream stopped well before the end (connection lost): not "watched". */
    var cutOff by mutableStateOf(false)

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
     */
    private var holding = false

    /** Once released, the file stays paused: its SyncPlay group starts it. */
    private var startsPaused = false
    /** Audio session of mpv's output: the system's sound effects are attached to it. */
    private val audioSession = runCatching {
        context.getSystemService(AudioManager::class.java).generateAudioSessionId()
    }.getOrDefault(0)
    private var effect: DynamicsProcessing? = null
    private var sound: Sound? = null
    private var formats: List<String> = emptyList()

    /** What mpv was last given for the sound: options, filters, and the channels they are for. */
    private var audioOptions: Map<String, String>? = null
    private var filters = ""
    private var layout = ""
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
        displays?.registerDisplayListener(displayListener, main)
        cmd.execute {
            if (!gate.enter(GATE_TIMEOUT)) Log.w(TAG, "the previous player is still closing: starting all the same")
            // (left meanwhile: `destroy` leaves the gate)
            if (!destroyed) runCatching { create() }.onFailure { Log.e(TAG, "libmpv could not be created", it) }
        }
    }

    private fun create() {
        lib = MPVLib.create(context) ?: error("no libmpv")
        // libmpv copies mpv's messages to the system log whatever "msg-level" says, from the
        // verbose level on: they contain the stream address, hence the Jellyfin token
        lib.requestLogMessages(if (app.lantern.tv.BuildConfig.DEBUG) "warn" else "no")
        // the font of the subtitles: Android has no font lookup mpv can use
        val font = File(context.filesDir, "subfont.ttf")
        if (!font.exists()) {
            runCatching { context.assets.open("Figtree-Medium.ttf").use { src -> font.outputStream().use { src.copyTo(it) } } }
        }
        for ((k, v) in listOf(
            "config" to "yes",
            "config-dir" to context.filesDir.path,
            // the fonts of the subtitles: those of the file, otherwise subfont.ttf. Looking
            // through the system's fonts (fontconfig) took more than 2 s at each opening.
            "sub-font-provider" to "none",
            "osd-font-provider" to "none",
            // no surface yet: the video output starts when one is attached
            "vo" to "null",
            // the hardware decoder draws into the surface by itself (see `attach`)
            "hwdec" to "mediacodec,mediacodec-copy",
            // (when the GPU draws the picture, see `drawSubtitles`)
            "gpu-context" to "android",
            "opengl-es" to "yes",
            "profile" to "fast",
            "hwdec-codecs" to "h264,hevc,mpeg4,mpeg2video,vp8,vp9,av1",
            "ao" to "audiotrack,opensles",
            "audiotrack-session-id" to "$audioSession",
            "force-window" to "no",
            "idle" to "yes",
            // the end of the file pauses on the last frame: we decide what comes next
            "keep-open" to "yes",
            // TV boxes have little memory
            "demuxer-max-bytes" to "64MiB",
            "demuxer-max-back-bytes" to "16MiB",
            // no more than 45 s read ahead: filling 64 MiB at full speed saturated the Wi-Fi
            // (ping of 500 ms on the network, until the box lost its access point)
            "cache-secs" to "45",
            "network-timeout" to "30",
            // HTTPS servers must prove who they are: the token is in the address
            "tls-verify" to "yes",
            "sub-scale-with-window" to "yes",
            "input-default-bindings" to "no",
            "osd-level" to "0",
            // (silent outside of test builds, as above)
            "msg-level" to if (app.lantern.tv.BuildConfig.DEBUG) "all=warn" else "all=no",
        )) {
            lib.setOptionString(k, v)
        }
        // mpv has its own TLS, which knows no authority on Android. (without the file, HTTPS is
        // refused; plain HTTP goes on)
        runCatching { caBundle(context) }
            .onSuccess { lib.setOptionString("tls-ca-file", it.path) }
            .onFailure { Log.e(TAG, "trusted certificates could not be exported: no HTTPS playback", it) }
        lib.init()
        lib.addObserver(this)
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
        // (the audio filters depend on the channels of the track)
        if (PASSTHROUGH_IN_MPV) lib.observeProperty("audio-params/channels", MPVLib.MpvFormat.MPV_FORMAT_STRING)
        ready = true
    }

    /** Runs on the main thread, unless the player is gone. */
    private fun ui(block: () -> Unit) {
        main.post { if (!destroyed && !quitting) block() }
    }

    /** News of the file mpv is on: dropped if another one was asked for meanwhile. */
    private fun fileNews(block: () -> Unit) {
        val load = loads.current
        ui { if (load == generation) block() }
    }

    // ------------------------------------------------------------ mpv events (its thread)

    override fun eventProperty(property: String) {
        when (property) {
            "track-list" -> readTracks()
            "sub-text" -> fileNews { subtitle = "" }
            "audio-params/channels" -> ui { layoutKnown("") }
        }
    }

    override fun eventProperty(property: String, value: Long) {
        if (property == "time-pos") fileNews { pos = value.toDouble() }
    }

    override fun eventProperty(property: String, value: Double) {
        when (property) {
            "duration" -> fileNews { duration = value }
            "container-fps" -> fileNews { frameRateKnown(value) }
            "video-params/aspect" -> fileNews { if (value > 0.1) aspect = value.toFloat() }
        }
    }

    override fun eventProperty(property: String, value: Boolean) {
        when (property) {
            "pause" -> ui { if (!holding) paused = value }
            "paused-for-cache" -> ui { buffering = value || !loaded || holding }
            // a stream cut off (network, server restarted) also ends in "end of file" once
            // the cache is played: only an end near the real end counts as finished
            "eof-reached" -> fileNews {
                val nearEnd = duration <= 0 || pos >= duration - 30 || pos >= duration * 0.95
                if (value && !nearEnd) cutOff = true else ended = value
            }
        }
    }

    override fun eventProperty(property: String, value: String) {
        if (property == "sub-text") {
            if (app.lantern.tv.BuildConfig.DEBUG) android.util.Log.d("lantern", "subtitle: ${value.length} characters")
            fileNews { subtitle = value }
        }
        if (property == "audio-params/channels") ui { layoutKnown(value) }
    }

    /** Channels of the track being played ("5.1(side)"), empty while there is none. */
    private fun layoutKnown(value: String) {
        layout = value
        updateFilters()
    }

    override fun event(eventId: Int) {
        when (eventId) {
            MPVLib.MpvEvent.MPV_EVENT_START_FILE -> loads.started()
            MPVLib.MpvEvent.MPV_EVENT_FILE_LOADED -> {
                loads.opened()
                readTracks()
                // (0: no frame rate, an audio file for instance)
                val rate = lib.getPropertyDouble("container-fps") ?: 0.0
                fileNews {
                    loaded = true
                    buffering = holding
                    if (fps <= 0) frameRateKnown(rate)
                }
            }
            MPVLib.MpvEvent.MPV_EVENT_PLAYBACK_RESTART -> fileNews { restarts++ }
        }
    }

    /** (libmpv no longer announces the end of a file through `event`) */
    override fun eventEndFile(reason: Int, error: Int) {
        // ended before it was opened: unreadable file, server unreachable…
        loads.ended()?.let { load -> ui { confirmFailure(load, 20) } }
    }

    /**
     * The file of `load` ended without opening. A real failure leaves mpv with nothing to do;
     * if it is at work, on the file asked for since, the news came late (looked at again
     * `tries` times: mpv takes a moment to go idle).
     */
    private fun confirmFailure(load: Int, tries: Int) {
        if (load != generation || loaded) return
        send {
            val idle = lib.getPropertyBoolean("idle-active") != false
            ui {
                if (load != generation || loaded) return@ui
                if (idle) failed = true
                else if (tries > 0) main.postDelayed({ if (!destroyed && !quitting) confirmFailure(load, tries - 1) }, 100)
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
        fileNews { tracks = list }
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
        val load = generation
        main.postDelayed({
            if (!destroyed && holding && load == generation) {
                holding = false
                buffering = !loaded
                if (!startsPaused) send { lib.setPropertyBoolean("pause", false) }
            }
        }, delay)
    }

    /**
     * Asks mpv something on the `cmd` thread, in its turn: never while the player is being
     * destroyed. `null` without an answer within `timeout` ms.
     */
    private suspend fun <T : Any> ask(timeout: Long, block: () -> T?): T? {
        if (destroyed) return null
        val answer = runCatching { cmd.submit<T?> { if (destroyed || !ready) null else block() } }.getOrNull() ?: return null
        return try {
            withTimeoutOrNull(timeout) {
                while (!answer.isDone) delay(5)
                runCatching { answer.get() }.getOrNull()
            }
        } finally {
            // (still waiting for its turn: no longer wanted)
            answer.cancel(false)
        }
    }

    /** Playback statistics (label, value), read from mpv; empty if it does not answer. */
    suspend fun stats(): List<Pair<String, String>> = ask(3000) { readStats() }.orEmpty()

    private fun readStats(): List<Pair<String, String>> {
        fun s(name: String) = runCatching { lib.getPropertyString(name) }.getOrNull()?.takeIf { it.isNotBlank() }
        fun n(name: String) = s(name)?.toDoubleOrNull()
        return buildList {
            val size = "${s("video-params/w") ?: "?"}×${s("video-params/h") ?: "?"}"
            add(tr("Vidéo", "Video") to listOfNotNull(s("video-format")?.uppercase(), size, n("container-fps")?.let { decimal(tr("%.3f i/s", "%.3f fps"), it) }).joinToString(" · "))
            s("video-params/gamma")?.let { add(tr("Couleurs", "Colours") to listOfNotNull(it, s("video-params/primaries"), s("video-params/pixelformat")).joinToString(" · ")) }
            add(tr("Décodage", "Decoding") to when (val hw = s("hwdec-current")) {
                null, "no" -> tr("logiciel (processeur)", "software (processor)")
                else -> tr("matériel ($hw)", "hardware ($hw)")
            })
            add(tr("Sortie", "Output") to listOfNotNull(
                if (drawsSubtitles) tr("par le GPU, avec les sous-titres stylés", "through the GPU, with the styled subtitles") else tr("directe, à la résolution de la vidéo", "direct, at the resolution of the video"),
                n("display-fps")?.let { decimal(tr("écran %.2f Hz", "screen %.2f Hz"), it) },
                n("estimated-vf-fps")?.let { decimal(tr("affiché %.2f i/s", "shown %.2f fps"), it) },
            ).joinToString(" · "))
            val late = s("frame-drop-count") ?: "0"
            val undecoded = s("decoder-frame-drop-count") ?: "0"
            add(tr("Images perdues", "Dropped frames") to tr("$late à l'affichage · $undecoded au décodage", "$late on display · $undecoded in decoding"))
            n("video-bitrate")?.let { add(tr("Débit vidéo", "Video bitrate") to decimal("%.1f Mb/s", it / 1e6)) }
            // ("spdif-eac3": the track goes out as it is, decoded by the amplifier or the TV)
            val out = s("audio-out-params/format")
            add("Audio" to listOfNotNull(
                s("audio-codec-name")?.uppercase(),
                s("audio-params/channel-count")?.let { channelCount(it) },
                if (out?.startsWith("spdif") == true) tr("flux d'origine (passthrough)", "original stream (passthrough)") else s("audio-out-params/channel-count")?.let { tr("sortie ", "output ") + channelCount(it) },
            ).joinToString(" · "))
            n("demuxer-cache-duration")?.let { add("Cache" to decimal(tr("%.0f s en avance", "%.0f s ahead"), it)) }
        }
    }

    // ------------------------------------------------------------ commands (main thread)

    /**
     * Opens `url`, starting at `start` seconds. `with`: the audio ("aid", `null` for mpv's
     * choice) and subtitle ("sid") to open it with.
     */
    fun load(url: String, start: Double, with: Pair<String?, String> = null to "auto", startPaused: Boolean = false) {
        if (destroyed) return
        loaded = false
        buffering = true
        ended = false
        cutOff = false
        failed = false
        pos = start
        fps = 0.0
        subtitle = ""
        duration = 0.0
        tracks = emptyList()
        paused = startPaused
        startsPaused = startPaused
        // held until the frame rate of the video is known and the screen has followed
        holding = true
        val load = ++generation
        releaseIn(6000)
        this.url = url
        val begin = if (start > 1) "%.2f".format(java.util.Locale.ROOT, start) else "none"
        send {
            if (!ready) {
                ui { if (load == generation) failed = true }
                return@send
            }
            // (see `LoadTracker`)
            lib.command(arrayOf("stop"))
            loads.give(load)
            lib.setOptionString("start", begin)
            lib.setOptionString("aid", with.first ?: "auto")
            lib.setOptionString("sid", with.second)
            lib.setPropertyBoolean("pause", true)
            lib.command(arrayOf("loadfile", url))
        }
    }

    fun pause(value: Boolean) {
        if (destroyed) return
        // (the user decides: the playback is no longer held)
        if (holding) {
            holding = false
            buffering = !loaded
            paused = value
        }
        send { lib.setPropertyBoolean("pause", value) }
    }

    /** `exact`: not the nearest place the decoder can start from. */
    fun seekTo(secs: Double, exact: Boolean = false) {
        if (destroyed) return
        pos = secs
        ended = false
        val to = "%.2f".format(java.util.Locale.ROOT, secs)
        send { lib.command(arrayOf("seek", to, if (exact) "absolute+exact" else "absolute")) }
    }

    /** The position to the millisecond (`pos` is in whole seconds), or `pos` if mpv does not answer. */
    suspend fun exactPos(): Double = ask(1000) { lib.getPropertyDouble("time-pos") } ?: pos

    /** `id`: an audio track of `tracks`. */
    fun selectAudio(id: Int) {
        // (choosing the track already playing would still restart the audio, which with the
        // direct hardware decoder can lock mpv up: The Grand Tour, whose sound starts late)
        if (destroyed || tracks.any { it.type == "audio" && it.id == id && it.selected }) return
        send { lib.setPropertyString("aid", "$id") }
    }

    /** `id`: a subtitle track of `tracks`, or `null` for none. */
    fun selectSubtitle(id: Int?) {
        val subs = tracks.filter { it.type == "sub" }
        if (destroyed || (id == null && subs.none { it.selected }) || subs.any { it.id == id && it.selected }) return
        send { lib.setPropertyString("sid", id?.toString() ?: "no") }
    }

    /**
     * Adds a subtitle delivered as a separate file, and shows it once it is loaded. mpv
     * only answers once the file is downloaded, and the server may take several seconds
     * to extract it from the video: never from the main thread.
     */
    fun addSubtitle(url: String, title: String, language: String) {
        // (through `cmd`: not before the player is created, nor once it is being destroyed)
        send {
            if (ready) slow.execute {
                if (!destroyed) runCatching { lib.command(arrayOf("sub-add", url, "select", title, language)) }
            }
        }
    }

    /**
     * Applies the "Son" setting: `formats` are the compressed formats the audio output
     * plays as they are (see `passthroughFormats`).
     */
    fun applySound(value: Sound, formats: List<String>) {
        if (destroyed || value == sound) return
        sound = value
        this.formats = formats
        updateAudio()
    }

    /** Playback speed, 1 being the normal one. (`JvmName`: the setter of `speed` has the same name) */
    @JvmName("changeSpeed")
    fun setSpeed(value: Double) {
        if (destroyed || value == speed) return
        speed = value
        send { lib.setPropertyDouble("speed", value) }
        // (a compressed track cannot be sped up: it is decoded meanwhile)
        if (sound != null) updateAudio()
    }

    /** The compressed tracks go out as they are (at the normal speed): changing it would cut the sound. */
    val sentAsIs: Boolean get() = PASSTHROUGH_IN_MPV && sound?.sentAsIs(formats) == true

    /** Sets mpv's audio options from `sound` and `speed`. */
    private fun updateAudio() {
        val value = sound ?: return
        val options = if (PASSTHROUGH_IN_MPV) {
            // the treatments are audio filters (see `updateFilters`)
            val direct = sentAsIs && speed == 1.0
            mapOf("audio-spdif" to if (direct) formats.joinToString(",") else "")
        } else {
            fallbackOptions(value)
        }
        // (filters no longer wanted go first: they cannot take a compressed track)
        if (!value.decoded) updateFilters()
        if (options != audioOptions) {
            val first = audioOptions == null
            audioOptions = options
            // a track being played is closed, then opened again with the new output
            val current = if (first || !loaded) null else tracks.firstOrNull { it.type == "audio" && it.selected }?.id
            send {
                if (current != null) lib.setPropertyString("aid", "no")
                for ((k, v) in options) lib.setPropertyString(k, v)
                if (current != null) lib.setPropertyString("aid", "$current")
            }
        }
        updateFilters()
    }

    /** Sets mpv's audio filters for the "Son" setting and the channels of the track. */
    private fun updateFilters() {
        if (!PASSTHROUGH_IN_MPV) return
        val af = audioFilters(sound ?: return, layout)
        if (af == filters) return
        filters = af
        send { lib.setPropertyString("af", af) }
    }

    /**
     * The treatments without the audio filters (published libmpv): mpv's own mix into
     * stereo and the system's sound effects. The normalisation has no equivalent there.
     */
    private fun fallbackOptions(value: Sound): Map<String, String> {
        // mpv's own mix into stereo: the only place where the centre channel can be
        // raised; +4.6 dB on top of the usual -3 dB
        val stereo = value.dialogue || value.night
        effect?.release()
        effect = if (stereo) nightEffect(value.night) else null
        val limited = effect != null
        return mapOf(
            "audio-channels" to if (stereo) "stereo" else "auto-safe",
            "audio-swresample-o" to if (value.dialogue) "center_mix_level=1.2" else "",
            // the raised centre must not clip: the limiter of `nightEffect`, or a quieter mix
            "audio-normalize-downmix" to if (value.dialogue && !limited) "yes" else "no",
            // without the system's compressor: at least the one described in Dolby tracks
            "ad-lavc-ac3drc" to if (value.night && !limited) "1" else "0",
        )
    }

    /**
     * The system's dynamics processor on mpv's audio session: a compressor (`compress`,
     * the night mode: same values as the desktop app) followed by a limiter. `null` when
     * the device has none.
     */
    private fun nightEffect(compress: Boolean): DynamicsProcessing? = runCatching {
        if (Build.VERSION.SDK_INT < 28 || audioSession == 0) return null
        val config = DynamicsProcessing.Config.Builder(
            DynamicsProcessing.VARIANT_FAVOR_TIME_RESOLUTION, 2, false, 0, true, 1, false, 0, true,
        ).build()
        val band = DynamicsProcessing.MbcBand(true, 20000f, 10f, 300f, 5f, -30f, 6f, -90f, 1f, 0f, 11f)
        val mbc = DynamicsProcessing.Mbc(true, compress, 1)
        mbc.setBand(0, band)
        config.setMbcAllChannelsTo(mbc)
        config.setLimiterAllChannelsTo(DynamicsProcessing.Limiter(true, true, 0, 1f, 60f, 10f, -1f, 0f))
        DynamicsProcessing(0, audioSession, config).apply { enabled = true }
    }.getOrNull()

    // ------------------------------------------------------------ surface

    /** mpv draws the picture and the subtitles itself (styled subtitles), see the top of the file. */
    var drawsSubtitles by mutableStateOf(false)
        private set

    private val videoOutput get() = if (drawsSubtitles) "gpu" else "mediacodec_embed"

    /**
     * Changes of video output run on the `cmd` thread, in order, never on the main one: the
     * "gpu" output waits for the decoder's frames, announced through the main thread, so
     * changing it from there blocks both for good (the app froze when leaving a video with
     * styled subtitles).
     */
    private var lastOutput: Future<*>? = null

    private fun output(block: () -> Unit) {
        lastOutput = runCatching { cmd.submit { runCatching(block) } }.getOrNull()
    }

    /** Waits a little for the output changes asked so far (the surface is going away). */
    private fun awaitOutput() {
        runCatching { lastOutput?.get(DETACH_WAIT, TimeUnit.MILLISECONDS) }
    }

    /** The surface was given back ahead of time (see `releaseSurface`). */
    private var released = false

    /**
     * Closes the file being played before another one opens: the output may then change
     * without a decoder still at work (a decoder replaced mid-file can stall).
     */
    fun closeFile() {
        if (url != null) send { lib.command(arrayOf("stop")) }
    }

    /** Switches between the two ways of showing the video (the decoder starts again). */
    fun drawSubtitles(on: Boolean) {
        if (destroyed || on == drawsSubtitles) return
        drawsSubtitles = on
        val vo = videoOutput
        if (surface != null && !released) output { if (!destroyed) lib.setPropertyString("vo", vo) }
    }

    fun attach(surface: Surface) {
        if (destroyed) return
        this.surface = surface
        released = false
        matchFrameRate()
        val vo = videoOutput
        output {
            lib.attachSurface(surface)
            lib.setOptionString("force-window", "yes")
            lib.setPropertyString("vo", vo)
        }
    }

    /**
     * `false` when the device has no hardware decoder for this video: nothing is shown.
     * (`true` when mpv does not answer: nothing to conclude)
     */
    suspend fun hardwareDecoding(): Boolean = ask(3000) { lib.getPropertyString("hwdec-current") } != "no"

    fun resize(width: Int, height: Int) {
        send { lib.setPropertyString("android-surface-size", "${width}x$height") }
    }

    /** Set by `letGo`: the player is closing, mpv's news no longer reach the page. */
    private var quitting = false

    /**
     * Gives the surface back before the player closes, the main thread staying free meanwhile:
     * the "gpu" output needs it to stop. The page closes once it is done (a moment), so mpv
     * no longer draws on a surface that is going away.
     */
    suspend fun letGo() {
        if (destroyed || surface == null) return
        // the state seen by the page (position, end) stays as it is now, for the last report
        quitting = true
        output {
            // the file is closed first: without it, mpv would start a new decoder for the
            // empty output (more than a second)
            lib.command(arrayOf("stop"))
            lib.setPropertyString("vo", "null")
            lib.setOptionString("force-window", "no")
            lib.detachSurface()
        }
        val pending = lastOutput ?: return
        withTimeoutOrNull(1500) { while (!pending.isDone) delay(10) }
    }

    /**
     * The app is about to leave the screen: mpv lets go of the surface from now on, without
     * anyone waiting. The system takes the surface a moment later (`detach`), on the main
     * thread, which the "gpu" output needs to finish.
     */
    fun releaseSurface() {
        if (destroyed || released || surface == null) return
        released = true
        letGoOfSurface()
    }

    /** The app stayed on the screen after all: the video shows again. */
    fun regainSurface() {
        val s = surface ?: return
        if (released && s.isValid) attach(s)
    }

    private fun letGoOfSurface() = output {
        lib.setPropertyString("vo", "null")
        lib.setOptionString("force-window", "no")
        lib.detachSurface()
    }

    fun detach() {
        surface = null
        // Leaving the player: `destroy` has already asked mpv to let go of the surface. Waiting
        // here would block the main thread, which the "gpu" output needs to finish: the exit
        // then took the whole wait. mpv keeps its own reference to the surface meanwhile.
        if (destroyed) return
        if (!released) letGoOfSurface()
        released = false
        // (the app goes to the background: mpv must let go of the surface before it disappears)
        awaitOutput()
    }

    /** Not destroyed yet: a file may still be opened. */
    val alive: Boolean get() = !destroyed

    fun destroy() {
        if (destroyed) return
        destroyed = true
        runCatching { effect?.release() }
        displays?.unregisterDisplayListener(displayListener)
        val observer = this
        cmd.execute {
            try {
                if (::lib.isInitialized) close(observer)
                slow.shutdown()
            } finally {
                gate.leave()
            }
        }
        cmd.shutdown()
    }

    private fun close(observer: MPVLib.EventObserver) {
        runCatching {
            lib.removeObserver(observer)
            lib.setPropertyString("vo", "null")
            lib.detachSurface()
        }
        // (ends the playback at once, and with it a subtitle download still in progress)
        runCatching { lib.command(arrayOf("stop")) }
        slow.shutdown()
        // Destroying mpv under a command still running would crash the app: past the timeout of
        // the network, its memory is given up instead.
        if (runCatching { slow.awaitTermination(SLOW_TIMEOUT, TimeUnit.SECONDS) }.getOrDefault(false)) {
            runCatching { lib.destroy() }
        } else {
            Log.w(TAG, "a subtitle download does not stop: player left undestroyed")
        }
    }
}
