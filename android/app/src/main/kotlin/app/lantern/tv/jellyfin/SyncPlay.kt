// SyncPlay (watching together): what the server sends and is sent about a group, its clock,
// and the decisions that keep a player with its group. As src/jellyfin/syncplay.rs.
//
// The server leads: a pause or a seek asked here is only sent to it, and applied when the
// command comes back, as on the other players. Its commands name a moment of its own clock.
package app.lantern.tv.jellyfin

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import java.time.Instant
import java.time.OffsetDateTime
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlin.math.roundToLong

/** A group of clients watching together. */
@Serializable
data class SyncPlayGroup(
    val groupId: String = "",
    val groupName: String = "",
    /** Names of the users in the group. */
    val participants: List<String> = emptyList(),
    /** "Idle", "Waiting" (somebody is loading), "Paused", "Playing". */
    val state: String = "",
)

enum class SyncPlayAction { Unpause, Pause, Stop, Seek }

/** What the server asks every player of the group to do, at the same moment. */
@Serializable
data class SyncPlayCommand(
    val groupId: String,
    /** Moment to do it (UTC, clock of the server). */
    @SerialName("When") val at: String,
    val command: SyncPlayAction,
    /** Position of the group at that moment. */
    val positionTicks: Long? = null,
    /** Entry of the group's queue the command is about. */
    val playlistItemId: String = "",
)

enum class SyncPlayUpdateType {
    UserJoined, UserLeft, GroupJoined, GroupLeft, StateUpdate, PlayQueue, NotInGroup, GroupDoesNotExist,
    LibraryAccessDenied, Unknown,
}

/** News of the group; `data`: a user name, a `SyncPlayGroup`, a `SyncPlayQueue`, by `type`. */
@Serializable
data class SyncPlayGroupUpdate(
    val groupId: String = "",
    // (one this version does not know is read as the default)
    val type: SyncPlayUpdateType = SyncPlayUpdateType.Unknown,
    val data: JsonElement? = null,
)

@Serializable
data class SyncPlayQueueItem(val itemId: String = "", val playlistItemId: String = "")

/** The queue of the group (`PlayQueue` update). */
@Serializable
data class SyncPlayQueue(
    val reason: String = "",
    val playlist: List<SyncPlayQueueItem> = emptyList(),
    val playingItemIndex: Int = -1,
    val startPositionTicks: Long = 0,
) {
    val current: SyncPlayQueueItem? get() = playlist.getOrNull(playingItemIndex)

    /**
     * The group is (re)starting its current item, and waits for everyone to be ready; the
     * other updates only rearrange what comes next.
     */
    val restarts: Boolean get() = reason in setOf("NewPlaylist", "SetCurrentItem", "NextItem", "PreviousItem")
}

/** Answer of `/GetUtcTime`: when the request arrived, when the answer left. */
@Serializable
data class UtcTime(val requestReceptionTime: String = "", val responseTransmissionTime: String = "")

/** Jellyfin writes the same identifier with or without dashes. */
fun sameId(a: String, b: String): Boolean = a.replace("-", "").equals(b.replace("-", ""), ignoreCase = true)

fun toTicks(secs: Double): Long = (secs.coerceAtLeast(0.0) * TICKS_PER_SEC).roundToLong()

// ------------------------------------------------------------ requests

/** State of this player, for `Ready` and `Buffering`. */
data class SyncPlayReport(
    /** Moment of the measure (UTC, clock of the server). */
    val at: String,
    val positionTicks: Long,
    val isPlaying: Boolean,
    val playlistItemId: String,
)

sealed class SyncPlayRequest(val path: String, val body: JsonObject? = null) {
    class New(name: String) : SyncPlayRequest("/SyncPlay/New", buildJsonObject { put("GroupName", name) })
    class Join(groupId: String) : SyncPlayRequest("/SyncPlay/Join", buildJsonObject { put("GroupId", groupId) })
    data object Leave : SyncPlayRequest("/SyncPlay/Leave")
    class SetNewQueue(itemId: String, startTicks: Long) : SyncPlayRequest(
        "/SyncPlay/SetNewQueue",
        buildJsonObject {
            putJsonArray("PlayingQueue") { add(itemId) }
            put("PlayingItemPosition", 0)
            put("StartPositionTicks", startTicks)
        },
    )
    data object Pause : SyncPlayRequest("/SyncPlay/Pause")
    data object Unpause : SyncPlayRequest("/SyncPlay/Unpause")
    class Seek(ticks: Long) : SyncPlayRequest("/SyncPlay/Seek", buildJsonObject { put("PositionTicks", ticks) })
    data object Stop : SyncPlayRequest("/SyncPlay/Stop")
    class Ready(report: SyncPlayReport) : SyncPlayRequest("/SyncPlay/Ready", body(report))
    class Buffering(report: SyncPlayReport) : SyncPlayRequest("/SyncPlay/Buffering", body(report))

