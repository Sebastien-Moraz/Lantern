// "Continue on…": the playback goes on on another device signed in to the same server. Only
// Jellyfin's own session requests are used, any client that can be driven remotely will do;
// the playback speed, which Jellyfin does not carry, is told to other Lanterns only.
// The same exists on the desktop (`src/jellyfin/handoff.rs`).

package app.lantern.tv.jellyfin

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/** Start of the text (`SendString`) that sets the playback speed of another Lantern. */
private const val RATE_PREFIX = "lantern:rate:"

/** Slowest and fastest speeds taken from another device. */
private val RATES = 0.25..2.0

/** Stream index that stands for "no subtitles" (without any index, the player chooses). */
const val NO_SUBTITLE = -1

/** Another device on which a playback can go on. */
data class RemoteSession(val sessionId: String, val deviceName: String, val clientName: String, val isLantern: Boolean)

/** A session as the server lists it (`/Sessions`). */
@Serializable
internal data class SessionInfo(
    val id: String = "",
    val userId: String = "",
    val deviceId: String = "",
    val deviceName: String = "",
    val client: String = "",
    val supportsRemoteControl: Boolean = false,
)

/**
 * The sessions of `userId` that can be driven from here, Lantern's first. `ownDevice`: this one.
 * (an administrator may drive anyone's: those of the others are left alone)
 */
internal fun List<SessionInfo>.targets(ownDevice: String, userId: String): List<RemoteSession> =
    filter { it.userId == userId && it.supportsRemoteControl && it.id.isNotEmpty() && it.deviceId != ownDevice }
        .map { RemoteSession(it.id, it.deviceName.ifEmpty { it.client }, it.client, it.client.equals(CLIENT_NAME, ignoreCase = true)) }
        // (stable: the server's order is kept otherwise)
        .sortedByDescending { it.isLantern }

/**
 * Speed asked for by the text of a `SendString` command: brought within `RATES`. `null` for any
 * other text, or a value that is no speed at all.
 */
internal fun parseRate(text: String): Double? {
    if (!text.startsWith(RATE_PREFIX)) return null
    return text.removePrefix(RATE_PREFIX).toDoubleOrNull()?.takeIf { it.isFinite() && it > 0 }?.coerceIn(RATES)
}

/** Body of `Client.sendPlaybackRate`. */
internal fun rateBody(rate: Double): String = buildJsonObject {
    put("Name", "SendString")
    putJsonObject("Arguments") { put("String", "$RATE_PREFIX$rate") }
}.toString()

/** Tracks asked for by another device (Jellyfin indices; negative: none). */
data class AskedTracks(val audio: Int? = null, val subtitle: Int? = null) {
    /** These tracks, those of `default` for what is not asked for or not in `source`. */
    fun over(default: Pair<MediaStream?, MediaStream?>, source: MediaSource): Pair<MediaStream?, MediaStream?> {
        fun find(kind: String, index: Int?) = source.mediaStreams.firstOrNull { it.kind == kind && it.index == index }
        return (find("Audio", audio) ?: default.first) to
            (if (subtitle != null && subtitle < 0) null else find("Subtitle", subtitle) ?: default.second)
    }
}
