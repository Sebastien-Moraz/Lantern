// Application state: the Jellyfin session and the stack of screens.
package app.lantern.tv

import android.app.Application
import android.content.Context
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.memory.MemoryCache
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.focus.FocusRequester
import app.lantern.tv.jellyfin.AesGcmTokenCipher
import app.lantern.tv.jellyfin.AskedTracks
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.JSON
import app.lantern.tv.jellyfin.JellyfinException
import app.lantern.tv.jellyfin.Live
import app.lantern.tv.jellyfin.PendingStop
import app.lantern.tv.jellyfin.QUALITIES
import app.lantern.tv.jellyfin.Quality
import app.lantern.tv.jellyfin.Quote
import app.lantern.tv.jellyfin.RemoteCommand
import app.lantern.tv.jellyfin.Session
import app.lantern.tv.jellyfin.SessionStore
import app.lantern.tv.jellyfin.keystoreKey
import app.lantern.tv.jellyfin.SyncPlayGroup
import app.lantern.tv.jellyfin.SyncPlayGroupUpdate
import app.lantern.tv.jellyfin.SyncPlayRequest
import app.lantern.tv.jellyfin.SyncPlayUpdateType
import app.lantern.tv.jellyfin.outdated
import app.lantern.tv.jellyfin.randomId
import app.lantern.tv.jellyfin.sameId
import app.lantern.tv.jellyfin.sameAccount
import app.lantern.tv.jellyfin.withAccount
import app.lantern.tv.jellyfin.withPending
import app.lantern.tv.jellyfin.withoutAccount
import app.lantern.tv.player.Sound
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.File
import java.util.UUID

/** Share of the memory allowed to the app that the images kept in memory may take. */
private const val IMAGE_MEMORY = 0.18

class LanternApp : Application(), SingletonImageLoader.Factory {
    override fun onCreate() {
        super.onCreate()
        App.init(this)
    }

    /** (the images keep all their colours: with fewer, the dark gradients show bands) */
    override fun newImageLoader(context: Context): ImageLoader = ImageLoader.Builder(context)
        .memoryCache { MemoryCache.Builder().maxSizePercent(context, IMAGE_MEMORY).build() }
        .build()
}

/**
 * A video is about to open: the images no page shows any more are let go, to leave the memory of
 * a 32-bit app to mpv. (Those of the page kept under the player stay with it.)
 */
fun freeImages(context: Context) {
    SingletonImageLoader.get(context).memoryCache?.trimToSize(0)
}

/** A screen of the app, with what it keeps while another screen is shown above it. */
sealed class Screen {
    /** Card that had the focus, given back when the screen is shown again. */
    var focusKey: String? = null

    /** The screen is shown again and `focusKey` has not got the focus back yet. */
    var restoring = false

    /** `catalogueVersion` its content dates from: shown again, it only loads what changed since. */
    var loadedVersion = -1

    /** Times the screen came back from under the player, kept alive meanwhile (see `Root`). */
    var returns by mutableIntStateOf(0)

    /** Controls laid out, by key (see `screenFocus`): the way to give them the focus. */
    val controls = HashMap<String, FocusRequester>()

    /** Last card focused in each row, where the focus comes back to. */
    val lastInRow = HashMap<String, String>()
}

class HomeScreen : Screen() {
    var data by mutableStateOf<HomeData?>(null)
    var error by mutableStateOf<String?>(null)
    /** The "Ouvrir Lantern sur" preference has been applied once for this session. */
    var startPageApplied = false
    /** Card described in the upper part of the page, still there when the page is shown again. */
    var described by mutableStateOf<Pair<Item, HomeRow>?>(null)
    val list = LazyListState()
    val rows = HashMap<String, LazyListState>()

    /** Titles one of whose marks is on its way to the server (see `HomeCardMenu`). */
    val marking = HashSet<String>()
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
    /** The episode the play button starts, with its files (read for the warm-up). */
    var nextFiles: Item? = null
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

    /** Lines of the films and episodes (always empty without the Lantern plugin). */
    var quotes by mutableStateOf<List<Quote>>(emptyList())

    /** The titles these lines are from, by id: their pictures. */
    var quoteItems by mutableStateOf<Map<String, Item>>(emptyMap())
    val quoteRow = LazyListState()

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
    var update by mutableStateOf<UpdateCheck?>(UpdateInstaller.release)
    var checkingUpdate by mutableStateOf(false)
        private set

    fun searchUpdate() {
        if (checkingUpdate || UpdateInstaller.state.busy) return
        UpdateInstaller.reset()
        checkingUpdate = true
        App.scope.launch {
            update = checkUpdate(BuildConfig.VERSION_NAME)
            checkingUpdate = false
        }
    }
}

