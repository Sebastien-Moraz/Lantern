// Home page: the libraries, then rows of cards ("Reprendre", "À suivre", latest
// additions). The upper part of the screen describes the card that has the focus.
package app.lantern.tv.ui

import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.BringIntoViewSpec
import androidx.compose.foundation.gestures.LocalBringIntoViewSpec
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.DetailScreen
import app.lantern.tv.HomeData
import app.lantern.tv.HomeRow
import app.lantern.tv.HomeScreen
import app.lantern.tv.LibraryScreen
import app.lantern.tv.PlayerScreen
import app.lantern.tv.SearchScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueVersion
import app.lantern.tv.jellyfin.Item
import coil3.compose.AsyncImage
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

/** Loads the rows of the home page (all requests at the same time). */
private suspend fun loadHome(): HomeData = coroutineScope {
    val client = App.client
    val views = async { client.views() }
    val resume = async { client.resume(12) }
    val nextUp = async { client.nextUp(12) }
    val libraries = views.await().filter { it.collectionType in setOf("movies", "tvshows") }
    val latest = libraries.map { lib -> lib to async { client.latest(lib.id, 16) } }
    val rows = buildList {
        add(HomeRow("resume", "Reprendre", resume.await(), landscape = true))
        add(HomeRow("nextup", "À suivre", nextUp.await(), landscape = true))
        for ((lib, items) in latest) {
            add(HomeRow("latest-${lib.id}", "Derniers ajouts · ${lib.name}", items.await(), landscape = false))
        }
    }.filter { it.items.isNotEmpty() }
    HomeData(views.await(), rows)
}

/** What pressing OK on a card does: plays an episode or a film in progress, opens the rest. */
fun openItem(item: Item, play: Boolean = false) {
    if (item.isPlayable && (play || item.kind == "Episode")) {
        App.open(PlayerScreen(item.id, null))
    } else {
        App.open(DetailScreen(item.id))
    }
}

@OptIn(androidx.compose.foundation.ExperimentalFoundationApi::class)
@Composable
fun Home(screen: HomeScreen) {
    var focused by remember { mutableStateOf<Item?>(null) }
    LaunchedEffect(catalogueVersion) {
        attempt({ screen.error = it }) {
            val data = loadHome()
            // the focused card may be gone (item finished): the first card takes over
            val keys = data.rows.flatMap { r -> r.items.map { "${r.key}|${it.id}" } } + data.views.map { "lib|${it.id}" }
            if (screen.focusKey !in keys + listOf("search", "signout")) screen.focusKey = null
            screen.error = null
            screen.data = data
        }
    }

    val data = screen.data
    if (data == null) {
        screen.error?.let { Notice("Chargement impossible : $it", error = true) } ?: Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
        return
    }

    Box(Modifier.fillMaxSize()) {
        Backdrop(focused)
        Column(Modifier.fillMaxSize()) {
            TopBar(screen, data)
            Hero(focused, Modifier.height(168.dp))
            if (data.rows.isEmpty()) {
                Notice("Rien à afficher pour l'instant : choisis une bibliothèque.")
            }
            // the row of the focused card is kept at the top of the list: its cards sit
            // just under its title, whatever the direction the focus came from
            val rowSpec = LocalBringIntoViewSpec.current
            val cardTop = with(LocalDensity.current) { 38.dp.toPx() }
            val pinned = remember(cardTop) {
                object : BringIntoViewSpec {
                    override fun calculateScrollDistance(offset: Float, size: Float, containerSize: Float) = offset - cardTop
                }
            }
            CompositionLocalProvider(LocalBringIntoViewSpec provides pinned) {
                LazyColumn(state = screen.list, contentPadding = PaddingValues(bottom = 400.dp), modifier = Modifier.fillMaxSize()) {
                    itemsIndexed(data.rows, key = { _, r -> r.key }) { index, row ->
                        CompositionLocalProvider(LocalBringIntoViewSpec provides rowSpec) {
                            CardRow(screen, data, row, default = index == 0) { item -> focused = item }
                        }
                    }
                }
            }
        }
    }
}

