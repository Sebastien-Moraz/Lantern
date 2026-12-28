// A library (films, series…) as a grid of posters, with its sort and filters (as on the
// desktop), and the search page. Both keep the side navigation on their left.
package app.lantern.tv.ui

import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.Job
import app.lantern.tv.jellyfin.JellyfinException
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.graphicsLayer
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import kotlinx.coroutines.launch
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.LibraryScreen
import app.lantern.tv.PersonScreen
import app.lantern.tv.Screen
import app.lantern.tv.SearchScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueVersion
import app.lantern.tv.genreLabel
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.LibraryQuery
import app.lantern.tv.jellyfin.QueryFilters
import app.lantern.tv.jellyfin.Quote
import app.lantern.tv.jellyfin.Sort
import app.lantern.tv.jellyfin.decadeLabel
import app.lantern.tv.jellyfin.sameId
import app.lantern.tv.quoted
import app.lantern.tv.quotesLabel
import app.lantern.tv.titleCount
import app.lantern.tv.tr
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay

/** Posters are loaded page by page, as the grid is scrolled. */
internal const val PAGE = 120

/** Lines of the grid above the posters (title, toolbar). */
private const val HEADER_LINES = 2

/** First block of `PAGE` posters to load again among those of the posters `first` to `last`. */
internal fun staleBlock(stale: Set<Int>, first: Int, last: Int): Int? =
    (first.coerceAtLeast(0) / PAGE..last.coerceAtLeast(0) / PAGE).firstOrNull { it in stale }

/**
 * Puts the `fresh` titles in place of those loaded from `start` on, writing only the ones that
 * changed. `false`, and nothing written, if they are not the same titles in the same order.
 */
internal fun replaceBlock(items: MutableList<Item>, start: Int, fresh: List<Item>): Boolean {
    val count = minOf(PAGE, items.size - start)
    if (count < 0 || fresh.size < count || (0 until count).any { items[start + it].id != fresh[it].id }) return false
    for (i in 0 until count) if (items[start + i] != fresh[i]) items[start + i] = fresh[i]
    return true
}

/** Puts the `fresh` titles in place of the same ones in `items`, wherever they are. */
internal fun replaceTitles(items: MutableList<Item>, fresh: List<Item>) {
    val byId = fresh.associateBy { it.id }
    for (i in items.indices) byId[items[i].id]?.let { if (it != items[i]) items[i] = it }
}

/** Posters per row: they fill the width left by the navigation. */
private const val COLUMNS = 6
private val GRID_POSTER_W = 120.dp

/** The coroutine a newer one replaces. */
private class LatestJob {
    var job: Job? = null
}

/** Pause after a change of sort or filter, before asking the server. */
private const val QUERY_DEBOUNCE_MS = 200L

/**
 * Grid of posters under `header` (which scrolls with it, leaving the screen to the
 * posters). `takesFocus`: the first poster gets the focus when nothing of the screen had it.
 */
