// A library (films, series…) as a grid of posters, and the search page.
package app.lantern.tv.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyGridState
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.LibraryScreen
import app.lantern.tv.Screen
import app.lantern.tv.SearchScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueVersion
import app.lantern.tv.jellyfin.Item
import kotlinx.coroutines.delay

/** Posters are loaded page by page, as the grid is scrolled. */
private const val PAGE = 120

/** `takesFocus`: the first poster gets the focus when nothing of the screen had it. */
@Composable
private fun PosterGrid(screen: Screen, state: LazyGridState, items: List<Item>, takesFocus: Boolean = true) {
    LazyVerticalGrid(
        columns = GridCells.Fixed(7),
        state = state,
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = EDGE, end = EDGE, top = 10.dp, bottom = 40.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        itemsIndexed(items, key = { _, it -> it.id }) { index, item ->
            Box(contentAlignment = Alignment.Center) {
                PosterCard(item, Modifier.screenFocus(screen, item.id, default = takesFocus && index == 0)) { openItem(item) }
            }
        }
    }
}

@Composable
fun Library(screen: LibraryScreen) {
    suspend fun loadMore() {
        if (screen.loading || (screen.total >= 0 && screen.items.size >= screen.total)) return
        screen.loading = true
        attempt({ screen.error = it }) {
            val page = App.client.library(screen.library, screen.items.size, PAGE)
            screen.total = page.totalRecordCount
            val known = screen.items.mapTo(HashSet()) { it.id }
            screen.items += page.items.filterNot { it.id in known }
            if (page.items.isEmpty()) screen.total = screen.items.size
        }
        screen.loading = false
    }

    // catalogue changed (playback ended, app back to the front, every minute): the
    // posters already shown are reloaded in place, new titles appear where they belong
    LaunchedEffect(catalogueVersion) {
        if (screen.items.isEmpty() || screen.loading) return@LaunchedEffect
        attempt {
            val page = App.client.library(screen.library, 0, maxOf(screen.items.size, PAGE))
            screen.total = page.totalRecordCount
            if (page.items != screen.items.toList()) {
                screen.items.clear()
                screen.items += page.items
            }
        }
    }

    LaunchedEffect(screen) {
        if (screen.items.isEmpty()) loadMore()
        // next page when the end of the loaded posters comes close
        snapshotFlow { screen.grid.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }
            .collect { last -> if (last >= screen.items.size - 28) loadMore() }
    }

    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.padding(start = EDGE, end = EDGE, top = 26.dp, bottom = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.Bottom,
        ) {
            Txt(screen.library.name, size = 24.sp, weight = FontWeight.ExtraBold)
            if (screen.total >= 0) {
                Txt(if (screen.total > 1) "${screen.total} titres" else "${screen.total} titre", size = 13.sp, color = T3, modifier = Modifier.padding(bottom = 3.dp))
            }
        }
        when {
            screen.items.isNotEmpty() -> PosterGrid(screen, screen.grid, screen.items)
            screen.error != null -> Notice("Chargement impossible : ${screen.error}", error = true)
            screen.total == 0 -> Notice("Cette bibliothèque est vide.")
            else -> Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
        }
    }
}

@Composable
fun Search(screen: SearchScreen) {
    // the search starts once typing pauses
    LaunchedEffect(screen.term) {
        val term = screen.term.trim()
        if (term.length < 2) {
            screen.results = emptyList()
            return@LaunchedEffect
        }
        delay(350)
        screen.searching = true
        attempt { screen.results = App.client.search(term, 56) }
        screen.searching = false
    }

    Column(Modifier.fillMaxSize()) {
        Row(
            Modifier.padding(start = EDGE, end = EDGE, top = 26.dp, bottom = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Txt("Recherche", size = 24.sp, weight = FontWeight.ExtraBold)
            Field(screen.term, { screen.term = it }, "Titre d'un film ou d'une série", Modifier.width(420.dp).screenFocus(screen, "field", default = true))
        }
        when {
            // (the results appear while typing: the focus stays in the field)
            screen.results.isNotEmpty() -> PosterGrid(screen, screen.grid, screen.results, takesFocus = false)
            screen.searching -> Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
            screen.term.trim().length >= 2 -> Notice("Aucun résultat.")
            else -> Notice("Saisis au moins deux lettres.")
        }
    }
}
