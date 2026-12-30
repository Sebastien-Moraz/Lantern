// The SyncPlay group joined, for the whole app: its members, the requests sent about it (in
// their order), the server's clock, and the title it plays. The player on screen follows it
// with `GroupPlayer`.
package app.lantern.tv

import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.ClockSample
import app.lantern.tv.jellyfin.JSON
import app.lantern.tv.jellyfin.LiveEvent
import app.lantern.tv.jellyfin.REACTIONS
import app.lantern.tv.jellyfin.SocialKind
import app.lantern.tv.jellyfin.SyncPlayAction
import app.lantern.tv.jellyfin.SyncPlayCommand
import app.lantern.tv.jellyfin.SyncPlayGroup
import app.lantern.tv.jellyfin.SyncPlayGroupUpdate
import app.lantern.tv.jellyfin.SyncPlayQueue
import app.lantern.tv.jellyfin.SyncPlayRequest
import app.lantern.tv.jellyfin.SyncPlaySocialEvent
import app.lantern.tv.jellyfin.SyncPlayUpdateType
import app.lantern.tv.jellyfin.TICKS_PER_SEC
import app.lantern.tv.jellyfin.clockSample
import app.lantern.tv.jellyfin.liveEvents
import app.lantern.tv.jellyfin.sameId
import app.lantern.tv.jellyfin.sendSyncPlayEvent
import app.lantern.tv.jellyfin.toTicks
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import java.util.Locale
import kotlin.math.abs

/** What the group tells the player that follows it. */
sealed interface GroupEvent {
    class Command(val command: SyncPlayCommand) : GroupEvent

    /** The server waits for this player on the title it already plays. */
    data object Recheck : GroupEvent
}

// ------------------------------------------------------------ what the group is doing

/** How long a toast or a reaction stays, in ms. */
internal const val SOCIAL_SHOWN = 3_000L

/** A command of the group and the event naming its author belong together within this, in ms. */
private const val SOCIAL_MATCH = 1_500L

/** Least time between two reactions sent from here, in ms. */
private const val REACTION_EVERY = 1_000L

/** One's own reaction coming back from the plugin is not shown twice, in ms. */
private const val REACTION_ECHO = 5_000L

private const val MAX_REACTIONS = 5

enum class ToastKind { Joined, Left, Waiting, Pause, Unpause, Seek }

/** News of the group over the video. `who`: `null` when the server does not tell. `until`: see `GroupSocial`. */
data class GroupToast(val kind: ToastKind, val who: String?, val positionTicks: Long?, val until: Long) {
    /** (in the language of the moment: see `tr`) */
    val text: String
        get() = when (kind) {
            ToastKind.Joined -> tr("$who a rejoint le groupe", "$who joined the group")
            ToastKind.Left -> tr("$who a quitté le groupe", "$who left the group")
            ToastKind.Waiting -> tr("En attente du groupe…", "Waiting for the group…")
            ToastKind.Pause -> if (who != null) tr("$who a mis en pause", "$who paused") else tr("Pause du groupe", "Group paused")
            ToastKind.Unpause -> if (who != null) tr("$who a repris", "$who resumed") else tr("Reprise", "Resumed")
            ToastKind.Seek -> (who ?: tr("Saut", "Jump")) + (positionTicks?.let { " → " + clockTime(it) } ?: "")
        }
}

/** "01:12:30". */
private fun clockTime(ticks: Long): String {
    val s = (ticks / TICKS_PER_SEC).toLong().coerceAtLeast(0)
    return String.format(Locale.ROOT, "%02d:%02d:%02d", s / 3600, s / 60 % 60, s % 60)
}

data class FloatingReaction(val id: Long, val emoji: String, val who: String, val until: Long)

/**
 * Toasts and reactions of the group. The server's commands do not say who asked; the
 * plugin's events do, and may come just before or just after: both orders are put together.
 * `now`: any clock in ms, always the same one.
 */
class GroupSocial {
    var toast by mutableStateOf<GroupToast?>(null)
        private set
    var reactions by mutableStateOf<List<FloatingReaction>>(emptyList())
        private set

    private class Command(val kind: ToastKind, val at: String, val positionTicks: Long?, val time: Long)
    private class Claim(val kind: ToastKind, val who: String, val positionTicks: Long?, val time: Long)

    /** The last command of the group. */
    private var last: Command? = null

    /** Events whose command has not come yet. */
    private val claims = mutableListOf<Claim>()

    /** Own reactions the plugin may send back: emoji, and when. */
    private val sent = mutableListOf<Pair<String, Long>>()
    private var reactedAt: Long? = null
    private var ids = 0L