@Composable
internal fun PosterGrid(
    screen: Screen,
    state: LazyGridState,
    items: List<Item>,
    takesFocus: Boolean = true,
    withKind: Boolean = false,
    // the posters are about to be replaced
    dimmed: Boolean = false,
    // (see `screenFocus`: a change gives the focus back to the poster that had it)
    focusVersion: Any? = null,
    header: LazyGridScope.() -> Unit = {},
) {
    // Up and down keep the column: the system's own search lands on the first poster of a
    // row not laid out yet. The posters laid out register here.
    val requesters = remember { HashMap<Int, FocusRequester>() }
    var focused by remember { mutableIntStateOf(-1) }
    val scope = rememberCoroutineScope()
    val rowGap = with(LocalDensity.current) { 20.dp.toPx() }
    // one scroll at a time: an older one would take the focus back to its own target
    val scroll = remember { LatestJob() }
    val view = LocalView.current

    fun moveTo(target: Int, direction: FocusDirection, repeated: Boolean) {
        fun focus(): Boolean {
            val moved = requesters[target]?.let { r -> runCatching { r.requestFocus() }.getOrDefault(false) } ?: false
            if (moved) view.playMoveSound(direction, repeated)
            return moved
        }
        if (focus()) {
            scroll.job?.cancel()
            return
        }
        // row not laid out: scroll by one row, then focus the poster once it is there
        val height = state.layoutInfo.visibleItemsInfo.firstOrNull { it.key == items.getOrNull(focused)?.id }?.size?.height ?: return
        scroll.job?.cancel()
        scroll.job = scope.launch {
            state.animateScrollBy((height + rowGap) * if (direction == FocusDirection.Down) 1 else -1)
            withFrameNanos { }
            focus()
        }
    }

    fun columnKey(event: KeyEvent): Boolean {
        if (event.type != KeyEventType.KeyDown || focused < 0) return false
        val direction = when (event.key) {
            Key.DirectionDown -> FocusDirection.Down
            Key.DirectionUp -> FocusDirection.Up
            else -> return false
        }
        // (from the first row, up leaves for the toolbar)
        val target = posterBeside(focused, items.size, COLUMNS, down = direction == FocusDirection.Down) ?: return false
        moveTo(target, direction, event.nativeKeyEvent.repeatCount > 0)
        return true
    }

    MinimalScroll { LazyVerticalGrid(
        columns = GridCells.Fixed(COLUMNS),
        state = state,
        modifier = Modifier.fillMaxSize().returnsFromNav(screen).onPreviewKeyEvent { columnKey(it) },
        contentPadding = PaddingValues(start = PAGE_X, end = EDGE, top = 0.dp, bottom = 40.dp),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        header()
        itemsIndexed(items, key = { _, it -> it.id }) { index, item ->
            val requester = remember { FocusRequester() }
            DisposableEffect(index, requester) {
                requesters[index] = requester
                onDispose { if (requesters[index] === requester) requesters.remove(index) }
            }
            Box(
                Modifier.graphicsLayer {
                    alpha = if (dimmed) 0.4f else 1f
                    compositingStrategy = CompositingStrategy.ModulateAlpha
                }.then(
                    // the first row, entered from what is above the posters: on its first poster
                    if (index in 1 until COLUMNS) Modifier.entersOn(screen) { if (focused < 0) listOf(items[0].id) else emptyList() }.focusGroup()
                    else Modifier,
                ),
                contentAlignment = Alignment.TopCenter,
            ) {
                PosterCard(
                    item,
                    Modifier
                        .focusRequester(requester)
                        .onFocusChanged { if (it.isFocused) focused = index else if (focused == index) focused = -1 }
                        .screenFocus(screen, item.id, default = takesFocus && index == 0, version = focusVersion),
                    width = GRID_POSTER_W,
                    withKind = withKind,
                ) { openItem(item) }
            }
        }
    } }
}

/** A line of the grid as wide as the grid (title, toolbar). */
internal fun LazyGridScope.fullLine(key: String, content: @Composable () -> Unit) {
    item(key = key, span = { GridItemSpan(maxLineSpan) }) { content() }
}

/** Page title (28, extra bold) with a second text beside it. */
@Composable
internal fun PageTitle(icon: Icon?, title: String, count: String?) {
    Row(
        Modifier.padding(top = 30.dp, bottom = 18.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) IconView(icon, 26.dp, ACCENT)
        Txt(title, size = 28.sp, weight = FontWeight.ExtraBold, maxLines = 1)
        if (count != null) Txt(count, Modifier.padding(top = 5.dp), size = 15.sp, color = T2, weight = FontWeight.Medium)
    }
}

