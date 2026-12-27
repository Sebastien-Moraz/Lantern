// Application state: the Jellyfin session and the stack of screens.
package app.lantern.tv

import android.app.Application
import android.content.Context
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.JSON
import app.lantern.tv.jellyfin.PendingStop
import app.lantern.tv.jellyfin.QUALITIES
import app.lantern.tv.jellyfin.Quality
import app.lantern.tv.jellyfin.RemoteCommand
import app.lantern.tv.jellyfin.Session
import app.lantern.tv.jellyfin.randomId
import app.lantern.tv.jellyfin.sameAccount
import app.lantern.tv.jellyfin.withAccount
import app.lantern.tv.jellyfin.withoutAccount
import app.lantern.tv.player.Sound
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.launch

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

    /** Times the screen came back from under the player, kept alive meanwhile (see `Root`). */
    var returns by mutableIntStateOf(0)
}

class HomeScreen : Screen() {
    var data by mutableStateOf<HomeData?>(null)
    var error by mutableStateOf<String?>(null)
    /** The "Ouvrir Lantern sur" preference has been applied once for this session. */
    var startPageApplied = false
    val list = LazyListState()
    val rows = HashMap<String, LazyListState>()
}

class LibraryScreen(val library: Item) : Screen() {
    val items = mutableStateListOf<Item>()
    var total by mutableStateOf(-1)
    var loading by mutableStateOf(false)
    var error by mutableStateOf<String?>(null)
    val grid = LazyGridState()

    /** Blocks of posters loaded before the last change of the catalogue, each loaded again once on screen. */
    val stale = HashSet<Int>()
    var refreshing = false

    /** Sort and filters chosen in the toolbar. */
    var query by mutableStateOf(app.lantern.tv.jellyfin.LibraryQuery())

    /** Query of the posters loaded: they are loaded again from the start when `query` differs. */
    var loadedQuery: app.lantern.tv.jellyfin.LibraryQuery? = null

    /** Genres and years offered as filters (loaded with the first page). */
    var filters by mutableStateOf<app.lantern.tv.jellyfin.QueryFilters?>(null)

    /** The filters panel is open. */
    var filtersOpen by mutableStateOf(false)
}

class DetailScreen(val itemId: String) : Screen() {
    var item by mutableStateOf<Item?>(null)
    /** Version picked by hand (id of its `MediaSource`); `null`: the first one. */
    var sourceId by mutableStateOf<String?>(null)
    /** The favorite mark is on its way to the server. */
    var favoriting = false
    var error by mutableStateOf<String?>(null)
    var seasons by mutableStateOf<List<Item>>(emptyList())
    var season by mutableStateOf<String?>(null)
    /** A season was picked by hand: it no longer follows the next episode. */
    var seasonByHand = false
    /** The next reload keeps the season shown (an episode was marked from its options). */
    var holdSeason = false
    var episodes by mutableStateOf<List<Item>>(emptyList())
    var nextUp by mutableStateOf<Item?>(null)
    /** Titles close to this one (loaded once: the server does not always give the same). */
    var similar by mutableStateOf<List<Item>>(emptyList())
    /** Collections (sagas) holding the film. */
    var collections by mutableStateOf<List<Item>>(emptyList())
    /** The page (header, seasons, episodes), scrolled as the focus goes down. */
    val page = LazyListState()
}

class SearchScreen : Screen() {
    var term by mutableStateOf("")
    var results by mutableStateOf<List<Item>>(emptyList())
    var people by mutableStateOf<List<app.lantern.tv.jellyfin.Person>>(emptyList())

    /** Text the results are for: another one brings the page back to its top. */
    var searched = ""
    var searching by mutableStateOf(false)
    val grid = LazyGridState()
}

/** An actor or a director, with their films and series of the catalogue. */
class PersonScreen(val person: app.lantern.tv.jellyfin.Person) : Screen() {
    var items by mutableStateOf<List<Item>?>(null)
    var error by mutableStateOf<String?>(null)
    val grid = LazyGridState()
}

/** Choice of the account, among those signed in on this device. */
class AccountsScreen : Screen()