    /** The group no longer waits for this player (it does not follow), or does again. */
    class SetIgnoreWait(ignore: Boolean) :
        SyncPlayRequest("/SyncPlay/SetIgnoreWait", buildJsonObject { put("IgnoreWait", ignore) })

    /** Travel time to the server, in ms. */
    class Ping(ms: Long) : SyncPlayRequest("/SyncPlay/Ping", buildJsonObject { put("Ping", ms) })

    private companion object {
        fun body(r: SyncPlayReport) = buildJsonObject {
            put("When", r.at)
            put("PositionTicks", r.positionTicks)
            put("IsPlaying", r.isPlaying)
            put("PlaylistItemId", r.playlistItemId)
        }
    }
}

// ------------------------------------------------------------ social events

// Jellyfin does not tell who paused, and carries no reaction: the optional `Lantern.Server`
// plugin does, by passing each event on to the group. Without it nothing arrives.

/** The reactions on offer; any other one received is ignored. */
val REACTIONS = listOf("😂", "😮", "❤️", "🔥")

/** Start of the text (command "SendString") that carries an event of the plugin. */
internal const val SOCIAL_PREFIX = "lantern:syncplay:"

@Serializable
enum class SocialKind {
    @SerialName("reaction") Reaction,
    @SerialName("pause") Pause,
    @SerialName("unpause") Unpause,
    @SerialName("seek") Seek,
}

/** What a member of the group has just done. */
@Serializable
data class SyncPlaySocialEvent(
    val groupId: String,
    val userId: String = "",
    val userName: String = "",
    val kind: SocialKind,
    val emoji: String? = null,
    val positionTicks: Long? = null,
)

// (camelCase as it is, unlike the server's own messages)
private val SOCIAL_JSON = Json { ignoreUnknownKeys = true }

/** The event in a text of the plugin; `null` if it cannot be read. */
internal fun socialEvent(text: String): SyncPlaySocialEvent? {
    if (!text.startsWith(SOCIAL_PREFIX)) return null
    val event = runCatching {
        SOCIAL_JSON.decodeFromString(SyncPlaySocialEvent.serializer(), text.removePrefix(SOCIAL_PREFIX))
    }.getOrNull() ?: return null
    if (event.kind != SocialKind.Reaction) return event
    // (the heart is also written without its variation selector)
    fun plain(emoji: String) = emoji.replace("\uFE0F", "")
    val known = REACTIONS.firstOrNull { plain(it) == plain(event.emoji.orEmpty()) } ?: return null
    return event.copy(emoji = known)
}

/** What the plugin is sent; it adds the user itself. */
internal fun socialBody(groupId: String, kind: SocialKind, positionTicks: Long?, emoji: String?): JsonObject = buildJsonObject {
    put("groupId", groupId)
    put("kind", kind.name.lowercase())
    if (emoji != null) put("emoji", emoji)
    if (positionTicks != null) put("positionTicks", positionTicks)
}

/** Tells the group what was done here. Throws when the server has no plugin (404). */
suspend fun Client.sendSyncPlayEvent(groupId: String, kind: SocialKind, positionTicks: Long?, emoji: String? = null) {
    call("POST", "/Lantern/SyncPlay/Event", body = socialBody(groupId, kind, positionTicks, emoji).toString())
}

// ------------------------------------------------------------ clock

/** "2026-01-02T03:04:05.6789012Z" → milliseconds since 1970, `null` if it cannot be read. */
fun parseUtc(text: String): Long? =
    // (without a time zone: UTC all the same)
    listOf(text, "${text}Z").firstNotNullOfOrNull { runCatching { OffsetDateTime.parse(it).toInstant().toEpochMilli() }.getOrNull() }

fun formatUtc(ms: Long): String = Instant.ofEpochMilli(ms).toString()

/**
 * One measure of the server's clock. `offset`: its clock minus this device's; `delay`: time
 * spent on the network, both ways (the shorter, the more reliable the offset). In ms.
 */
data class ClockSample(val offset: Long, val delay: Long)

/** From the request's departure and the answer's arrival (this device's clock, in ms). */
fun clockSample(sent: Long, received: Long, server: UtcTime): ClockSample? {
    val arrived = parseUtc(server.requestReceptionTime) ?: return null
    val left = parseUtc(server.responseTransmissionTime) ?: return null
    return ClockSample(
        offset = ((arrived - sent) + (left - received)) / 2,
        delay = ((received - sent) - (left - arrived)).coerceAtLeast(0),
    )
}

// ------------------------------------------------------------ decisions