@Composable
fun Library(screen: LibraryScreen) {
    // the load in progress, dropped when the sort or a filter changes
    val load = remember { LatestJob() }
    // query of the posters shown (`screen.loadedQuery`, observed)
    var shownQuery by remember { mutableStateOf(screen.loadedQuery) }

    suspend fun tracked(block: suspend () -> Unit) {
        coroutineScope { load.job = launch { block() } }
    }

    suspend fun loadMore() {
        val query = screen.query
        // (while new results are awaited, the posters shown belong to the previous query)
        if (screen.loadedQuery != query) return
        if (screen.loading || (screen.total >= 0 && screen.items.size >= screen.total)) return
        screen.loading = true
        tracked {
            try {
                attempt({ screen.error = it }) {
                    val page = App.client.library(screen.library, screen.items.size, query.pageSize(PAGE), query)
                    // (the sort or a filter changed meanwhile: this page is no longer wanted)
                    if (screen.query != query) return@attempt
                    screen.total = page.totalRecordCount
                    val known = screen.items.mapTo(HashSet()) { it.id }
                    screen.items += page.items.filterNot { it.id in known }
                    if (page.items.isEmpty()) screen.total = screen.items.size
                }
            } finally {
                screen.loading = false
            }
        }
    }

    /** First page of `query`, in place of the posters shown. */
    suspend fun loadFirst(query: LibraryQuery) {
        screen.loading = true
        tracked {
            try {
                val page = attempt({ screen.error = it }) { App.client.library(screen.library, 0, query.pageSize(PAGE), query) }
                if (screen.query != query) return@tracked
                val fresh = page?.items.orEmpty()
                // the poster focused is not among the new ones: the first one takes over
                val focus = screen.focusKey
                if (screen.items.any { it.id == focus } && fresh.none { it.id == focus }) screen.focusKey = null
                screen.items.clear()
                screen.stale.clear()
                screen.items += fresh
                screen.total = when {
                    page == null -> -1
                    fresh.isEmpty() -> 0
                    else -> page.totalRecordCount
                }
                screen.loadedQuery = query
                shownQuery = query
                screen.grid.requestScrollToItem(0)
            } finally {
                screen.loading = false
            }
        }
    }

    /** Loads again every poster loaded so far: titles were added, removed or moved. */
    suspend fun reloadAll(query: LibraryQuery) {
        while (load.job?.isActive == true) load.job?.join()
        if (screen.query != query) return
        screen.loading = true
        var failure: Throwable? = null
        tracked {
            try {
                val page = App.client.library(screen.library, 0, maxOf(screen.items.size, query.pageSize(PAGE)), query)
                if (screen.query != query) return@tracked
                screen.stale.clear()
                screen.total = page.totalRecordCount
                screen.items.clear()
                screen.items += page.items
            } catch (e: JellyfinException) {
                // (handed to the caller: thrown here, it would cancel it)
                failure = e
            } finally {
                screen.loading = false
            }
        }
        failure?.let { throw it }
    }

    /** Loads again, in place, the posters on screen that date from before the last change. */
    suspend fun refreshShown() {
        if (screen.refreshing) return
        screen.refreshing = true
        try {
            while (screen.loadedQuery == screen.query) {
                val shown = screen.grid.layoutInfo.visibleItemsInfo
                val block = staleBlock(screen.stale, (shown.firstOrNull()?.index ?: 0) - HEADER_LINES, (shown.lastOrNull()?.index ?: 0) - HEADER_LINES)
                    ?: return
                screen.stale -= block
                var done = false
                attempt {
                    val query = screen.query
                    if (query.inOneGo) {
                        // (the same request would shuffle the titles again, or look through the
                        // whole library for the HDR ones)
                        val ids = screen.items.drop(block * PAGE).take(PAGE).map { it.id }
                        if (ids.isNotEmpty()) replaceTitles(screen.items, App.client.items(ids))
                        done = true
                        return@attempt
                    }
                    val page = App.client.library(screen.library, block * PAGE, PAGE, query)
                    if (screen.query == query) {
                        if (page.totalRecordCount != screen.total || !replaceBlock(screen.items, block * PAGE, page.items)) reloadAll(query)
                    }
                    done = true
                }
                // (server unreachable: at the next change, or the next poster scrolled to)
                if (!done) {
                    screen.stale += block
                    return
                }
            }
        } finally {
            screen.refreshing = false
        }
    }

    // catalogue changed (playback ended, app back to the front, every minute)
    LaunchedEffect(catalogueVersion) {
        if (screen.items.isEmpty()) return@LaunchedEffect
        screen.stale += 0..(screen.items.size - 1) / PAGE
        refreshShown()
    }

    // first page, and again when the sort or a filter changes; the previous posters stay,
    // dimmed, until the new ones arrive (the page shown again after another one keeps its
    // posters and its scroll position)
    LaunchedEffect(screen.query) {
        val query = screen.query
        if (screen.items.isNotEmpty() && screen.loadedQuery == query) return@LaunchedEffect
        load.job?.cancel()
        screen.error = null
        if (screen.items.isEmpty()) screen.total = -1
        // (filters are often pressed in a row: only the last choice is asked for)
        if (screen.loadedQuery != null && screen.loadedQuery != query) delay(QUERY_DEBOUNCE_MS)
        loadFirst(query)
    }

    LaunchedEffect(screen) {
        if (App.views.any { it.id == screen.library.id }) App.rememberLibrary(screen.library.id)
        if (screen.filters == null) attempt { screen.filters = App.client.libraryFilters(screen.library) }
        // next page when the end of the loaded posters comes close
        snapshotFlow { screen.grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }
            .distinctUntilChanged()
            .collect { last -> if (last >= screen.items.size - 28) loadMore() }
    }
    LaunchedEffect(screen) {
        snapshotFlow { screen.grid.firstVisibleItemIndex }.collect { if (screen.stale.isNotEmpty()) refreshShown() }
    }

    // opened with the menu key: what had the focus then, and the query then
    var menuFrom by remember { mutableStateOf<Pair<String, LibraryQuery>?>(null) }
    fun close() {
        // (only a poster gives the focus back from where it was: the toolbar is near the button)
        val from = menuFrom?.takeIf { (key, query) -> query == screen.query && screen.items.any { it.id == key } }?.first
        // the toolbar's button takes the focus back: it must be on screen
        if (from == null && screen.grid.firstVisibleItemIndex >= HEADER_LINES) screen.grid.requestScrollToItem(0)
        menuFrom = null
        closeFilters(screen, from ?: FILTERS_KEY)
    }

    Box(
        Modifier.fillMaxSize().onPreviewKeyEvent {
            if (it.key != Key.Menu || screen.library.kind == "Playlist") return@onPreviewKeyEvent false
            if (it.type == KeyEventType.KeyDown && !screen.filtersOpen) {
                menuFrom = screen.focusKey?.let { key -> key to screen.query }
                openFilters(screen)
            }
            true
        },
    ) {
        Column(Modifier.fillMaxSize().padding(start = RAIL_W)) {
            val count = screen.total.takeIf { it >= 0 }?.let(::titleCount)
            val header: LazyGridScope.() -> Unit = {
                fullLine("title") { PageTitle(libraryIcon(screen.library), screen.library.name, count) }
                fullLine("toolbar") { Toolbar(screen) }
            }
            // (shown even when empty: the toolbar stays reachable, a filter may leave nothing)
            PosterGrid(
                screen,
                screen.grid,
                screen.items,
                dimmed = screen.items.isNotEmpty() && shownQuery != screen.query,
                focusVersion = screen.filtersOpen,
                header = header,
            )
        }
        SideNav(NavPlace.Library(screen.library.id))
        if (screen.items.isEmpty()) {
            Box(Modifier.fillMaxSize().padding(start = RAIL_W, top = 200.dp)) {
                when {
                    screen.error != null -> Notice(tr("Chargement impossible : ${screen.error}", "Could not load: ${screen.error}"), error = true)
                    screen.total == 0 && screen.query.activeFilterCount > 0 -> Notice(tr("Aucun titre ne correspond à ces filtres.", "No title matches these filters."))
                    screen.total == 0 -> Notice(tr("Cette bibliothèque est vide.", "This library is empty."))
                    else -> Box(Modifier.fillMaxSize(), Alignment.TopCenter) { Spinner(Modifier.padding(top = 40.dp)) }
                }
            }
        }
        if (screen.filtersOpen) {
            // (not while the screen waits under the player)
            BackHandler(enabled = App.stack.lastOrNull() === screen) { close() }
            FiltersPanel(screen, ::close)
        }
    }
}