    private fun show(kind: ToastKind, who: String?, positionTicks: Long?, now: Long) {
        toast = GroupToast(kind, who, positionTicks, now + SOCIAL_SHOWN)
    }

    private fun shown(now: Long) = toast?.takeIf { it.until > now }

    fun joined(who: String, now: Long) = show(ToastKind.Joined, who, null, now)

    fun left(who: String, now: Long) = show(ToastKind.Left, who, null, now)

    /** Somebody is loading. What a member has just done, or a jump (which makes everyone load), says more. */
    fun waiting(now: Long) {
        val current = shown(now)
        if (current == null || (current.who == null && current.kind != ToastKind.Seek)) show(ToastKind.Waiting, null, null, now)
    }

    /** `starts`: it only starts the video, which nobody "resumed" (unless somebody did). */
    fun command(c: SyncPlayCommand, now: Long, starts: Boolean = false) {
        val kind = when (c.command) {
            SyncPlayAction.Pause -> ToastKind.Pause
            SyncPlayAction.Unpause -> ToastKind.Unpause
            SyncPlayAction.Seek -> ToastKind.Seek
            SyncPlayAction.Stop -> return
        }
        // (the server repeats the state of the group to a player that was late)
        if (last?.let { it.kind == kind && it.at == c.at && it.positionTicks == c.positionTicks } == true) return
        last = Command(kind, c.at, c.positionTicks, now)
        claims.removeAll { now - it.time > SOCIAL_MATCH }
        val claim = claims.lastOrNull { it.kind == kind && samePlace(kind, it.positionTicks, c.positionTicks) }
        if (claim != null) claims.remove(claim)
        if (claim == null && starts) return
        // (after a jump, the server itself starts or pauses everyone again)
        if (claim == null && kind != ToastKind.Seek && shown(now)?.kind == ToastKind.Seek) return
        show(kind, claim?.who, c.positionTicks, now)
    }

    /** `who` did this, says the plugin (or this player, about itself). */
    fun acted(kind: SocialKind, who: String, positionTicks: Long?, now: Long) {
        val asked = when (kind) {
            SocialKind.Pause -> ToastKind.Pause
            SocialKind.Unpause -> ToastKind.Unpause
            SocialKind.Seek -> ToastKind.Seek
            SocialKind.Reaction -> return
        }
        if (who.isBlank()) return
        val done = last?.takeIf { it.kind == asked && now - it.time <= SOCIAL_MATCH && samePlace(asked, it.positionTicks, positionTicks) }
        if (done == null) {
            claims.removeAll { now - it.time > SOCIAL_MATCH || (it.kind == asked && it.who == who) }
            claims += Claim(asked, who, positionTicks, now)
            return
        }
        // (already named: one's own event, back from the plugin)
        if (toast?.let { it.kind == asked && it.who == who } == true) return
        show(asked, who, done.positionTicks ?: positionTicks, now)
    }

    private fun samePlace(kind: ToastKind, a: Long?, b: Long?) =
        kind != ToastKind.Seek || a == null || b == null || abs(a - b) < 2 * TICKS_PER_SEC

    /** A reaction made here; `false`: too soon after the last one, or unknown. */
    fun react(emoji: String, who: String, now: Long): Boolean {
        if (emoji !in REACTIONS || reactedAt?.let { now - it < REACTION_EVERY } == true) return false
        reactedAt = now
        sent += emoji to now
        float(emoji, who, now)
        return true
    }

    /** A reaction of the group; `mine`: from this account, maybe the one just made here. */
    fun reaction(emoji: String, who: String, mine: Boolean, now: Long) {
        sent.removeAll { now - it.second > REACTION_ECHO }
        val echo = if (mine) sent.indexOfFirst { it.first == emoji } else -1
        if (echo >= 0) sent.removeAt(echo) else float(emoji, who, now)
    }

    private fun float(emoji: String, who: String, now: Long) {
        reactions = (reactions + FloatingReaction(++ids, emoji, who, now + SOCIAL_SHOWN)).takeLast(MAX_REACTIONS)
    }

    /** When something is next to go away. */
    val nextEnd: Long? get() = (reactions.map { it.until } + listOfNotNull(toast?.until)).minOrNull()

    fun expire(now: Long) {
        if (toast?.let { it.until <= now } == true) toast = null
        if (reactions.any { it.until <= now }) reactions = reactions.filter { it.until > now }
    }
}

