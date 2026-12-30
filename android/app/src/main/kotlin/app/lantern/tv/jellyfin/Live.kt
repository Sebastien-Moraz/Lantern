// Server news: Jellyfin's WebSocket ("/socket") tells as soon as the library changes (new
// series, episodes) or the user's data does (watched marks, resume points, from this
// device or another one). The catalogue then catches up at once instead of at the next
// minute, which stays as a fallback while the connection is down.
// It also brings the commands of another Jellyfin client (web, phone) that drives this one,
// and the ones of the SyncPlay group it is in.

package app.lantern.tv.jellyfin

import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.lantern.tv.tr
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.util.concurrent.TimeUnit

/** What another Jellyfin client asks this one to do. */
sealed interface RemoteCommand {
    data object PlayPause : RemoteCommand
    data object Pause : RemoteCommand
    data object Unpause : RemoteCommand
    data object Stop : RemoteCommand
    data object NextTrack : RemoteCommand
    data class Seek(val secs: Double) : RemoteCommand

    /** Plays the version `sourceId` of an item, with these tracks. What is not given is chosen here. */
    data class Play(
        val itemId: String,
        val startSecs: Double,
        val sourceId: String? = null,
        val tracks: AskedTracks = AskedTracks(),
    ) : RemoteCommand

    /** Playback speed, sent by another Lantern along with `Play`. */
    data class SetPlaybackRate(val rate: Double) : RemoteCommand

    /** Command for every player of the SyncPlay group. */
    data class SyncPlay(val command: SyncPlayCommand) : RemoteCommand

    /** News of the SyncPlay group. */
    data class SyncPlayUpdate(val update: SyncPlayGroupUpdate) : RemoteCommand

    /** The news arrive (again): what the group did meanwhile is unknown. */
    data object Connected : RemoteCommand
}

/** The command carried by a message of the server, `null` if it holds none that Lantern follows. */
internal fun remoteCommand(message: JsonObject): RemoteCommand? {
    val data = message["Data"] as? JsonObject ?: return null
    fun text(name: String) = (data[name] as? JsonPrimitive)?.contentOrNull
    fun secs(name: String) = text(name)?.toLongOrNull()?.let { (it / TICKS_PER_SEC).coerceAtLeast(0.0) }
    return when ((message["MessageType"] as? JsonPrimitive)?.contentOrNull) {
        "Playstate" -> when (text("Command")) {
            "PlayPause" -> RemoteCommand.PlayPause
            "Pause" -> RemoteCommand.Pause
            "Unpause" -> RemoteCommand.Unpause
            "Stop" -> RemoteCommand.Stop
            "NextTrack" -> RemoteCommand.NextTrack
            "Seek" -> secs("SeekPositionTicks")?.let { RemoteCommand.Seek(it) }
            else -> null
        }
        "Play" -> {
            // (no queue here: "PlayNext" and "PlayLast" are left out)
            if (text("PlayCommand") != "PlayNow") return null
            val ids = data["ItemIds"] as? JsonArray ?: return null
            // a list may be sent whole, with the place to start from
            val id = ids.getOrNull(text("StartIndex")?.toIntOrNull() ?: 0) ?: ids.firstOrNull()
            // (clients leave the position out to play from the beginning)
            (id as? JsonPrimitive)?.contentOrNull?.let {
                RemoteCommand.Play(
                    it,
                    secs("StartPositionTicks") ?: 0.0,
                    text("MediaSourceId")?.ifEmpty { null },
                    AskedTracks(text("AudioStreamIndex")?.toIntOrNull(), text("SubtitleStreamIndex")?.toIntOrNull()),
                )
            }
        }
        // (see `liveEvent` for the messages of the plugin)
        "GeneralCommand" -> {
            if (text("Name") != "SendString") return null
            val sent = ((data["Arguments"] as? JsonObject)?.get("String") as? JsonPrimitive)?.contentOrNull
            sent?.let { parseRate(it) }?.let { RemoteCommand.SetPlaybackRate(it) }
        }
        // (one this version does not know is left out)
        "SyncPlayCommand" -> runCatching { JSON.decodeFromJsonElement(SyncPlayCommand.serializer(), data) }
            .getOrNull()?.let { RemoteCommand.SyncPlay(it) }
        "SyncPlayGroupUpdate" -> runCatching { JSON.decodeFromJsonElement(SyncPlayGroupUpdate.serializer(), data) }
            .getOrNull()?.let { RemoteCommand.SyncPlayUpdate(it) }
        else -> null
    }
}

/** News for the app itself, not a command for the player. */
sealed interface LiveEvent {
    /** What a member of a SyncPlay group did, told by the `Lantern.Server` plugin. */
    data class SyncPlaySocial(val event: SyncPlaySocialEvent) : LiveEvent
}

/** The event carried by a message of the server; `null` for anything else, other texts ("SendString") included. */
internal fun liveEvent(message: JsonObject): LiveEvent? {
    fun JsonObject.text(name: String) = (this[name] as? JsonPrimitive)?.contentOrNull
    if (message.text("MessageType") != "GeneralCommand") return null
    val data = message["Data"] as? JsonObject ?: return null
    if (data.text("Name") != "SendString") return null
    val text = (data["Arguments"] as? JsonObject)?.text("String") ?: return null
    return socialEvent(text)?.let { LiveEvent.SyncPlaySocial(it) }
}