/** Key of the filters button (see `screenFocus`), and what replaces it while the panel is open. */
private const val FILTERS_KEY = "filters"
private const val FILTERS_OPEN_KEY = "filters|open"

private fun openFilters(screen: LibraryScreen) {
    // (nothing of the page takes the focus back from the panel, even when posters are reloaded)
    screen.focusKey = FILTERS_OPEN_KEY
    screen.filtersOpen = true
}

private fun closeFilters(screen: LibraryScreen, focusKey: String) {
    // the focus goes back to the button, or to the poster (see `screenFocus`)
    screen.focusKey = focusKey
    screen.restoring = true
    screen.filtersOpen = false
}

/** Minimum ratings offered. */
private val RATINGS = listOf(6, 7, 8)

/** Section of the filters panel: title, then its chips. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FilterSection(title: String, chips: @Composable () -> Unit) {
    Column(Modifier.padding(top = 18.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Overline(title, T3)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) { chips() }
    }
}

/**
 * Panel on the right with every filter, in sections. They apply at once, over the grid; the
 * back key or "Fermer" closes it.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun FiltersPanel(screen: LibraryScreen, onClose: () -> Unit) {
    val q = screen.query
    val filters = screen.filters ?: QueryFilters()
    val focus = remember { FocusRequester() }
    // (again when the screen comes back from under the player)
    LaunchedEffect(screen.returns) {
        if (App.stack.lastOrNull() === screen) runCatching { focus.requestFocus() }
    }

    val scrim = remember { Brush.horizontalGradient(0.4f to Color.Transparent, 1f to Color(0x99000000)) }
    Box(Modifier.fillMaxSize().background(scrim)) {
        Column(
            Modifier
                .align(Alignment.CenterEnd)
                .padding(24.dp)
                .width(430.dp)
                .fillMaxHeight()
                .background(S1, RoundedCornerShape(14.dp))
                .border(1.dp, LINE, RoundedCornerShape(14.dp))
                // the focus stays in the panel: the page behind it is out of reach
                .focusProperties { onExit = { cancelFocusChange() } }
                .focusGroup(),
        ) {
            Row(
                Modifier.padding(start = 22.dp, end = 22.dp, top = 18.dp, bottom = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Txt(tr("Filtres", "Filters"), Modifier.weight(1f), size = 20.sp, weight = FontWeight.ExtraBold, maxLines = 1)
                // (always there: it would lose the focus by vanishing once pressed)
                // (dimmed without any filter to reset)
                val idle = q.activeFilterCount == 0
                Chip(
                    tr("Réinitialiser les filtres", "Reset filters"),
                    false,
                    { screen.query = screen.query.withoutFilters() },
                    Modifier.graphicsLayer { alpha = if (idle) 0.4f else 1f },
                    icon = Icon.Retry,
                )
                Chip(tr("Fermer", "Close"), false, onClose)
            }
            MinimalScroll(top = 48.dp, bottom = 28.dp) {
                Column(
                    Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(start = 22.dp, end = 22.dp, bottom = 24.dp),
                ) {
                    FilterSection(tr("État & Qualité", "Status & Quality")) {
                        Chip(tr("Non vus", "Unwatched"), q.unplayed, { screen.query = q.copy(unplayed = !q.unplayed) }, Modifier.focusRequester(focus), icon = Icon.Eye)
                        Chip(tr("Favoris", "Favorites"), q.favorites, { screen.query = q.copy(favorites = !q.favorites) }, icon = Icon.Heart)
                        if (App.client.hasResolutionFilter(screen.library)) {
                            Chip("4K", q.only4k, { screen.query = q.copy(only4k = !q.only4k) })
                            Chip("HDR", q.onlyHdr, { screen.query = q.copy(onlyHdr = !q.onlyHdr) })
                        }
                    }
                    FilterSection(tr("Note minimale", "Minimum rating")) {
                        Chip(tr("Toutes", "Any"), q.minRating == null, { screen.query = q.copy(minRating = null) })
                        for (rating in RATINGS) Chip("$rating+", q.minRating == rating, { screen.query = q.copy(minRating = rating) })
                    }
                    if (filters.years.isNotEmpty()) {
                        FilterSection(tr("Décennie", "Decade")) {
                            Chip(tr("Toutes", "All"), q.decade == null, { screen.query = q.withDecade(null) })
                            for (decade in filters.decades) {
                                Chip(decadeLabel(decade), q.decade == decade, { screen.query = q.withDecade(decade) })
                            }
                        }
                        // the years of the chosen decade, to narrow it down (pressed again: all of it)
                        val years = q.decade?.let(filters::yearsOf).orEmpty()
                        if (years.size > 1) {
                            FlowRow(
                                Modifier.padding(top = 10.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                for (year in years) {
                                    Chip("$year", q.year == year, { screen.query = q.copy(year = year.takeIf { q.year != year }) })
                                }
                            }
                        }
                    }
                    if (filters.genres.isNotEmpty()) {
                        FilterSection("Genres") {
                            for (genre in filters.genres) Chip(genreLabel(genre), genre in q.genres, { screen.query = q.toggleGenre(genre) })
                        }
                    }
                }
            }
        }
    }
}

/** Sort and its direction, then the button of the filters, with the number of those in use. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Toolbar(screen: LibraryScreen) {
    // a playlist keeps its own order: nothing to sort nor to filter (the line stays, the
    // grid counts it in `HEADER_LINES`)
    if (screen.library.kind == "Playlist") return Box(Modifier.height(6.dp))
    val q = screen.query
    // (the first chip takes the focus when the grid is empty: nothing else to focus)
    val first = if (screen.items.isEmpty() && screen.total == 0) {
        Modifier.screenFocus(screen, "sort|Name", default = true, row = "toolbar")
    } else {
        Modifier.screenFocus(screen, "sort|Name", row = "toolbar")
    }
    // (on two lines when the direction is a long one)
    FlowRow(
        // (from the posters: the chip left last, or the first one)
        Modifier.padding(bottom = 24.dp).entersOn(screen) { listOfNotNull(screen.lastInRow["toolbar"], "sort|Name") }.focusGroup(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        itemVerticalAlignment = Alignment.CenterVertically,
    ) {
        Txt(tr("Trier par", "Sort by"), Modifier.padding(end = 4.dp), size = 12.sp, color = T2, weight = FontWeight.SemiBold)
        for (sort in Sort.entries) {
            Chip(
                sortLabel(sort),
                q.sort == sort,
                // (random order: another click shuffles again)
                { screen.query = q.copy(sort = sort, reversed = false, shuffle = if (sort == Sort.Random) q.shuffle + 1 else 0) },
                if (sort == Sort.Name) first else Modifier.screenFocus(screen, "sort|$sort", row = "toolbar"),
            )
        }
        val direction = when (q.sort) {
            Sort.Name -> if (q.reversed) "Z → A" else "A → Z"
            Sort.DateAdded, Sort.Year -> if (q.reversed) tr("Anciens d'abord", "Oldest first") else tr("Récents d'abord", "Newest first")
            Sort.Rating -> if (q.reversed) tr("Moins bons d'abord", "Lowest rated first") else tr("Meilleurs d'abord", "Best rated first")
            Sort.Runtime -> if (q.reversed) tr("Courts d'abord", "Shortest first") else tr("Longs d'abord", "Longest first")
            Sort.Random -> null
        }
        if (direction != null) Chip(direction, false, { screen.query = q.copy(reversed = !q.reversed) }, Modifier.screenFocus(screen, "reverse", row = "toolbar"), icon = Icon.Sort)
        Chip(
            tr("Filtres", "Filters"),
            false,
            { openFilters(screen) },
            // (`version`: takes the focus back when the panel closes)
            Modifier.screenFocus(screen, FILTERS_KEY, version = screen.filtersOpen, row = "toolbar"),
            icon = Icon.Filter,
            badge = q.activeFilterCount,
        )
    }
}

private fun sortLabel(sort: Sort): String = when (sort) {
    Sort.Name -> tr("Nom", "Name")
    Sort.DateAdded -> tr("Date d'ajout", "Date added")
    Sort.Year -> tr("Année", "Year")
    Sort.Rating -> tr("Note", "Rating")
    Sort.Runtime -> tr("Durée", "Runtime")
    Sort.Random -> tr("Aléatoire", "Random")
}

/** Row of the people found by a search, above the titles. */
@Composable
private fun PeopleRow(screen: SearchScreen) {
    val state = rememberLazyListState()
    Column(Modifier.padding(bottom = 6.dp)) {
        SectionTitle(tr("Personnes", "People"), Modifier.padding(bottom = 12.dp))
        MinimalScroll(top = 8.dp, bottom = 8.dp) { LazyRow(Modifier.entersOn(screen) { screen.entryOf("person", state) }, state, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            items(screen.people, key = { it.id }) { person ->
                PersonCard(person, Modifier.screenFocus(screen, "person|${person.id}", row = "person")) { App.open(PersonScreen(person)) }
            }
        } }
    }
}