/** Watching together: the group joined, or those open on the server. */
class SyncPlayScreen : Screen() {
    /** Groups open on the server; `null` until the first answer. */
    var groups by mutableStateOf<List<SyncPlayGroup>?>(null)
    var error by mutableStateOf<String?>(null)
    /** Joining or creating a group, until the server tells it is done. */
    var entering by mutableStateOf<SyncPlayRequest?>(null)
}

/** Subtitles chosen at the start of a playback. */
enum class SubPref {
    /** Only the translated passages when the audio is in the subtitle language, full ones otherwise. */
    Auto,
    Full,

    /** Only the translated passages, whatever the audio. */
    ForcedOnly,
    Off,
}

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
    /** Language of the subtitles. */
    val subLang: app.lantern.tv.jellyfin.Lang = app.lantern.tv.jellyfin.Lang.French,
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
    /** Language of the interface. */
    val uiLang: UiLang = UiLang.French,
    /** Shows chapter markers on the progress bar and the chapters menu. */
    val showChapters: Boolean = false,
)

/**
 * `start`: position in seconds; `null` resumes where the user stopped (if the settings say so).
 * `sourceId`: version to play (see `Item.source`).
 * `entry`: opened by the SyncPlay group, for this entry of its queue.
 * `item`: the title with its files, when the page that opens the player has just loaded it.
 * `tracks`: those asked for by the device that hands its playback off.
 */
class PlayerScreen(
    val itemId: String,
    val start: Double?,
    val sourceId: String? = null,
    val entry: String? = null,
    val item: Item? = null,
    val tracks: AskedTracks = AskedTracks(),
) : Screen() {
    /** Speed asked for by another device; the player may not be there yet. */
    var rate by mutableStateOf<AskedRate?>(null)
}

/** A speed asked for by another device, and when (the same one asked for twice counts twice). */
class AskedRate(val value: Double, private val at: Long = System.nanoTime()) {
    /** Received so little before a title that it goes with it. */
    fun isRecent(now: Long = System.nanoTime()): Boolean = now - at < 5_000_000_000
}

/** Rows of the home page. `library`: name of the library whose latest additions they are. */
@kotlinx.serialization.Serializable
data class HomeRow(val key: String, val items: List<Item>, val landscape: Boolean, val library: String? = null)

@kotlinx.serialization.Serializable
data class HomeData(val views: List<Item>, val rows: List<HomeRow>)

/** The last home page of each account, on disk: shown at once when the app opens. */
class HomeCache(private val dir: File) {
    // (the name of the file tells nothing of the account)
    private fun file(session: Session): File {
        val account = "${session.server}|${session.userId}".toByteArray()
        return File(dir, "home-${UUID.nameUUIDFromBytes(account)}.json")
    }

    suspend fun read(session: Session): HomeData? = withContext(Dispatchers.IO) {
        runCatching { JSON.decodeFromString(HomeData.serializer(), file(session).readText()) }.getOrNull()
    }

    suspend fun write(session: Session, data: HomeData): Unit = withContext(Dispatchers.IO) {
        runCatching {
            // (never half written: the app may be closed at any moment)
            val target = file(session)
            val draft = File.createTempFile("home", ".tmp", dir)
            draft.writeText(JSON.encodeToString(HomeData.serializer(), data))
            if (!draft.renameTo(target)) draft.delete()
        }
    }

