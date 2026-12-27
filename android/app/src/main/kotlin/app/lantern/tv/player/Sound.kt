// The "Son" setting of the TV app, and what the audio output can take as it is.
//
// An amplifier or a sound bar decodes Dolby and DTS itself (and only it can play Dolby
// Atmos or DTS:X): the track is then sent as it is over HDMI ("passthrough") instead of
// being decoded here. The treatments need the decoded sound, so they turn it off.
package app.lantern.tv.player

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.Build
import android.os.Handler
import android.os.Looper
import app.lantern.tv.BuildConfig
import app.lantern.tv.tr

data class Sound(
    /**
     * Sends Dolby / DTS tracks as they are when an amplifier, sound bar or TV decodes them.
     * Off by default: Android TV cannot adjust volume or mute a compressed HDMI bitstream.
     */
    val passthrough: Boolean = false,
    /** Raises the voices (the centre channel). */
    val dialogue: Boolean = false,
    /** Brings quiet and loud passages closer together. */
    val night: Boolean = false,
    /** Same volume from one video to the next (needs the audio filters). */
    val normalize: Boolean = false,
) {
    /** The treatments work on the decoded sound. */
    val decoded get() = dialogue || night || normalize

    /** Do the compressed tracks go out as they are, to an output that plays `formats`? */
    fun sentAsIs(formats: List<String>) = passthrough && !decoded && formats.isNotEmpty()

    val label get() = describe(PASSTHROUGH_IN_MPV)

    /** Short description; `custom`: with the app's own ffmpeg (see `PASSTHROUGH_IN_MPV`). */
    fun describe(custom: Boolean) = listOfNotNull(
        if (custom && passthrough && !decoded) tr("flux d'origine", "original stream") else null,
        if (dialogue) tr("dialogues", "dialogue") else null,
        if (night) tr("nuit", "night") else null,
        if (custom && normalize) tr("normalisé", "normalized") else null,
    ).joinToString(" · ").ifEmpty { tr("décodé", "decoded") }

    fun encode() = "$passthrough,$dialogue,$night,$normalize"

    companion object {
        /** (three values: saved before the normalisation existed) */
        fun decode(text: String?): Sound {
            val parts = text?.split(',')?.map { it == "true" } ?: return Sound()
            return if (parts.size in 3..4) Sound(parts[0], parts[1], parts[2], parts.getOrElse(3) { false }) else Sound()
        }
    }
}

/**
 * Whether the app ships its own libavformat and libavfilter
 * (scripts/build-android-ffmpeg.sh). The published dev.jdtech.mpv:libmpv has neither:
 *   - ffmpeg's "spdif" muxer, which wraps a compressed track for the HDMI output:
 *     without it mpv waits forever for a sound that never comes;
 *   - the filters of `audioFilters`.
 */
val PASSTHROUGH_IN_MPV: Boolean get() = BuildConfig.HAS_CUSTOM_FFMPEG

/** Channels of the layouts whose third one is the centre (mpv's names, also ffmpeg's). */
private val WITH_CENTRE = mapOf(
    "3.0" to 3,
    "5.0" to 5, "5.0(side)" to 5,
    "5.1" to 6, "5.1(side)" to 6,
    "6.1" to 7, "7.0" to 7,
    "7.1" to 8,
)

/**
 * mpv's `af` value for a track with this channel layout (`audio-params/channels`); empty
 * when there is nothing to do. Same chain and values as the desktop app (src/audio.rs).
 */
fun audioFilters(sound: Sound, layout: String): String {
    val chain = mutableListOf<String>()
    val channels = WITH_CENTRE[layout]
    if (sound.dialogue && channels != null) {
        // the centre channel (the voices): +4.6 dB
        chain += "pan=$layout|" + (0 until channels).joinToString("|") { if (it == 2) "c2=1.7*c2" else "c$it=c$it" }
    }
    if (sound.night) chain += "acompressor=threshold=-30dB:ratio=5:attack=10:release=300:makeup=11dB"
    if (sound.normalize) {
        // (works at 192 kHz internally and limits the peaks itself)
        chain += "loudnorm=I=-16:LRA=20:TP=-1.5"
        chain += "aresample=48000"
    } else if (chain.isNotEmpty()) {
        // what was raised must not clip
        chain += "alimiter=limit=-1dB:level=disabled"
    }
    if (chain.isEmpty()) return ""
    val graph = chain.joinToString(",")
    // (`%n%`: mpv takes the next n bytes as they are; the graph is plain ASCII)
    return "lavfi=graph=%${graph.length}%$graph"
}

/** mpv's name of a compressed format, Android's encoding, and the channels to ask about. */
private val FORMATS = listOf(
    Triple("ac3", AudioFormat.ENCODING_AC3, AudioFormat.CHANNEL_OUT_5POINT1),
    Triple("eac3", AudioFormat.ENCODING_E_AC3, AudioFormat.CHANNEL_OUT_5POINT1),
    Triple("dts", AudioFormat.ENCODING_DTS, AudioFormat.CHANNEL_OUT_5POINT1),
    Triple("dts-hd", AudioFormat.ENCODING_DTS_HD, AudioFormat.CHANNEL_OUT_7POINT1_SURROUND),
    Triple("truehd", AudioFormat.ENCODING_DOLBY_TRUEHD, AudioFormat.CHANNEL_OUT_7POINT1_SURROUND),
)

/**
 * Compressed formats the current audio output plays as they are (mpv's `audio-spdif`
 * names): what the device behind the HDMI output announces, and the user's "surround
 * sound" setting of the system.
 */
fun passthroughFormats(context: Context): List<String> {
    if (!PASSTHROUGH_IN_MPV) return emptyList()
    knownFormats?.let { return it }
    if (!watchingOutputs) {
        watchingOutputs = true
        runCatching {
            context.applicationContext.getSystemService(AudioManager::class.java)
                .registerAudioDeviceCallback(object : AudioDeviceCallback() {
                    override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>?) = forgetFormats()
                    override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>?) = forgetFormats()
                }, Handler(Looper.getMainLooper()))
        }
    }
    return askFormats(context).also { knownFormats = it }
}

/** The answer of `passthroughFormats` (each format takes a while to ask about), until the output changes. */
@Volatile
private var knownFormats: List<String>? = null
private var watchingOutputs = false

/** The audio output, or the system's "surround sound" setting, may have changed. */
fun forgetFormats() {
    knownFormats = null
}

private fun askFormats(context: Context): List<String> = runCatching {
    if (Build.VERSION.SDK_INT >= 29) {
        val attributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
            .build()
        FORMATS.filter { (_, encoding, channels) ->
            val format = AudioFormat.Builder().setEncoding(encoding).setSampleRate(48000).setChannelMask(channels).build()
            AudioTrack.isDirectPlaybackSupported(format, attributes)
        }.map { it.first }
    } else {
        val hdmi = setOf(AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC)
        val encodings = context.getSystemService(AudioManager::class.java)
            .getDevices(AudioManager.GET_DEVICES_OUTPUTS)
            .filter { it.type in hdmi }
            .flatMap { it.encodings.toList() }
        FORMATS.filter { it.second in encodings }.map { it.first }
    }
}.getOrDefault(emptyList())