/** Row of the lines of films and episodes found by a search, above the titles. */
@Composable
private fun QuotesRow(screen: SearchScreen) {
    Column(Modifier.padding(bottom = 6.dp)) {
        SectionTitle(quotesLabel(), Modifier.padding(bottom = 12.dp))
        MinimalScroll(top = 8.dp, bottom = 8.dp) {
            LazyRow(Modifier.entersOn(screen) { screen.entryOf("quote", screen.quoteRow) }, screen.quoteRow, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                items(screen.quotes, key = { it.key }) { quote ->
                    QuoteCard(quote, screen.quoteItems[quote.itemId], Modifier.screenFocus(screen, "quote|${quote.key}", row = "quote")) { App.openQuote(quote) }
                }
            }
        }
    }
}

/** Picture of the title (`item`, once known) with the time of the line, then the line and where it is from. */
@Composable
private fun QuoteCard(quote: Quote, item: Item?, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val shape = RoundedCornerShape(10.dp)
    val url = remember(item) { item?.let { App.client.landscapeUrl(it) } }
    // (not enlarged: the row would cut the edges of the first card)
    Focusable(onClick, modifier, shape, scale = 1f, clipContent = false) { focused ->
        Row(
            Modifier.width(QUOTE_W).background(if (focused) S3 else S1, shape).padding(8.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(QUOTE_IMAGE_W, QUOTE_IMAGE_W * 9 / 16)) {
                CardImage(url)
                Box(
                    Modifier.align(Alignment.BottomEnd).padding(6.dp)
                        .background(Color(0xCC000000), RoundedCornerShape(50)).padding(horizontal = 7.dp, vertical = 2.dp),
                ) {
                    Txt(quote.timecode, size = 11.sp, weight = FontWeight.Bold, maxLines = 1)
                }
            }
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                Txt(quoted(quote.line), size = 14.sp, weight = FontWeight.SemiBold, maxLines = 2, lineHeight = 18.sp)
                Txt(quote.title, size = 12.sp, color = T2, weight = FontWeight.Medium, maxLines = 1)
                quote.seriesName?.let { Txt(it, size = 12.sp, color = if (focused) T2 else T3, maxLines = 1) }
            }
        }
    }
}

