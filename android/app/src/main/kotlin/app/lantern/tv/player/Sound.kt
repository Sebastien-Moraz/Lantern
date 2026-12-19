// The "Son" setting of the TV app, and what the audio output can take as it is.
//
// An amplifier or a sound bar decodes Dolby and DTS itself (and only it can play Dolby
// Atmos or DTS:X): the track is then sent as it is over HDMI ("passthrough") instead of
// being decoded here. The two treatments need the decoded sound, so they turn it off.
package app.lantern.tv.player

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.Build

data class Sound(
    /** Sends Dolby / DTS tracks as they are when the amplifier, sound bar or TV takes them. */
    val passthrough: Boolean = true,
    /** Raises the voices (the centre channel) in a stereo mix. */
    val dialogue: Boolean = false,
    /** Brings quiet and loud passages closer together. */
    val night: Boolean = false,
) {
    /** The treatments work on the decoded sound. */
    val decoded get() = dialogue || night

    val label
        get() = listOfNotNull(
            if (passthrough && !decoded && PASSTHROUGH_IN_MPV) "flux d'origine" else null,
            if (dialogue) "dialogues" else null,
            if (night) "nuit" else null,
        ).joinToString(" · ").ifEmpty { "décodé" }

    fun encode() = "$passthrough,$dialogue,$night"

    companion object {
        fun decode(text: String?): Sound {
            val parts = text?.split(',')?.map { it == "true" } ?: return Sound()
            return if (parts.size == 3) Sound(parts[0], parts[1], parts[2]) else Sound()
        }
    }
}

/**
 * Whether the libmpv in use can wrap a compressed track for the HDMI output (ffmpeg's
 * "spdif" muxer). Without it mpv waits forever for a sound that never comes.
 *
 * The published dev.jdtech.mpv:libmpv (1.0.0 and 1.1.0) is built without any muxer:
 * `false` until the app ships a libavformat that has it (scripts/build-android-ffmpeg.sh
 * is meant to build one; it has not been run yet).
 */
const val PASSTHROUGH_IN_MPV = false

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
fun passthroughFormats(context: Context): List<String> = runCatching {
    if (!PASSTHROUGH_IN_MPV) return emptyList()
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
