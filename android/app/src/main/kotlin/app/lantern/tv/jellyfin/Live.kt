// Server news: Jellyfin's WebSocket ("/socket") tells as soon as the library changes (new
// series, episodes) or the user's data does (watched marks, resume points, from this
// device or another one). The catalogue then catches up at once instead of at the next
// minute, which stays as a fallback while the connection is down.

package app.lantern.tv.jellyfin

import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.util.concurrent.TimeUnit

/** Messages that change what the catalogue shows. */
private val CHANGES = setOf("LibraryChanged", "UserDataChanged")

class Live(private val client: Client) {
    /** Counts the news of the server (read by the interface). */
    var changes by mutableIntStateOf(0)
        private set

    /** Connected: the news arrive (otherwise the catalogue is polled). */
    var connected by mutableStateOf(false)
        private set

    private val main = Handler(Looper.getMainLooper())
    private val socketHttp = http.newBuilder().readTimeout(0, TimeUnit.MILLISECONDS).build()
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
                    if (heldBefore) changes++
                    heldBefore = true
                    main.removeCallbacks(sendKeepAlive)
                    main.postDelayed(sendKeepAlive, keepAlive)
                }
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                val message = runCatching { Json.parseToJsonElement(text).jsonObject }.getOrNull() ?: return
                val kind = message["MessageType"]?.jsonPrimitive?.content
                if (app.lantern.tv.BuildConfig.DEBUG) android.util.Log.d("LanternLive", "message $kind")
                main.post {
                    if (socket !== webSocket) return@post
                    when (kind) {
                        in CHANGES -> changes++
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
