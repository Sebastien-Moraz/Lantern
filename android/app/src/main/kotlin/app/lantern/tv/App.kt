// Application state: the Jellyfin session and the stack of screens.
package app.lantern.tv

import android.app.Application
import android.content.Context
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.JSON
import app.lantern.tv.jellyfin.QUALITIES
import app.lantern.tv.jellyfin.Quality
import app.lantern.tv.jellyfin.Session
import app.lantern.tv.jellyfin.randomId
import app.lantern.tv.player.Sound
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob

class LanternApp : Application() {
    override fun onCreate() {
        super.onCreate()
        App.init(this)
    }
}

/** A screen of the app, with what it keeps while another screen is shown above it. */
sealed class Screen {
    /** Card that had the focus, given back when the screen is shown again. */
    var focusKey: String? = null

    /** The screen is shown again and `focusKey` has not got the focus back yet. */
    var restoring = false
}

class HomeScreen : Screen() {
    var data by mutableStateOf<HomeData?>(null)
    var error by mutableStateOf<String?>(null)
    val list = LazyListState()
    val rows = HashMap<String, LazyListState>()
}

class LibraryScreen(val library: Item) : Screen() {
    val items = mutableStateListOf<Item>()
    var total by mutableStateOf(-1)
    var loading by mutableStateOf(false)
    var error by mutableStateOf<String?>(null)
    val grid = LazyGridState()
}

class DetailScreen(val itemId: String) : Screen() {
    var item by mutableStateOf<Item?>(null)
    var error by mutableStateOf<String?>(null)
    var seasons by mutableStateOf<List<Item>>(emptyList())
    var season by mutableStateOf<String?>(null)
    /** A season was picked by hand: it no longer follows the next episode. */
    var seasonByHand = false
    var episodes by mutableStateOf<List<Item>>(emptyList())
    var nextUp by mutableStateOf<Item?>(null)
    val episodeRow = LazyListState()
}

class SearchScreen : Screen() {
    var term by mutableStateOf("")
    var results by mutableStateOf<List<Item>>(emptyList())
    var searching by mutableStateOf(false)
    val grid = LazyGridState()
}

/** `start`: position in seconds; `null` resumes where the user stopped. */
class PlayerScreen(val itemId: String, val start: Double?) : Screen()

/** Rows of the home page. */
class HomeRow(val key: String, val title: String, val items: List<Item>, val landscape: Boolean)
class HomeData(val views: List<Item>, val rows: List<HomeRow>)

object App {
    private lateinit var context: Context

    /** Outlives the screens: final playback reports are sent from here. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    var client by mutableStateOf(Client(Session()))
        private set

    /** Quality chosen in the player, kept between launches. `null`: the original file. */
    var quality: Quality? = null
        private set

    /** Tracks chosen by hand in a series (its id): applied to its next episodes, until the app closes. */
    var carry: Pair<String, app.lantern.tv.jellyfin.Carry>? = null

    /** Sound setting of the player, kept between launches. */
    var sound by mutableStateOf(Sound())
        private set

    fun chooseSound(s: Sound) {
        sound = s
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit().putString("sound", s.encode()).apply()
    }

    fun chooseQuality(q: Quality?) {
        quality = q
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
            .putString("quality", q?.let { "${it.width}x${it.height}@${it.bitrate}" }.orEmpty()).apply()
    }

    /**
     * End of a playback the server did not receive (network down at that moment): kept
     * and sent again with the next catalogue load, so that the watched mark and the
     * resume point are not lost.
     */
    fun keepPendingStop(r: app.lantern.tv.jellyfin.PlaybackReport) {
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
            .putString("pendingStop", JSON.encodeToString(app.lantern.tv.jellyfin.PlaybackReport.serializer(), r)).apply()
    }

    suspend fun flushPendingStop() {
        val prefs = context.getSharedPreferences("session", Context.MODE_PRIVATE)
        val text = prefs.getString("pendingStop", null) ?: return
        val r = runCatching { JSON.decodeFromString(app.lantern.tv.jellyfin.PlaybackReport.serializer(), text) }.getOrNull()
        if (r == null || runCatching { client.reportStopped(r) }.isSuccess) prefs.edit().remove("pendingStop").apply()
    }

    /** Screens, the last one being shown. Empty when signed out. */
    val stack = mutableStateListOf<Screen>()

    fun init(context: Context) {
        this.context = context.applicationContext
        val prefs = this.context.getSharedPreferences("session", Context.MODE_PRIVATE)
        var session = prefs.getString("session", null)
            ?.let { runCatching { JSON.decodeFromString<Session>(it) }.getOrNull() }
            ?: Session()
        if (session.deviceId.isEmpty()) {
            session = session.copy(deviceId = randomId())
        }
        quality = prefs.getString("quality", null)?.let { text ->
            QUALITIES.firstOrNull { "${it.width}x${it.height}@${it.bitrate}" == text }
        }
        sound = Sound.decode(prefs.getString("sound", null))
        useClient(Client(session))
    }

    /** Remembers the session (even signed out: keeps the server and the device id). */
    fun useClient(c: Client) {
        client = c
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
            .putString("session", JSON.encodeToString(Session.serializer(), c.session)).apply()
        stack.clear()
        if (c.session.loggedIn) {
            stack += HomeScreen()
        }
    }

    fun open(screen: Screen) {
        stack += screen
    }

    /** Back to the previous screen; `false` on the first one (the app closes). */
    fun back(): Boolean {
        if (stack.size <= 1) return false
        stack.removeAt(stack.lastIndex)
        return true
    }

    /** The session is no longer valid, or the user signs out: back to the sign-in page. */
    fun signOut() {
        useClient(Client(client.session.copy(token = "", userId = "", userName = "")))
    }
}