/** Backdrop of the focused item, in the upper right part, fading into the page. */
@Composable
private fun Backdrop(item: Item?) {
    Box(Modifier.fillMaxSize()) {
        Crossfade(item?.let { App.client.backdropUrl(it) }, animationSpec = tween(350), label = "backdrop") { url ->
            Box(Modifier.fillMaxSize()) {
                if (url != null) {
                    AsyncImage(
                        url,
                        null,
                        Modifier.align(Alignment.TopEnd).fillMaxWidth(0.68f).height(330.dp),
                        contentScale = ContentScale.Crop,
                        alignment = Alignment.TopCenter,
                    )
                }
            }
        }
        Box(
            Modifier
                .align(Alignment.TopEnd)
                .fillMaxWidth(0.68f)
                .height(331.dp)
                .background(Brush.horizontalGradient(0f to BG, 0.55f to BG.copy(alpha = 0.35f), 1f to Color.Transparent)),
        )
        Box(
            Modifier
                .align(Alignment.TopEnd)
                .fillMaxWidth()
                .height(331.dp)
                .background(Brush.verticalGradient(0f to BG.copy(alpha = 0.45f), 0.3f to Color.Transparent, 0.62f to BG.copy(alpha = 0.5f), 1f to BG)),
        )
    }
}

@Composable
private fun TopBar(screen: HomeScreen, data: HomeData) {
    Row(
        Modifier.fillMaxWidth().padding(start = EDGE, end = EDGE, top = 22.dp, bottom = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Txt("Lantern", size = 20.sp, weight = FontWeight.ExtraBold, color = LANTERN)
        Spacer(Modifier.width(14.dp))
        for (lib in data.views) {
            PillButton(lib.name, { App.open(LibraryScreen(lib)) }, Modifier.screenFocus(screen, "lib|${lib.id}", default = data.rows.isEmpty() && lib == data.views.first()))
        }
        PillButton("Recherche", { App.open(SearchScreen()) }, Modifier.screenFocus(screen, "search"))
        Spacer(Modifier.weight(1f))
        Txt(App.client.session.userName, size = 13.sp, color = T3)
        PillButton("Déconnexion", {
            val client = App.client
            App.scope.launch { client.logout() }
            App.signOut()
        }, Modifier.screenFocus(screen, "signout"))
    }
}

/** Title, facts and overview of the focused card. */
@Composable
private fun Hero(item: Item?, modifier: Modifier) {
    Column(modifier.fillMaxWidth().padding(horizontal = EDGE), verticalArrangement = Arrangement.Center) {
        if (item == null) return@Column
        val logo = App.client.logoUrl(item)
        val title = item.seriesName ?: item.name
        if (logo != null) {
            AsyncImage(logo, title, Modifier.height(64.dp).width(300.dp), contentScale = ContentScale.Fit, alignment = Alignment.CenterStart)
        } else {
            Txt(title, size = 30.sp, weight = FontWeight.ExtraBold, maxLines = 1)
        }
        Spacer(Modifier.height(8.dp))
        MetaLine(
            buildList {
                if (item.kind == "Episode") {
                    item.episodeCode?.let { add(it) }
                    add(item.name)
                }
                item.productionYear?.let { add("$it") }
                item.runtimeSecs?.let { add(fmtRuntime(it)) }
                if (item.kind == "Series") item.childCount?.let { add(if (it > 1) "$it saisons" else "1 saison") }
                addAll(item.genres.take(2))
            },
        )
        item.overview?.takeIf { it.isNotBlank() }?.let {
            Spacer(Modifier.height(6.dp))
            Txt(it, Modifier.fillMaxWidth(0.52f), size = 13.sp, color = T2, maxLines = 3, lineHeight = 18.sp)
        }
    }
}

@Composable
private fun CardRow(screen: HomeScreen, data: HomeData, row: HomeRow, default: Boolean, onFocus: (Item) -> Unit) {
    Column(Modifier.padding(bottom = 18.dp)) {
        Txt(row.title, Modifier.padding(start = EDGE, bottom = 10.dp, top = 4.dp), size = 15.sp, weight = FontWeight.SemiBold, color = T1)
        LazyRow(
            state = screen.rows.getOrPut(row.key) { LazyListState() },
            contentPadding = PaddingValues(horizontal = EDGE),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            itemsIndexed(row.items, key = { _, it -> it.id }) { index, item ->
                val focus = Modifier.screenFocus(screen, "${row.key}|${item.id}", default = default && index == 0, version = data)
                if (row.landscape) {
                    val (title, sub) = if (item.kind == "Episode") {
                        (item.seriesName ?: item.name) to "${item.episodeCode.orEmpty()} · ${item.name}"
                    } else {
                        item.name to item.productionYear?.toString()
                    }
                    LandscapeCard(item, title, sub, focus, onFocus = { onFocus(item) }) { openItem(item, play = true) }
                } else {
                    PosterCard(item, focus, onFocus = { onFocus(item) }) { openItem(item) }
                }
            }
        }
    }
}