private val QUOTE_W = 380.dp
private val QUOTE_IMAGE_W = 152.dp

/** Lines asked for by a search. */
private const val QUOTES = 16

/**
 * The lines holding `term`, then the pictures of their titles. An extra of the page: without
 * the plugin, or when it fails, there is nothing to see. `again`: same text as the last time.
 */
private suspend fun searchQuotes(screen: SearchScreen, term: String, again: Boolean) {
    val client = App.client
    val quotes = try {
        if (App.hasQuotes()) client.searchQuotes(term, QUOTES) else emptyList()
    } catch (e: JellyfinException) {
        // (those of the previous text would pass for this one's)
        if (again) screen.quotes else emptyList()
    }
    screen.quotes = quotes
    if (quotes.isEmpty()) return
    if (!again) {
        screen.quoteRow.requestScrollToItem(0)
        // (the grid holds on to its first poster: the row above it would stay hidden. Not
        // once the user has gone down to the results: they would move under the focus)
        if (screen.focusKey == "field") screen.grid.requestScrollToItem(0)
    }
    val ids = quotes.map { it.itemId }.distinct()
    val items = try {
        client.items(ids)
    } catch (e: JellyfinException) {
        return // (the lines are there, without their pictures)
    }
    screen.quoteItems = ids.mapNotNull { id -> items.firstOrNull { sameId(it.id, id) }?.let { id to it } }.toMap()
}