/** Time given to the server to launch a title asked for the group (a remote one may be slow), in ms. */
internal const val LAUNCH_TIMEOUT = 30_000L

/** Used on the main thread only. */
class SyncPlay(private val client: Client, group: SyncPlayGroup, private val scope: CoroutineScope) {
    var group by mutableStateOf(group)
        private set

    /** Entry of the group's queue this player plays; `null`: it does not follow the group. */
    var entry by mutableStateOf<String?>(null)
        private set

    /**
     * The title playing was launched from here: this player goes on with the next episode
     * and skips the intros, otherwise every player of the group would ask for it.
     */
    var leader = false
        private set

    val events = MutableSharedFlow<GroupEvent>(extraBufferCapacity = 32)

    /** Toasts and reactions, shown over the video. */
    val social = GroupSocial()

    private val listening = scope.launch {
        liveEvents.collect { if (it is LiveEvent.SyncPlaySocial) onSocial(it.event) }
    }

    private var expiry: Job? = null

    private class Launch(val itemId: String, val sourceId: String?)

    /** Title asked for the group from here, not started yet. */
    private var launch: Launch? = null

    /** The server was told not to wait for this player. */
    private var ignored = false

    private val requests = Channel<SyncPlayRequest>(Channel.UNLIMITED)

    /**
     * From the time since the device started, which never jumps (the wall clock does, when the
     * TV gets the time from the network) to the server's clock. Until it is measured, the
     * device's own clock has to do.
     */
    private var clockOffset = System.currentTimeMillis() - SystemClock.elapsedRealtime()

    /** The server's clock, in ms since 1970. */
    val now: Long get() = SystemClock.elapsedRealtime() + clockOffset

    /** Travel time to the server and back, in ms (0: not measured yet). */
    var rtt = 0L
        private set

    /** The title asked for from here is on its way to the group. */
    val launching: Boolean get() = launch != null

    init {
        scope.launch {
            for (request in requests) {
                runCatching { client.syncPlay(request) }.onFailure {
                    if (request is SyncPlayRequest.SetNewQueue) launch = null
                    // (left: whether the server heard of it no longer matters)
                    if (App.sync === this@SyncPlay) App.say(tr("SyncPlay : ${it.message}", "SyncPlay: ${it.message}"))
                }
            }
        }
    }

    private val clock = scope.launch {
        // several measures in a row at first, then now and then
        val samples = ArrayDeque<ClockSample>()
        while (true) {
            val sent = SystemClock.elapsedRealtime()
            val sample = runCatching { withTimeout(CLOCK_TIMEOUT) { client.utcTime() } }.getOrNull()
                ?.let { clockSample(sent, SystemClock.elapsedRealtime(), it) }
            if (sample == null) {
                delay(5_000)
                continue
            }
            if (samples.size == SAMPLES) samples.removeFirst()
            samples += sample
            val best = samples.minBy { it.delay }
            clockOffset = best.offset
            rtt = best.delay
            if (samples.size == SAMPLES) {
                // (how far ahead the server gives its commands depends on it)
                // Not in the queue of the commands: a slow answer would hold them back.
                runCatching { withTimeout(CLOCK_TIMEOUT) { client.syncPlay(SyncPlayRequest.Ping(best.delay / 2)) } }
                delay(60_000)
            } else {
                delay(50)
            }
        }
    }

    fun ask(request: SyncPlayRequest) {
        requests.trySend(request)
    }

    /** Changes the toasts and reactions, and has them go away in time. */
    private fun <T> social(change: GroupSocial.(now: Long) -> T): T {
        val result = social.change(SystemClock.elapsedRealtime())
        expiry?.cancel()
        expiry = scope.launch {
            while (true) {
                val end = social.nextEnd ?: break
                delay((end - SystemClock.elapsedRealtime()).coerceAtLeast(1))
                social.expire(SystemClock.elapsedRealtime())
            }
        }
        return result
    }

    private fun onSocial(event: SyncPlaySocialEvent) {
        if (!sameId(event.groupId, group.groupId)) return
        social { now ->
            val emoji = event.emoji
            if (event.kind != SocialKind.Reaction) acted(event.kind, event.userName, event.positionTicks, now)
            else if (emoji != null) reaction(emoji, event.userName, sameId(event.userId, client.session.userId), now)
        }
    }

    /** A command of the group is being done here; `first`: since the file was opened. */
    fun announce(command: SyncPlayCommand, first: Boolean) =
        social { now -> command(command, now, starts = first && command.command == SyncPlayAction.Unpause) }