/** Signing in with one more account, the current one staying signed in. */
class AddAccountScreen : Screen()

class SettingsScreen : Screen() {
    val page = LazyListState()

    /** Answer to "Vérifier les mises à jour"; `null` until asked. */
    var update by mutableStateOf<UpdateCheck?>(null)
    var checkingUpdate by mutableStateOf(false)
        private set

    fun searchUpdate() {
        if (checkingUpdate) return
        checkingUpdate = true
        App.scope.launch {
            update = checkUpdate(BuildConfig.VERSION_NAME)
            checkingUpdate = false
        }
    }
}

/** Subtitles chosen at the start of a playback. */
enum class SubPref { Auto, Full, Off }

/** Page the app opens on. */
enum class StartPage { Home, LastLibrary }

/**
 * Playback settings (the "Réglages" page), kept between launches. A track chosen by hand
 * in a series still wins for its next episodes.
 */
@kotlinx.serialization.Serializable
data class Prefs(
    /** Audio language tried first. */
    val audio: app.lantern.tv.jellyfin.Lang = app.lantern.tv.jellyfin.Lang.French,
    val subtitles: SubPref = SubPref.Auto,
    /** Starts where the user stopped; otherwise from the beginning. */
    val resume: Boolean = true,
    /** Skips intros and recaps without asking. */
    val autoSkip: Boolean = false,
    /** Goes on with the next episode at the end of one. */
    val autoNext: Boolean = true,
    /** Seconds before the player's controls hide. */
    val hideAfter: Int = 5,
    /** Accent of the interface, RGB (see `ACCENTS`). */
    val accent: Int = 0x3FD0F2,
    /** Speed each playback starts at. */
    val speed: Double = 1.0,
    /** Shows the statistics panel when a playback starts. */
    val statsAtLaunch: Boolean = false,
    val startPage: StartPage = StartPage.Home,
    /** Last library opened (for `StartPage.LastLibrary`). */
    val lastLibraryId: String? = null,
)

/**
 * `start`: position in seconds; `null` resumes where the user stopped (if the settings say so).
 * `sourceId`: version to play (see `Item.source`).
 */
