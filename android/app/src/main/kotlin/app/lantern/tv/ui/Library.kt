// A library (films, series…) as a grid of posters, with its sort and filters (as on the
// desktop), and the search page. Both keep the side navigation on their left.
package app.lantern.tv.ui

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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyGridScope
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusRestorer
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
import app.lantern.tv.jellyfin.Sort
import app.lantern.tv.jellyfin.decadeLabel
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
    header: LazyGridScope.() -> Unit = {},
) {
    // Up and down keep the column: the system's own search lands on the first poster of a
    // row not laid out yet. The posters laid out register here.
    val requesters = remember(items) { HashMap<Int, FocusRequester>() }
    var focused by remember { mutableIntStateOf(-1) }
    val scope = rememberCoroutineScope()
    val rowGap = with(LocalDensity.current) { 20.dp.toPx() }

    fun moveTo(target: Int, down: Boolean) {
        val now = requesters[target]
        if (now != null && runCatching { now.requestFocus() }.getOrDefault(false)) return
        // row not laid out: scroll by one row, then focus the poster once it is there
        val height = state.layoutInfo.visibleItemsInfo.firstOrNull { it.key == items.getOrNull(focused)?.id }?.size?.height ?: return
        scope.launch {
            state.animateScrollBy((height + rowGap) * if (down) 1 else -1)
            withFrameNanos { }
            requesters[target]?.let { r -> runCatching { r.requestFocus() } }
        }
    }

    fun columnKey(event: KeyEvent): Boolean {
        if (event.type != KeyEventType.KeyDown || focused < 0) return false
        val target = when (event.key) {
            Key.DirectionDown -> {
                val below = focused + COLUMNS
                when {
                    below < items.size -> below
                    // last row shorter: its last poster
                    focused / COLUMNS < (items.size - 1) / COLUMNS -> items.size - 1
                    else -> return false
                }
            }
            // (from the first row, up leaves for the toolbar)
            Key.DirectionUp -> (focused - COLUMNS).takeIf { it >= 0 } ?: return false
            else -> return false
        }
        moveTo(target, event.key == Key.DirectionDown)
        return true
    }

    MinimalScroll { LazyVerticalGrid(
        columns = GridCells.Fixed(COLUMNS),
        state = state,
        modifier = Modifier.fillMaxSize().focusRestorer().onPreviewKeyEvent { columnKey(it) },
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
            Box(contentAlignment = Alignment.TopCenter) {
                PosterCard(
                    item,
                    Modifier
                        .focusRequester(requester)
                        .onFocusChanged { if (it.isFocused) focused = index else if (focused == index) focused = -1 }
                        .screenFocus(screen, item.id, default = takesFocus && index == 0),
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
    suspend fun loadMore() {
        val query = screen.query
        if (screen.loading || (screen.total >= 0 && screen.items.size >= screen.total)) return
        screen.loading = true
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

    /** Loads again every poster loaded so far: titles were added, removed or moved. */
    suspend fun reloadAll(query: LibraryQuery) {
        while (screen.loading) delay(50)
        if (screen.query != query) return
        screen.loading = true
        try {
            val page = App.client.library(screen.library, 0, maxOf(screen.items.size, query.pageSize(PAGE)), query)
            if (screen.query != query) return
            screen.stale.clear()
            screen.total = page.totalRecordCount
            screen.items.clear()
            screen.items += page.items
        } finally {
            screen.loading = false
        }
    }

    /** Loads again, in place, the posters on screen that date from before the last change. */
    suspend fun refreshShown() {
        if (screen.refreshing) return
        screen.refreshing = true
        try {
            while (true) {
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

    // first page, and again from the start when the sort or a filter changes (the page
    // shown again after another one keeps its posters and its scroll position)
    LaunchedEffect(screen.query) {
        if (screen.items.isNotEmpty() && screen.loadedQuery == screen.query) return@LaunchedEffect
        screen.loadedQuery = screen.query
        screen.items.clear()
        screen.stale.clear()
        screen.total = -1
        screen.error = null
        // (a page of the previous query finishing: it is dropped)
        while (screen.loading) delay(50)
        loadMore()
    }

    LaunchedEffect(screen) {
        if (App.views.any { it.id == screen.library.id }) App.rememberLibrary(screen.library.id)
        if (screen.filters == null) attempt { screen.filters = App.client.libraryFilters(screen.library) }
        // next page when the end of the loaded posters comes close
        snapshotFlow { screen.grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }
            .collect { last -> if (last >= screen.items.size - 28) loadMore() }
    }
    LaunchedEffect(screen) {
        snapshotFlow { screen.grid.firstVisibleItemIndex }.collect { if (screen.stale.isNotEmpty()) refreshShown() }
    }

    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().padding(start = RAIL_W)) {
            val count = screen.total.takeIf { it >= 0 }?.let(::titleCount)
            val header: LazyGridScope.() -> Unit = {
                fullLine("title") { PageTitle(libraryIcon(screen.library), screen.library.name, count) }
                fullLine("toolbar") { Toolbar(screen) }
            }
            // (shown even when empty: the toolbar stays reachable, a filter may leave nothing)
            PosterGrid(screen, screen.grid, screen.items, header = header)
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
            BackHandler(enabled = App.stack.lastOrNull() === screen) { closeFilters(screen) }
            FiltersPanel(screen)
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

private fun closeFilters(screen: LibraryScreen) {
    // the focus goes back to the button (see `screenFocus`)
    screen.focusKey = FILTERS_KEY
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
private fun FiltersPanel(screen: LibraryScreen) {
    val q = screen.query
    val filters = screen.filters ?: QueryFilters()
    val focus = remember { FocusRequester() }
    // (again when the screen comes back from under the player)
    LaunchedEffect(screen.returns) {
        if (App.stack.lastOrNull() === screen) runCatching { focus.requestFocus() }
    }

    Box(Modifier.fillMaxSize().background(Brush.horizontalGradient(0.4f to Color.Transparent, 1f to Color(0x99000000)))) {
        Column(
            Modifier
                .align(Alignment.CenterEnd)
                .padding(24.dp)
                .width(430.dp)
                .fillMaxHeight()
                .background(S1.copy(alpha = 0.97f), RoundedCornerShape(14.dp))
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
                Chip(tr("Réinitialiser les filtres", "Reset filters"), false, { screen.query = screen.query.withoutFilters() }, icon = Icon.Retry)
                Chip(tr("Fermer", "Close"), false, { closeFilters(screen) })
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
        Modifier.screenFocus(screen, "sort|Name", default = true)
    } else {
        Modifier.screenFocus(screen, "sort|Name")
    }
    // (on two lines when the direction is a long one)
    FlowRow(
        Modifier.padding(bottom = 24.dp),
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
                if (sort == Sort.Name) first else Modifier.screenFocus(screen, "sort|$sort"),
            )
        }
        val direction = when (q.sort) {
            Sort.Name -> if (q.reversed) "Z → A" else "A → Z"
            Sort.DateAdded, Sort.Year -> if (q.reversed) tr("Anciens d'abord", "Oldest first") else tr("Récents d'abord", "Newest first")
            Sort.Rating -> if (q.reversed) tr("Moins bons d'abord", "Lowest rated first") else tr("Meilleurs d'abord", "Best rated first")
            Sort.Runtime -> if (q.reversed) tr("Courts d'abord", "Shortest first") else tr("Longs d'abord", "Longest first")
            Sort.Random -> null
        }
        if (direction != null) Chip(direction, false, { screen.query = q.copy(reversed = !q.reversed) }, Modifier.screenFocus(screen, "reverse"), icon = Icon.Sort)
        Chip(
            tr("Filtres", "Filters"),
            false,
            { openFilters(screen) },
            // (`version`: takes the focus back when the panel closes)
            Modifier.screenFocus(screen, FILTERS_KEY, version = screen.filtersOpen),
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
    Column(Modifier.padding(bottom = 6.dp)) {
        SectionTitle(tr("Personnes", "People"), Modifier.padding(bottom = 12.dp))
        MinimalScroll(top = 8.dp, bottom = 8.dp) { LazyRow(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
            items(screen.people, key = { it.id }) { person ->
                PersonCard(person, Modifier.screenFocus(screen, "person|${person.id}")) { App.open(PersonScreen(person)) }
            }
        } }
    }
}

@Composable
fun Search(screen: SearchScreen) {
    // the search starts once typing pauses
    LaunchedEffect(screen.term) {
        val term = screen.term.trim()
        if (term.length < 2) {
            screen.results = emptyList()
            screen.people = emptyList()
            screen.searched = ""
            screen.searching = false
            return@LaunchedEffect
        }
        delay(350)
        screen.searching = true
        // (page shown again: same text, it keeps its scroll position)
        val again = screen.searched == term
        screen.searched = term
        // titles and people, each shown as soon as it arrives
        coroutineScope {
            launch {
                attempt {
                    screen.people = App.client.searchPeople(term, 20)
                    // (the grid holds on to its first poster: the row above it would stay hidden)
                    if (!again && screen.grid.firstVisibleItemIndex <= 1) screen.grid.requestScrollToItem(0)
                }
            }
            launch {
                attempt {
                    screen.results = App.client.search(term, 60)
                    if (!again) screen.grid.requestScrollToItem(0)
                }
            }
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
                    Modifier.width(460.dp).screenFocus(screen, "field", default = true),
                    icon = Icon.Search,
                )
            }
            when {
                // (the results appear while typing: the focus stays in the field)
                screen.results.isNotEmpty() || screen.people.isNotEmpty() ->
                    PosterGrid(screen, screen.grid, screen.results, takesFocus = false, withKind = true) {
                        if (screen.people.isNotEmpty()) fullLine("people") { PeopleRow(screen) }
                    }
                screen.searching -> Box(Modifier.fillMaxSize(), Alignment.TopCenter) { Spinner(Modifier.padding(top = 40.dp)) }
                screen.term.trim().length >= 2 -> Notice(tr("Aucun résultat pour « ${screen.term.trim()} ».", "No result for “${screen.term.trim()}”."))
                else -> Notice(tr("Saisis au moins deux lettres.", "Type at least two letters."))
            }
        }
        SideNav(NavPlace.Search)
    }
}