/**
 * When and where to apply a command of the group: once `delay` ms have passed (0: at once),
 * at `position` seconds.
 */
data class SyncPlan(val delay: Long, val position: Double?)

/**
 * Furthest moment a command may name, in ms. The server takes the slowest member into account:
 * a few seconds on a poor connection. Beyond, the clocks disagree.
 */
internal const val MAX_LEAD = 15_000L

/**
 * `now`: the server's clock, in ms. A playback that started a moment ago (late message) is
 * caught up with; a pause or a seek has one position, whatever the delay.
 */
fun syncPlan(command: SyncPlayCommand, now: Long): SyncPlan {
    val ahead = (parseUtc(command.at) ?: now) - now
    val position = command.positionTicks?.let { it / TICKS_PER_SEC }
    return SyncPlan(
        // (too far ahead: better now than never)
        delay = if (ahead in 0..MAX_LEAD) ahead else 0,
        position = if (command.command == SyncPlayAction.Unpause && ahead < 0) position?.minus(ahead / 1000.0) else position,
    )
}

/** Position of a group playing since `at` (server's clock, ms), in seconds. */
data class Timeline(val position: Double, val at: Long) {
    fun positionAt(now: Long): Double = position + (now - at).coerceAtLeast(0) / 1000.0
}

sealed interface Correction {
    /** Playback speed that brings the player back to its group without a jump (1: with it). */
    data class Speed(val value: Double) : Correction
    data object Seek : Correction
}

/** Drift left alone on a nearby server, in seconds. */
const val DEADBAND = 0.12

/**
 * Drift left alone when an exchange with the server takes `rtt` ms. The two ways may not take
 * the same time, which the clock's measure cannot see: it is wrong by up to half of `rtt`, and
 * a drift within that error is not to be corrected.
 */
fun deadband(rtt: Long): Double = (0.10 + rtt.coerceAtLeast(0) / 1000.0 * 0.5).coerceIn(DEADBAND, 0.35)

/**
 * What keeps the player with its group; `drift`: seconds it is behind (negative: ahead).
 * `speed`: the current one, so that a correction goes on until the drift is gone.
 * `deadband`: see the function; what ends a correction follows it.
 */
fun correction(drift: Double, speed: Double, deadband: Double = DEADBAND): Correction =
    if (abs(drift) > 2) Correction.Seek else Correction.Speed(catchUpSpeed(drift / (deadband / DEADBAND), speed))

/** `drift`: brought back to the scale of a nearby server. */
private fun catchUpSpeed(drift: Double, speed: Double): Double = when {
    abs(drift) > (if (speed != 1.0) 0.03 else DEADBAND) -> {
        // (5 % is not heard: the pitch is kept). In whole hundredths, and a correction under way
        // stays as it is for one hundredth more or less: each change of speed disturbs the sound.
        val wanted = (100 + (drift * 25).coerceIn(-5.0, 5.0).roundToInt()) / 100.0
        if (speed != 1.0 && abs(wanted - speed) < 0.015) speed else wanted
    }
    else -> 1.0
}

/** What the group is to be told about a wait for the network. */
enum class StallNews {
    /** The wait lasts: the group stops for this player. */
    Began,

    /** The wait the group was told of is over. */
    Ended,
}

/**
 * A network wait shorter than this does not stop the group: the player catches up. (longer
 * than the usual hiccups of a remote connection) In ms.
 */
internal const val STALL = 2_500L

/** Waits for the network, and whether the group was told of the current one. Times in ms. */
class Stall {
    private var since: Long? = null
    private var told = false

    fun reset() {
        since = null
        told = false
    }

    /** `waiting`: mpv waits for the network now. Short waits do not add up. */
    fun observe(waiting: Boolean, now: Long): StallNews? {
        if (!waiting) return (if (told) StallNews.Ended else null).also { reset() }
        val began = since ?: now.also { since = it }
        if (told || now - began < STALL) return null
        told = true
        return StallNews.Began
    }
}

/**
 * Tells a pause made out of the player's sight from the one a command of the group has just
 * caused: only the first is to be sent to the group, the second would come back forever.
 * Times in ms.
 */
class EchoGuard {
    private var expected = false

    /** The change was asked of mpv and is not seen yet: until then. */
    private var settling: Long? = null

    /** mpv has just been told to pause (or go on) for the group. */
    fun expect(paused: Boolean, now: Long) {
        expected = paused
        settling = now + 1500
    }

    /** What mpv does now; the new state if the group did not ask for it. */
    fun observe(paused: Boolean, now: Long): Boolean? {
        if (paused != expected && settling?.let { now < it } == true) return null
        settling = null
        if (paused == expected) return null
        expected = paused
        return paused
    }
}
