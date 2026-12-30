// Home page: the side navigation, then rows of cards ("Reprendre", "À suivre", favorites,
// latest additions). The upper part of the screen describes the card that has the focus, over
// its backdrop.
package app.lantern.tv.ui

import coil3.compose.LocalPlatformContext
import coil3.request.ImageRequest
import coil3.request.transformations
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.DetailScreen
import app.lantern.tv.HomeData
import app.lantern.tv.HomeRow
import app.lantern.tv.HomeScreen
import app.lantern.tv.LibraryScreen
import app.lantern.tv.PlayerScreen
import app.lantern.tv.StartPage
import app.lantern.tv.attempt
import app.lantern.tv.catalogueVersion
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.JellyfinException
import app.lantern.tv.seasonCount
import app.lantern.tv.tr
import coil3.compose.AsyncImage
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay

/** `complete`: every request was answered. */
internal class HomeLoad(val data: HomeData, val complete: Boolean)

/**
 * Loads the rows of the home page (all requests at the same time). `before`: the page as it is
 * known, whose libraries tell what to ask for without waiting for the list of them, and whose
 * rows stand in for those that cannot be loaded. Throws when nothing could be, or when the
 * session is no longer valid.
 */
internal suspend fun loadHome(client: Client, before: HomeData?): HomeLoad = coroutineScope {
    var failure: JellyfinException? = null
    var answers = 0
    /** The answer, `null` if there is none: one row less, not a whole page less. */
    suspend fun <T : Any> tried(block: suspend () -> T): T? = try {
        block().also { answers++ }
    } catch (e: JellyfinException) {
        if (e.unauthorized) throw e
        failure = e
        null
    }
    fun withLatest(views: List<Item>) = views.filter { it.collectionType in setOf("movies", "tvshows") }

    val views = async { tried { client.views() } }
    val resume = async { tried { client.resume(12) } }
    val nextUp = async { tried { client.nextUp(12) } }
    val favorites = async { tried { client.favorites(16) } }
    val latest = HashMap<String, Deferred<List<Item>?>>()
    fun askLatest(lib: Item) = latest.getOrPut(lib.id) { async { tried { client.latest(lib.id, 16) } } }
    withLatest(before?.views.orEmpty()).forEach { askLatest(it) }

    val libraries = views.await() ?: before?.views ?: throw failure!!
    val shown = withLatest(libraries)
    shown.forEach { askLatest(it) }
    // (a library that is gone)
    for ((id, request) in latest) if (shown.none { it.id == id }) request.cancel()

    fun row(key: String, items: List<Item>?, landscape: Boolean, library: String? = null) =
        items?.let { HomeRow(key, it, landscape, library) } ?: before?.rows?.firstOrNull { it.key == key }
    val rows = listOfNotNull(
        row("resume", resume.await(), landscape = true),
        row("nextup", nextUp.await(), landscape = true),
        row("favorites", favorites.await(), landscape = false),
        *shown.map { row("latest-${it.id}", askLatest(it).await(), landscape = false, library = it.name) }.toTypedArray(),
    ).filter { it.items.isNotEmpty() }
    failure?.let { if (answers == 0) throw it }
    // (the navigation lists what plays video: no music, books or photos)
    HomeLoad(HomeData(libraries.filter { it.collectionType !in setOf("music", "books", "photos", "livetv") }, rows), failure == null)
}

/** The page could not be loaded: why, and a button (it takes the focus) to try again. */
@Composable
internal fun LoadError(error: String, onRetry: () -> Unit) {
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    Column(Modifier.fillMaxSize(), Arrangement.Center, Alignment.CenterHorizontally) {
        Txt(tr("Chargement impossible : $error", "Could not load: $error"), Modifier.padding(horizontal = RAIL_W + EDGE), size = 16.sp, color = ERR, align = TextAlign.Center)
        Spacer(Modifier.height(20.dp))
        PillButton(tr("Réessayer", "Retry"), onRetry, Modifier.focusRequester(focus), primary = true, icon = Icon.Restart)
    }
}

/** Items that hold other items. */
private val CONTAINER_KINDS = setOf("CollectionFolder", "UserView", "BoxSet", "Folder", "Playlist", "PlaylistsFolder", "ManualPlaylistsFolder")