@Composable
fun Search(screen: SearchScreen) {
    var failure by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableIntStateOf(0) }
    val field = remember { FocusRequester() }
    // (asked while the user types: the first search does not wait for the answer)
    LaunchedEffect(Unit) { App.hasQuotes() }
    // the search starts once typing pauses
    LaunchedEffect(screen.term, retry) {
        val term = screen.term.trim()
        if (term.length < 2) {
            screen.results = emptyList()
            screen.people = emptyList()
            screen.quotes = emptyList()
            screen.quoteItems = emptyMap()
            screen.searched = ""
            screen.searching = false
            failure = null
            return@LaunchedEffect
        }
        delay(350)
        failure = null
        screen.searching = true
        // (page shown again: same text, it keeps its scroll position)
        val again = screen.searched == term
        screen.searched = term
        // titles, people and lines, each shown as soon as it arrives
        coroutineScope {
            launch {
                attempt({
                    failure = it
                    // (those of the previous text would pass for this one's)
                    if (!again) screen.people = emptyList()
                }) {
                    screen.people = App.client.searchPeople(term, 20)
                    // (the grid holds on to its first poster: the row above it would stay hidden)
                    if (!again && screen.grid.firstVisibleItemIndex <= 1) screen.grid.requestScrollToItem(0)
                }
            }
            launch {
                attempt({
                    failure = it
                    if (!again) screen.results = emptyList()
                }) {
                    screen.results = App.client.search(term, 60)
                    if (!again) screen.grid.requestScrollToItem(0)
                }
            }
            launch { searchQuotes(screen, term, again) }
        }
        screen.searching = false
    }

    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().padding(start = RAIL_W)) {
            Column(Modifier.padding(start = PAGE_X, end = EDGE, bottom = 20.dp)) {
                PageTitle(null, tr("Rechercher", "Search"), null)
                Field(
                    screen.term,
                    { screen.term = it },
                    tr("Film, série, épisode, acteur ou réalisateur", "Movie, series, episode, actor or director"),
                    Modifier.width(460.dp).focusRequester(field).screenFocus(screen, "field", default = true),
                    icon = Icon.Search,
                )
            }
            val retryButton: @Composable () -> Unit = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Txt(tr("Recherche impossible : $failure", "Search failed: $failure"), size = 16.sp, color = ERR)
                    PillButton(
                        tr("Réessayer", "Retry"),
                        {
                            // (the button goes: the focus returns to the field)
                            runCatching { field.requestFocus() }
                            failure = null
                            screen.searching = true
                            retry++
                        },
                        icon = Icon.Retry,
                    )
                }
            }
            when {
                // (the results appear while typing: the focus stays in the field)
                screen.results.isNotEmpty() || screen.people.isNotEmpty() || screen.quotes.isNotEmpty() ->
                    PosterGrid(screen, screen.grid, screen.results, takesFocus = false, withKind = true) {
                        // (titles or people only: the other request failed)
                        if (failure != null) fullLine("failure") { Box(Modifier.padding(bottom = 16.dp)) { retryButton() } }
                        if (screen.people.isNotEmpty()) fullLine("people") { PeopleRow(screen) }
                        if (screen.quotes.isNotEmpty()) fullLine("quotes") { QuotesRow(screen) }
                    }
                screen.searching -> Box(Modifier.fillMaxSize(), Alignment.TopCenter) { Spinner(Modifier.padding(top = 40.dp)) }
                failure != null -> Box(Modifier.fillMaxSize().padding(top = 40.dp), Alignment.TopCenter) { retryButton() }
                screen.term.trim().length >= 2 -> Notice(tr("Aucun résultat pour « ${screen.term.trim()} ».", "No result for “${screen.term.trim()}”."))
                else -> Notice(tr("Saisis au moins deux lettres.", "Type at least two letters."))
            }
        }
        SideNav(NavPlace.Search)
    }
}