    fun forget(session: Session) {
        file(session).delete()
    }
}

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

    /** (changed through `choosePrefs`, which saves them; the setter is open to the tests only) */
    var prefs: Prefs
        get() = allPrefs
        internal set(value) {
            allPrefs = value
            uiLang = value.uiLang
            accent = value.accent
        }
    private var allPrefs by mutableStateOf(Prefs())

    /**
     * Language and accent of `prefs`, as states of their own: nearly everything on the screen
     * reads them, and would be drawn again whenever any other preference changes.
     */
    var uiLang by mutableStateOf(Prefs().uiLang)
        private set
    var accent by mutableIntStateOf(Prefs().accent)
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

    /** Back to the default settings (quality, sound, playback); the last library and the language of the interface are kept. */
    fun resetPrefs() {
        choosePrefs(Prefs(lastLibraryId = prefs.lastLibraryId, uiLang = prefs.uiLang))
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
     * resume point are not lost. One per title and account. (main thread)
     */
    fun keepPendingStop(owner: Session, r: app.lantern.tv.jellyfin.PlaybackReport) {
        pendingStops = pendingStops.withPending(PendingStop(owner.server, owner.userId, r, System.currentTimeMillis()))
    }

    private val PENDING = kotlinx.serialization.builtins.ListSerializer(PendingStop.serializer())

    private var pendingStops: List<PendingStop>
        get() {
            val prefs = context.getSharedPreferences("session", Context.MODE_PRIVATE)
            val list = prefs.getString("pendingStops", null)
                ?.let { runCatching { JSON.decodeFromString(PENDING, it) }.getOrNull() }.orEmpty()
            // (the only one an earlier version kept)
            val single = prefs.getString("pendingStop", null)
                ?.let { runCatching { JSON.decodeFromString(PendingStop.serializer(), it) }.getOrNull() }
            return if (single == null || list.any { it.sameTitle(single) }) list else listOf(single) + list
        }
        set(value) {
            context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
                .putString("pendingStops", JSON.encodeToString(PENDING, value)).remove("pendingStop").apply()
        }

    private val flushing = Mutex()

    /** Sends the ends of playback kept; `true` if the server's resume points have changed with it. */
    suspend fun flushPendingStop(): Boolean = flushing.withLock {
        var sent = false
        val unreachable = HashSet<String>()
        for (pending in pendingStops) {
            if (pending.server in unreachable) continue
            // sent as the account that was watching, which may not be the one in use now
            val owner = accounts.firstOrNull { it.server == pending.server && it.userId == pending.userId }
            val done = owner == null || try {
                val c = if (owner.sameAccount(client.session)) client else Client(owner)
                if (!pending.outdated(c.playerItem(pending.report.itemId).userData?.lastPlayedDate)) {
                    c.reportStopped(pending.report)
                    sent = true
                }
                true
            } catch (e: JellyfinException) {
                if (e.code == null) unreachable += pending.server
                // (the title is gone from the server: nothing to tell about it)
                e.code == 404
            }
            // (one kept meanwhile about the same title stays)
            if (done) pendingStops = pendingStops - pending
        }
        sent
    }

    /** Only once `init` has run. */
    val homeCache by lazy { HomeCache(context.cacheDir) }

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
        var session = sessions.decodeSession(prefs.getString("session", null)) ?: Session()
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
        accounts = sessions.decodeAccounts(prefs.getString("accounts", null))
        useClient(Client(session))
        scope.launch(Dispatchers.IO) { cleanUpdates(updatesDir(this@App.context)) }
    }

    /** (tokens encrypted by a key of the Android Keystore) */
    private val sessions = SessionStore(AesGcmTokenCipher(::keystoreKey))

    /** Remembers the session (even signed out: keeps the server and the device id). */
    fun useClient(c: Client) {
        leaveGroup()
        val changed = client.session.loggedIn && !client.session.sameAccount(c.session)
        client = c
        views = emptyList()
        carry = null
        quotesProbe = null
        save(c.session)
        // (the home page of the new account fills the TV's row again)
        if (changed) scope.launch { WatchNext.clear(context) }
        stack.clear()
        if (c.session.loggedIn) {
            stack += HomeScreen()
        }
    }

    /** Whether the server can search the lines; `null` when it could not say. */
    private var quotesProbe: Deferred<Boolean?>? = null

    /**
     * Can the server search the lines of its films (Lantern plugin)? Asked once per session,
     * again only if the server could not be reached. (main thread)
     */
    suspend fun hasQuotes(): Boolean {
        val c = client
        val probe = quotesProbe ?: scope.async {
            try {
                c.lanternCapabilities()?.quotes == true
            } catch (e: JellyfinException) {
                null
            }
        }.also { quotesProbe = it }
        val answer = probe.await()
        if (answer == null && quotesProbe === probe) quotesProbe = null
        return answer == true
    }

    /** Plays the title of a line, from just before it is said. */
    fun openQuote(quote: Quote) = open(PlayerScreen(quote.itemId, quote.playFrom))

    private fun save(session: Session) {
        accounts = accounts.withAccount(session)
        context.getSharedPreferences("session", Context.MODE_PRIVATE).edit()
            .putString("session", sessions.encodeSession(session))
            .putString("accounts", sessions.encodeAccounts(accounts)).apply()
    }

    /** The avatar may have been changed, added or removed since the sign-in. */
    suspend fun refreshAvatar() {
        val c = client
        if (!c.session.loggedIn) return
        val user = runCatching { c.currentUser() }.getOrNull() ?: return
        if (client !== c || user.primaryImageTag == c.session.primaryImageTag) return
        client = Client(c.session.copy(primaryImageTag = user.primaryImageTag), c.memory)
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

    /** The last speed asked for by another device, until a title is. */
    private var earlyRate: AskedRate? = null

    /** A command of another Jellyfin client; without a playback, only `Play` does something. */
    fun onRemote(command: RemoteCommand) {
        when (command) {
            is RemoteCommand.Play -> {
                playFromTv(command.itemId, command.startSecs, command.sourceId, command.tracks)
                (stack.lastOrNull() as? PlayerScreen)?.rate = earlyRate?.takeIf { it.isRecent() }
                earlyRate = null
            }
            // (a group plays at the normal speed)
            is RemoteCommand.SetPlaybackRate -> if (sync == null) {
                // (it should follow its title, but may also come right before)
                val rate = AskedRate(command.rate)
                earlyRate = rate
                (stack.lastOrNull() as? PlayerScreen)?.rate = rate
            }
            is RemoteCommand.SyncPlay -> sync?.let {
                if (sameId(it.group.groupId, command.command.groupId)) it.events.tryEmit(GroupEvent.Command(command.command))
            }
            is RemoteCommand.SyncPlayUpdate -> onGroupUpdate(command.update)
            // (joining again gives back the state of the group)
            RemoteCommand.Connected -> sync?.let { it.ask(SyncPlayRequest.Join(it.group.groupId)) }
            else -> remote.tryEmit(command)
        }
    }

    // ------------------------------------------------------------ SyncPlay

    /** The server's news, while signed in (set by `Root`). A group is only followed when it is connected. */
    var live by mutableStateOf<Live?>(null)

    /** The SyncPlay group joined, if any. */
    var sync by mutableStateOf<SyncPlay?>(null)
        private set

    /** Short message shown over any screen for a moment (see `Root`). */
    var message by mutableStateOf<String?>(null)
        private set

    fun say(text: String?) {
        message = text
    }

    private fun onGroupUpdate(u: SyncPlayGroupUpdate) {
        val current = sync
        // (a refusal names no group)
        val ours = current != null && sameId(current.group.groupId, u.groupId)
        when (u.type) {
            SyncPlayUpdateType.GroupJoined -> {
                val group = u.data?.let { runCatching { JSON.decodeFromJsonElement(SyncPlayGroup.serializer(), it) }.getOrNull() } ?: return
                if (current != null && sameId(current.group.groupId, group.groupId)) {
                    current.refresh(group)
                } else {
                    current?.close(tell = false)
                    sync = SyncPlay(client, group, scope)
                    say(tr("Groupe « ${group.groupName} » rejoint", "Joined the group “${group.groupName}”"))
                }
            }
            SyncPlayUpdateType.NotInGroup, SyncPlayUpdateType.GroupDoesNotExist -> {
                sync = null
                current?.close(tell = false)
                refused(if (u.type == SyncPlayUpdateType.GroupDoesNotExist) tr("Ce groupe n'existe plus", "This group no longer exists") else tr("Tu n'es plus dans le groupe", "You are no longer in the group"))
            }
            SyncPlayUpdateType.LibraryAccessDenied -> refused(tr("Ton compte n'a pas accès à ce que regarde ce groupe", "Your account has no access to what this group is watching"))
            SyncPlayUpdateType.GroupLeft -> if (ours) {
                sync = null
                current.close(tell = false)
                say(tr("Tu as quitté le groupe", "You left the group"))
            }
            else -> if (ours) current.update(u)
        }
    }

    /** The server did not let this device in the group asked for. */
    private fun refused(why: String) {
        (stack.lastOrNull() as? SyncPlayScreen)?.entering = null
        say(why)
    }

    fun leaveGroup() {
        val current = sync ?: return
        sync = null
        current.close(tell = true)
        say(tr("Tu as quitté le groupe", "You left the group"))
    }

    /** The group plays a title: in place of what was playing. */
    fun openForGroup(screen: PlayerScreen) {
        while (stack.lastOrNull() is PlayerScreen) stack.removeAt(stack.lastIndex)
        stack += screen
    }

    /**
     * Plays a title chosen on the TV's home screen or from another Jellyfin client, in place
     * of what was playing. `startSecs`, `sourceId`, `tracks`: see `PlayerScreen`.
     */
    fun playFromTv(itemId: String, startSecs: Double? = null, sourceId: String? = null, tracks: AskedTracks = AskedTracks()) {
        if (!client.session.loggedIn) return
        sync?.let { return it.launch(itemId, startSecs, sourceId) }
        while (stack.lastOrNull() is PlayerScreen) stack.removeAt(stack.lastIndex)
        open(PlayerScreen(itemId, startSecs, sourceId, tracks = tracks))
    }

    /** Shows a screen; in a SyncPlay group, a title is launched for everyone instead. */
    fun open(screen: Screen) {
        val group = sync
        if (group != null && screen is PlayerScreen) return group.launch(screen.itemId, screen.start, screen.sourceId)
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
        homeCache.forget(client.session)
        accounts = accounts.withoutAccount(client.session)
        useClient(Client(client.session.copy(token = "", userId = "", userName = "", primaryImageTag = null)))
    }
}