/** What pressing OK on a card does: plays an episode or a film in progress, opens the rest. */
fun openItem(item: Item, play: Boolean = false) {
    if (item.kind in CONTAINER_KINDS) {
        // a collection, a folder or a playlist is browsed as a library
        App.open(LibraryScreen(item))
    } else if (item.isPlayable && (play || item.kind == "Episode")) {
        App.open(PlayerScreen(item.id, null))
    } else {
        App.open(DetailScreen(item.id))
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun Home(screen: HomeScreen) {
    var focused by remember { mutableStateOf<Pair<Item, HomeRow>?>(null) }
    // The card described in the upper part of the screen: the focused one, once the
    // focus rests on it. Changing the large backdrop at every step of a held key
    // would cost more than the device's graphics chip can draw in a frame.
    // (kept by the screen: coming back from a title shows it at once)
    val described = screen.described
    LaunchedEffect(focused) {
        if (screen.described != null) delay(220)
        if (focused != null) screen.described = focused
    }
    val nav = remember { FocusRequester() }
    var navFocused by remember { mutableStateOf(false) }
    // changes when the cards may take the focus again (see `screenFocus`): not while it is in
    // the navigation, a page refreshed behind it must not take it away
    var focusTurn by remember { mutableIntStateOf(0) }
    var cardMenu by remember { mutableStateOf<CardMenu?>(null) }
    fun closeMenu(menu: CardMenu) {
        // the focus goes back to the card, or to the one beside it if it is gone
        screen.focusKey = screen.data?.let { cardAfter(menu.data, it, menu.row.key, menu.item.id) }
        screen.restoring = true
        cardMenu = null
        focusTurn++
    }

    fun show(data: HomeData) {
        if (data != screen.data) {
            // the focused card may be gone (item finished): the first card takes over
            val keys = data.rows.flatMap { r -> r.items.map { "${r.key}|${it.id}" } } + data.views.map { "lib|${it.id}" }
            if (screen.focusKey !in keys) screen.focusKey = null
            screen.put(data)
            // (an open menu keeps the focus, and gives it back once closed)
            if (!navFocused && cardMenu == null) focusTurn++
        }
        screen.error = null
        App.views = data.views
        if (!screen.startPageApplied) {
            screen.startPageApplied = true
            if (App.prefs.startPage == StartPage.LastLibrary && App.stack.size == 1) {
                data.views.firstOrNull { it.id == App.prefs.lastLibraryId }?.let { App.navigate(LibraryScreen(it)) }
            }
        }
        // (nothing described yet: the first card)
        if (screen.described == null) screen.described = data.rows.firstOrNull()?.let { r -> r.items.firstOrNull()?.let { it to r } }
    }

    var tries by remember { mutableIntStateOf(0) }
    LaunchedEffect(catalogueVersion, tries) {
        val version = catalogueVersion
        // (back from another page, and nothing has changed since)
        if (screen.data != null && screen.loadedVersion == version) return@LaunchedEffect
        attempt({ screen.error = it }) {
            val client = App.client
            coroutineScope {
                val flushed = async { App.flushPendingStop() }
                // the page of the last time, until the server answers
                if (screen.data == null) App.homeCache.read(client.session)?.let { show(it) }
                var load = loadHome(client, screen.data)
                show(load.data)
                // (the positions sent only now change what is in progress)
                if (flushed.await()) {
                    load = loadHome(client, load.data)
                    show(load.data)
                }
                if (load.complete) screen.loadedVersion = version
                fun row(key: String) = load.data.rows.firstOrNull { it.key == key }?.items.orEmpty()
                App.showOnTv(row("resume"), row("nextup"))
                App.homeCache.write(client.session, load.data)
            }
        }
    }

    // back on the home page: first to the navigation, then the app closes
    BackHandler(enabled = !navFocused && (screen.data != null || screen.error != null)) { runCatching { nav.requestFocus() } }

    val data = screen.data
    if (data == null) {
        val error = screen.error
        if (error == null) {
            Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
        } else {
            Box(Modifier.fillMaxSize()) {
                LoadError(error) {
                    screen.error = null
                    tries++
                }
                Box(Modifier.onFocusChanged { navFocused = it.hasFocus }) { SideNav(NavPlace.Home, nav) }
            }
        }
        return
    }

    // nothing to show yet: the focus goes to the navigation, to pick a library
    LaunchedEffect(data.rows.isEmpty()) {
        if (data.rows.isEmpty()) runCatching { nav.requestFocus() }
    }

    Box(Modifier.fillMaxSize()) {
        Backdrop(described?.first)
        Column(Modifier.fillMaxSize().padding(start = RAIL_W)) {
            Hero(described, Modifier.padding(top = 30.dp).height(226.dp))
            if (data.rows.isEmpty()) {
                Notice(tr("Rien à afficher pour l'instant : choisis une bibliothèque à gauche.", "Nothing to show yet: choose a library on the left."))
            }
            // the row of the focused card is kept at the top of the list: its cards sit
            // just under its title, whatever the direction the focus came from
            val cardTop = with(LocalDensity.current) { 40.dp.toPx() }
            val pinned = remember(cardTop) {
                object : BringIntoViewSpec {
                    override fun calculateScrollDistance(offset: Float, size: Float, containerSize: Float) = offset - cardTop
                }
            }
            CompositionLocalProvider(LocalBringIntoViewSpec provides pinned) {
                LazyColumn(state = screen.list, contentPadding = PaddingValues(bottom = 400.dp), modifier = Modifier.fillMaxSize().returnsFromNav(screen)) {
                    itemsIndexed(data.rows, key = { _, r -> r.key }) { index, row ->
                        // across: the row moves only once the card reaches an edge
                        MinimalScroll(top = PAGE_X, bottom = EDGE) {
                            CardRow(screen, focusTurn, row, default = index == 0, onMenu = { cardMenu = CardMenu(it, row, data) }) { item -> focused = item to row }
                        }
                    }
                }
            }
        }
        Box(Modifier.onFocusChanged { navFocused = it.hasFocus }) {
            SideNav(NavPlace.Home, nav)
        }
        cardMenu?.let { menu -> HomeCardMenu(screen, menu, onClose = { closeMenu(menu) }) }
    }
}

/**
 * Backdrop of the described item, in the upper right part, fading into the page.
 * A new image fades in over the previous one once it is loaded. Its gradients are part of
 * the image (`Faded`, applied once when it loads): the screen draws one image instead of
 * an image and two gradients, at each frame of a move (10 ms out of 18 on the TV Streamer).
 */
@Composable
private fun Backdrop(item: Item?) {
    val url = item?.let { App.client.backdropUrl(it) }
    var shown by remember { mutableStateOf<String?>(null) }
    var incoming by remember { mutableStateOf<String?>(null) }
    var loaded by remember { mutableStateOf<String?>(null) }
    val fade = remember { Animatable(0f) }
    LaunchedEffect(url) {
        if (url == null) shown = null
        incoming = url.takeIf { it != shown }
        fade.snapTo(0f)
    }
    LaunchedEffect(incoming, loaded) {
        val next = incoming ?: return@LaunchedEffect
        if (loaded != next) return@LaunchedEffect
        fade.animateTo(1f, tween(300))
        shown = next
        incoming = null
        fade.snapTo(0f)
    }
    val context = LocalPlatformContext.current
    Box(Modifier.fillMaxSize()) {
        for (image in listOfNotNull(shown, incoming)) {
            // (keyed: the image that has faded in stays in place, without being loaded again)
            key(image) {
                AsyncImage(
                    remember(image) { ImageRequest.Builder(context).data(image).transformations(HOME_FADE).build() },
                    null,
                    Modifier.align(Alignment.TopEnd).fillMaxWidth(0.68f).height(330.dp).graphicsLayer {
                        // (read at drawing time: the fade recomposes nothing)
                        alpha = if (image == incoming) fade.value else 1f
                        // (a single image: no surface in between to blend it)
                        compositingStrategy = CompositingStrategy.ModulateAlpha
                    },
                    contentScale = ContentScale.Crop,
                    alignment = Alignment.TopCenter,
                    onSuccess = { loaded = image },
                    // (the previous one stays)
                    onError = { if (incoming == image) incoming = null },
                )
            }
        }
    }
}

/** Title of a row (made when it is shown: the language may change while the rows are kept). */
private fun rowTitle(row: HomeRow): String = when (row.key) {
    "resume" -> tr("Reprendre", "Continue watching")
    "nextup" -> tr("À suivre", "Next up")
    "favorites" -> tr("Favoris", "Favorites")
    else -> tr("Ajouts récents — ", "Recently added — ") + row.library.orEmpty()
}

/** What the row of a card says about it, above its title: "REPRENDRE", "À SUIVRE"… */
private fun overline(row: HomeRow): String = when {
    row.key == "resume" -> tr("Reprendre", "Continue watching")
    row.key == "nextup" -> tr("À suivre", "Next up")
    row.key == "favorites" -> tr("Favori", "Favorite")
    else -> tr("Ajout récent · ", "Recently added · ") + row.library.orEmpty()
}

/** Overline, title (its logo when there is one), facts, progress and overview of the focused card. */
@Composable
private fun Hero(described: Pair<Item, HomeRow>?, modifier: Modifier) {
    Column(modifier.fillMaxWidth().padding(start = PAGE_X, end = EDGE), verticalArrangement = Arrangement.Bottom) {
        val (item, row) = described ?: return@Column
        Overline(overline(row))
        Spacer(Modifier.height(8.dp))
        val logo = App.client.logoUrl(item)
        val title = item.seriesName ?: item.name
        val text = @Composable { Txt(title, Modifier.fillMaxWidth(0.6f), size = 32.sp, weight = FontWeight.ExtraBold, maxLines = 2, lineHeight = 36.sp) }
        if (logo != null) LogoTitle(logo, 72.dp, 320.dp, text) else text()
        Spacer(Modifier.height(10.dp))
        MetaLine(
            buildList {
                if (item.kind == "Episode") {
                    item.episodeCode?.let { add(it) }
                    add(item.name)
                }
                item.productionYear?.let { add("$it") }
                item.runtimeSecs?.takeIf { item.kind != "Series" }?.let { add(fmtRuntime(it)) }
                if (item.kind == "Series") item.childCount?.let { add(seasonCount(it)) }
                if (item.genres.isNotEmpty()) add(item.genres.take(3).joinToString(", "))
            },
            rating = item.communityRating,
        )
        if (leftText(item) != null) {
            Spacer(Modifier.height(10.dp))
            ProgressLine(item)
        }
        item.overview?.takeIf { it.isNotBlank() }?.let {
            Spacer(Modifier.height(8.dp))
            Txt(it, Modifier.fillMaxWidth(0.55f), size = 13.sp, color = T2, maxLines = 2, lineHeight = 19.sp)
        }
    }
}

@Composable
private fun CardRow(screen: HomeScreen, focusTurn: Int, row: HomeRow, default: Boolean, onMenu: (Item) -> Unit, onFocus: (Item) -> Unit) {
    Column(Modifier.padding(bottom = 20.dp)) {
        SectionTitle(rowTitle(row), Modifier.padding(start = PAGE_X, bottom = 12.dp, top = 4.dp))
        val state = screen.rows.getOrPut(row.key) { LazyListState() }
        LazyRow(
            state = state,
            modifier = Modifier.entersOn(screen) { screen.entryOf(row.key, state) },
            contentPadding = PaddingValues(start = PAGE_X, end = EDGE),
            horizontalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            itemsIndexed(row.items, key = { _, it -> it.id }) { index, item ->
                val focus = Modifier.screenFocus(screen, "${row.key}|${item.id}", default = default && index == 0, version = focusTurn, row = row.key)
                if (row.landscape) {
                    // started: "38 % · reste 24 min", otherwise "S01E06 · Titre" or the year
                    val title = if (item.kind == "Episode") item.seriesName ?: item.name else item.name
                    val sub = leftText(item) ?: cardSubtitle(item).ifEmpty { null }
                    LandscapeCard(item, title, sub, focus, onFocus = { onFocus(item) }, onMenu = { onMenu(item) }) { openItem(item, play = true) }
                } else {
                    PosterCard(item, focus, onFocus = { onFocus(item) }, onMenu = { onMenu(item) }) { openItem(item) }
                }
            }
        }
    }
}

/** Gradients of the home backdrop: towards the text on the left, at the top and at the bottom. */
private val HOME_FADE = Faded(
    "home",
    across = listOf(0f to 1f, 0.55f to 0.35f, 1f to 0f),
    down = listOf(0f to 0.45f, 0.3f to 0f, 0.62f to 0.5f, 1f to 1f),
)