private val events = MutableSharedFlow<LiveEvent>(extraBufferCapacity = 32)

/** Events of the connection in use, emitted on the main thread. */
val liveEvents = events.asSharedFlow()

/**
 * Why a SyncPlay group cannot be entered: its news and commands only come through the WebSocket.
 * Away from home, a reverse proxy that does not pass it on is the usual cause: everything else
 * then works.
 */
internal fun socketNeeded(): String = tr(
    "SyncPlay a besoin d'une connexion WebSocket (/socket) au serveur Jellyfin, et elle n'est pas établie. " +
        "Réessaie dans un instant. Si le serveur est distant, vérifie que son reverse proxy transmet les WebSockets.",
    "SyncPlay needs a live WebSocket connection (/socket) to the Jellyfin server, and it is not established. " +
        "Try again in a moment. If the server is remote, check that its reverse proxy forwards WebSockets.",
)

/** `onCommand`: called on the main thread with the commands of other clients. */
class Live(private val client: Client, private val onCommand: (RemoteCommand) -> Unit) {
    /** Counts the news about the titles: added, removed, modified (read by the interface). */
    var libraryChanges by mutableIntStateOf(0)
        private set

    /** The same for the user's data (watched marks, resume points), except what was just changed from here. */
    var userDataChanges by mutableIntStateOf(0)
        private set

    val changes: Int get() = libraryChanges + userDataChanges

    /** Connected: the news arrive (otherwise the catalogue is polled). */
    var connected by mutableStateOf(false)
        private set

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val main = Handler(Looper.getMainLooper())
    private val socketHttp = http.newBuilder()
        .readTimeout(0, TimeUnit.MILLISECONDS)
        // (a connection lost without a word, the Wi-Fi gone or the box asleep, is noticed)
        .pingInterval(20, TimeUnit.SECONDS)
        .build()
    private var socket: WebSocket? = null
    private var running = false
    // (a connection held before: what changed since it was cut is unknown)
    private var heldBefore = false
    private var wait = 2_000L
    private var keepAlive = 30_000L

    private val sendKeepAlive = object : Runnable {
        override fun run() {
            socket?.send("""{"MessageType":"KeepAlive"}""")
            main.postDelayed(this, keepAlive)
        }
    }
    private val reconnect = Runnable { connect() }

    /** While the app is on screen. */
    fun start() {
        if (running || !client.session.loggedIn) return
        running = true
        heldBefore = false
        wait = 2_000L
        connect()
    }

    fun stop() {
        running = false
        main.removeCallbacks(reconnect)
        main.removeCallbacks(sendKeepAlive)
        socket?.close(1000, null)
        socket = null
        connected = false
    }

    private fun libraryChanged() {
        client.memory.forgetCatalogue()
        libraryChanges++
    }

    private fun connect() {
        if (!running) return
        val request = runCatching {
            Request.Builder().url(client.session.server.trimEnd('/') + "/socket").header("Authorization", client.authHeader()).build()
        }.getOrNull() ?: return
        val opened = System.currentTimeMillis()
        socket = socketHttp.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                main.post {
                    if (socket !== webSocket) return@post
                    connected = true
                    if (app.lantern.tv.BuildConfig.DEBUG) android.util.Log.d("LanternLive", "connected")
                    // the server now offers this session as a playback target (at each
                    // connection: it may have restarted)
                    scope.launch { runCatching { client.reportCapabilities() } }
                    if (heldBefore) libraryChanged()
                    heldBefore = true
                    onCommand(RemoteCommand.Connected)
                    main.removeCallbacks(sendKeepAlive)
                    main.postDelayed(sendKeepAlive, keepAlive)
                }
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val message = runCatching { Json.parseToJsonElement(text).jsonObject }.getOrNull() ?: return
                val kind = message["MessageType"]?.jsonPrimitive?.content
                if (app.lantern.tv.BuildConfig.DEBUG) android.util.Log.d("LanternLive", "message $kind")
                val command = remoteCommand(message)
                val event = liveEvent(message)
                main.post {
                    if (socket !== webSocket) return@post
                    command?.let(onCommand)
                    event?.let { events.tryEmit(it) }
                    when (kind) {
                        "LibraryChanged" -> libraryChanged()
                        "UserDataChanged" -> if (!client.memory.isEcho()) userDataChanges++
                        // the server drops the connection after `Data` seconds of silence
                        "ForceKeepAlive" -> {
                            val secs = runCatching { message["Data"]?.jsonPrimitive?.longOrNull }.getOrNull() ?: 60
                            keepAlive = (secs * 1000 / 2).coerceAtLeast(5_000)
                            main.removeCallbacks(sendKeepAlive)
                            main.postDelayed(sendKeepAlive, keepAlive)
                        }
                    }
                }
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                lost(webSocket, opened)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                lost(webSocket, opened)
            }
        })
    }

    /** Cut: tries again a little later (sooner after a connection that held a while). */
    private fun lost(webSocket: WebSocket, opened: Long) {
        main.post {
            if (socket !== webSocket) return@post
            socket = null
            connected = false
            main.removeCallbacks(sendKeepAlive)
            if (!running) return@post
            if (System.currentTimeMillis() - opened > 60_000) wait = 2_000L
            main.postDelayed(reconnect, wait)
            wait = (wait * 2).coerceAtMost(60_000L)
        }
    }
}