    /** The user has just done this: named here at once, and told to the group. */
    fun tell(kind: SocialKind, positionTicks: Long) {
        social { now -> acted(kind, client.session.userName, positionTicks, now) }
        send(kind, positionTicks, null)
    }

    fun react(emoji: String, positionTicks: Long) {
        if (social { now -> react(emoji, client.session.userName, now) }) send(SocialKind.Reaction, positionTicks, emoji)
    }

    private fun send(kind: SocialKind, positionTicks: Long, emoji: String?) {
        val id = group.groupId
        // (most servers do not have the plugin: a refusal means nothing)
        scope.launch { runCatching { client.sendSyncPlayEvent(id, kind, positionTicks, emoji) } }
    }

    /** Leaves the group; `tell`: the server does not know yet. */
    fun close(tell: Boolean) {
        if (tell) ask(SyncPlayRequest.Leave)
        entry = null
        clock.cancel()
        listening.cancel()
        // (what is waiting is still sent)
        requests.close()
    }

    /** Plays a title for the whole group; the server answers with the queue to play. */
    fun launch(itemId: String, start: Double?, sourceId: String?) {
        val asked = Launch(itemId, sourceId)
        launch = asked
        App.say(tr("Lancement pour le groupe…", "Starting for the group…"))
        scope.launch {
            val from = start ?: if (!App.prefs.resume) 0.0 else runCatching { client.playerItem(itemId).resumeSecs }.getOrDefault(0.0)
            if (launch !== asked || App.sync !== this@SyncPlay) return@launch
            ask(SyncPlayRequest.SetNewQueue(itemId, toTicks(from)))
            delay(LAUNCH_TIMEOUT)
            if (launch === asked && App.sync === this@SyncPlay) {
                launch = null
                App.say(tr("Le groupe n'a pas pu lancer cette vidéo", "The group could not start this video"))
            }
        }
    }

    /** This player no longer plays the group's title. */
    fun unfollow() {
        entry = null
    }

    /** The title could not be played here: the others go on without this player. */
    fun lost() {
        if (entry == null) return
        entry = null
        ignored = true
        ask(SyncPlayRequest.SetIgnoreWait(true))
    }

    /** News of this group (joining and leaving it are handled by `App`). */
    fun update(u: SyncPlayGroupUpdate) {
        val user = (u.data as? JsonPrimitive)?.contentOrNull.orEmpty()
        // (over the video, a discreet toast instead of the message of the other pages)
        val watching = App.stack.lastOrNull() is PlayerScreen
        when (u.type) {
            SyncPlayUpdateType.UserJoined -> {
                group = group.copy(participants = (group.participants + user).distinct())
                if (watching) social { now -> joined(user, now) } else App.say(tr("$user a rejoint le groupe", "$user joined the group"))
            }
            SyncPlayUpdateType.UserLeft -> {
                group = group.copy(participants = group.participants - user)
                if (watching) social { now -> left(user, now) } else App.say(tr("$user a quitté le groupe", "$user left the group"))
            }
            SyncPlayUpdateType.StateUpdate ->
                ((u.data as? JsonObject)?.get("State") as? JsonPrimitive)?.contentOrNull?.let { state ->
                    val before = group.state
                    group = group.copy(state = state)
                    if (watching && state == "Waiting" && before != state) social { now -> waiting(now) }
                }
            SyncPlayUpdateType.PlayQueue -> u.data?.let { data ->
                runCatching { JSON.decodeFromJsonElement(SyncPlayQueue.serializer(), data) }.getOrNull()?.let { play(it) }
            }
            else -> {}
        }
    }

    /** The same group, joined again after a cut. */
    fun refresh(group: SyncPlayGroup) {
        this.group = group
    }

    private fun play(queue: SyncPlayQueue) {
        val current = queue.current ?: return
        if (!queue.restarts) return
        if (entry?.let { sameId(it, current.playlistItemId) } == true) {
            events.tryEmit(GroupEvent.Recheck)
            return
        }
        val mine = launch?.takeIf { sameId(it.itemId, current.itemId) }
        launch = null
        leader = mine != null
        entry = current.playlistItemId
        if (ignored) {
            ignored = false
            ask(SyncPlayRequest.SetIgnoreWait(false))
        }
        App.openForGroup(
            PlayerScreen(current.itemId, queue.startPositionTicks / TICKS_PER_SEC, mine?.sourceId, entry = current.playlistItemId),
        )
    }

    private companion object {
        const val SAMPLES = 4

        /** For the measures of the clock, in ms. */
        const val CLOCK_TIMEOUT = 6_000L
    }
}