class PlayerScreen(val itemId: String, val start: Double?, val sourceId: String? = null) : Screen()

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
    var quality by mutableStateOf<Quality?>(null)
        private set

    /** Tracks chosen by hand in a series (its id): applied to its next episodes, until the app closes. */
    var carry: Pair<String, app.lantern.tv.jellyfin.Carry>? = null

    /** Sound setting of the player, kept between launches. */
    var sound by mutableStateOf(Sound())
        private set

    var prefs by mutableStateOf(Prefs())
        private set

    fun choosePrefs(p: Prefs) {
        prefs = p
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
            .putString("prefs", JSON.encodeToString(Prefs.serializer(), p)).apply()
    }

    /** A library was opened: the app can open on it next time. */
    fun rememberLibrary(id: String) {
        if (id != prefs.lastLibraryId) choosePrefs(prefs.copy(lastLibraryId = id))
    }

    /** Back to the default settings (quality, sound, playback); the last library is kept. */
    fun resetPrefs() {
        choosePrefs(Prefs(lastLibraryId = prefs.lastLibraryId))
        chooseQuality(null)
        chooseSound(Sound())
    }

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
    fun keepPendingStop(owner: Session, r: app.lantern.tv.jellyfin.PlaybackReport) {
        val pending = PendingStop(owner.server, owner.userId, r)
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
            .putString("pendingStop", JSON.encodeToString(PendingStop.serializer(), pending)).apply()
    }

    suspend fun flushPendingStop() {
        val prefs = context.getSharedPreferences("session", Context.MODE_PRIVATE)
        val text = prefs.getString("pendingStop", null) ?: return
        val pending = runCatching { JSON.decodeFromString(PendingStop.serializer(), text) }.getOrNull()
        // sent as the account that was watching, which may not be the one in use now
        val owner = pending?.let { p -> accounts.firstOrNull { it.server == p.server && it.userId == p.userId } }
        if (owner == null || runCatching { Client(owner).reportStopped(pending.report) }.isSuccess) {
            prefs.edit().remove("pendingStop").apply()
        }
    }

    /** Accounts signed in on this device, the one in use among them. */
    var accounts by mutableStateOf<List<Session>>(emptyList())
        private set

    /** Screens, the last one being shown. Empty when signed out. */
    val stack = mutableStateListOf<Screen>()

    /** The user's libraries, shown in the side navigation (loaded with the home page). */
    var views by mutableStateOf<List<Item>>(emptyList())

    /**
     * Goes to a page of the side navigation (home, search, a library): it takes the place
     * of the pages opened so far, above the home page. Back then returns to the home page.
     */
    fun navigate(screen: Screen) {
        val home = stack.firstOrNull() as? HomeScreen
        if (home == null) {
            open(screen)
            return
        }
        while (stack.size > 1) stack.removeAt(stack.lastIndex)
        if (screen !is HomeScreen) stack += screen
    }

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
        this.prefs = prefs.getString("prefs", null)
            ?.let { runCatching { JSON.decodeFromString(Prefs.serializer(), it) }.getOrNull() }
            ?: Prefs()
        accounts = prefs.getString("accounts", null)
            ?.let { runCatching { JSON.decodeFromString(ACCOUNTS, it) }.getOrNull() }
            .orEmpty()
        useClient(Client(session))
    }

    private val ACCOUNTS = kotlinx.serialization.builtins.ListSerializer(Session.serializer())

    /** Remembers the session (even signed out: keeps the server and the device id). */
    fun useClient(c: Client) {
        val changed = client.session.loggedIn && !client.session.sameAccount(c.session)
        client = c
        views = emptyList()
        carry = null
        save(c.session)
        // (the home page of the new account fills the TV's row again)
        if (changed) scope.launch { WatchNext.clear(context) }
        stack.clear()
        if (c.session.loggedIn) {
            stack += HomeScreen()
        }
    }

    private fun save(session: Session) {
        accounts = accounts.withAccount(session)
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
            .putString("session", JSON.encodeToString(Session.serializer(), session))
            .putString("accounts", JSON.encodeToString(ACCOUNTS, accounts)).apply()
    }

    /** The avatar may have been changed, added or removed since the sign-in. */
    suspend fun refreshAvatar() {
        val c = client
        if (!c.session.loggedIn) return
        val user = runCatching { c.currentUser() }.getOrNull() ?: return
        if (client !== c || user.primaryImageTag == c.session.primaryImageTag) return
        client = Client(c.session.copy(primaryImageTag = user.primaryImageTag))
        save(client.session)
    }

    /** Shows what is in progress on the TV's own home screen. */
    fun showOnTv(resume: List<Item>, nextUp: List<Item>) {
        val c = client
        scope.launch { WatchNext.update(context, c, resume, nextUp) }
    }

    /** The same, asking the server first (the app is leaving the screen). */
    fun refreshOnTv() {
        val c = client
        scope.launch {
            delay(1500) // (the position of the playback just paused reaches the server first)
            WatchNext.refresh(context, c)
        }
    }

    private val remote = MutableSharedFlow<RemoteCommand>(extraBufferCapacity = 16)

    /** Commands of another Jellyfin client for the playback on screen (followed by `Player`). */
    val remoteCommands = remote.asSharedFlow()

    /** A command of another Jellyfin client; without a playback, only `Play` does something. */
    fun onRemote(command: RemoteCommand) {
        if (command is RemoteCommand.Play) playFromTv(command.itemId, command.startSecs) else remote.tryEmit(command)
    }

    /**
     * Plays a title chosen on the TV's home screen or from another Jellyfin client, in place
     * of what was playing. `startSecs`: see `PlayerScreen.start`.
     */
    fun playFromTv(itemId: String, startSecs: Double? = null) {
        if (!client.session.loggedIn) return
        while (stack.lastOrNull() is PlayerScreen) stack.removeAt(stack.lastIndex)
        open(PlayerScreen(itemId, startSecs))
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
        accounts = accounts.withoutAccount(client.session)
        useClient(Client(client.session.copy(token = "", userId = "", userName = "", primaryImageTag = null)))
    }
}
