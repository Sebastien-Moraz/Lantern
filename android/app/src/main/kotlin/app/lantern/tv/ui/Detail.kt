// Page of a film or a series, laid out as on the desktop: the poster beside the title,
// facts, genres, overview and playback buttons; for a series, its seasons as tabs and
// the list of its episodes. The whole page scrolls as the focus goes down.
package app.lantern.tv.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.runtime.remember
import coil3.request.transformations
import coil3.request.ImageRequest
import coil3.compose.LocalPlatformContext
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.DetailScreen
import app.lantern.tv.PersonScreen
import app.lantern.tv.PlayerScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueChanged
import app.lantern.tv.catalogueStale
import app.lantern.tv.catalogueVersion
import app.lantern.tv.episodeCount
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.Lang
import app.lantern.tv.jellyfin.TechRow
import app.lantern.tv.jellyfin.techRows
import app.lantern.tv.jellyfin.versionLabels
import app.lantern.tv.seasonCount
import app.lantern.tv.tr
import app.lantern.tv.unwatchedCount
import coil3.compose.AsyncImage
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

private val DETAIL_POSTER_W = 168.dp

@Composable
fun Detail(screen: DetailScreen) {
    var tries by remember { mutableIntStateOf(0) }
    LaunchedEffect(catalogueVersion, tries) {
        val version = catalogueVersion
        // (back from another page, and nothing has changed since)
        if (screen.item != null && screen.loadedVersion == version) return@LaunchedEffect
        attempt({ screen.error = it }) {
            val client = App.client
            val item = client.item(screen.itemId)
            if (item.kind != "Series") {
                screen.item = item
            } else {
                val previousNext = screen.nextUp?.seasonId
                // before the page shows: the play button, made from them, is the one to get
                // the focus (otherwise the favorite button, there first, had it)
                coroutineScope {
                    val nextUp = async { client.seriesNextUp(item.id) }
                    val seasons = async { client.seasons(item.id) }
                    val next = nextUp.await()
                    screen.seasons = seasons.await()
                    screen.nextUp = next
                }
                // opens on the season of the next episode to watch, and follows it when it
                // moves on to the next season (unless a season was picked by hand)
                val followsNext = screen.season == null ||
                    (!screen.seasonByHand && !screen.holdSeason && screen.season == previousNext)
                screen.holdSeason = false
                val season = (if (followsNext) screen.nextUp?.seasonId else null) ?: screen.season ?: screen.seasons.firstOrNull()?.id
                screen.season = season
                // (without a next episode, the play button starts one of the season)
                if (screen.nextUp != null) screen.item = item
                if (season != null) screen.episodes = client.episodes(item.id, season)
                screen.item = item
            }
            screen.error = null
            screen.loadedVersion = version
        }
    }

    // (apart: the page does not wait for them, and does without them if they fail)
    LaunchedEffect(Unit) {
        if (screen.similar.isEmpty()) attempt { screen.similar = App.client.similar(screen.itemId, 14) }
    }

    val isFilm = screen.item?.kind == "Movie"
    LaunchedEffect(isFilm) {
        if (isFilm && screen.collections.isEmpty()) attempt { screen.collections = App.client.collectionsOf(screen.itemId) }
    }

    WarmUp(screen)

    val item = screen.item
    if (item == null) {
        screen.error?.let {
            LoadError(it) {
                screen.error = null
                tries++
            }
        } ?: Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
        return
    }

    // episode whose options are open
    var menuFor by remember { mutableStateOf<Item?>(null) }
    fun closeMenu(ep: Item) {
        // the focus goes back to the button of the episode (see `screenFocus`)
        screen.focusKey = "more|${ep.id}"
        screen.restoring = true
        menuFor = null
    }
    BackHandler(enabled = menuFor != null) { menuFor?.let(::closeMenu) }
    val scope = rememberCoroutineScope()

    Box(Modifier.fillMaxSize()) {
        // backdrop, darkened towards the text and the bottom of the page (in the image itself,
        // see `Faded`: one image to draw at each frame of a scroll instead of three layers,
        // 37 ms a frame before on the TV Streamer's graphics chip)
        App.client.backdropUrl(item)?.let {
            val context = LocalPlatformContext.current
            AsyncImage(
                remember(it) { ImageRequest.Builder(context).data(it).transformations(DETAIL_FADE).build() },
                null,
                Modifier.fillMaxSize(),
                contentScale = ContentScale.Crop,
                alignment = Alignment.TopCenter,
            )
        }

        MinimalScroll(top = 140.dp, header = screen.page) { LazyColumn(state = screen.page, modifier = Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 48.dp)) {
            item(key = "header") { Header(screen, item) }
            val tech = if (item.isPlayable) item.source(screen.sourceId)?.let(::techRows).orEmpty() else emptyList()
            if (tech.isNotEmpty()) item(key = "tech") { TechInfo(screen, tech) }
            if (item.kind == "Series") {
                if (screen.seasons.size > 1) item(key = "seasons") { SeasonTabs(screen, item) }
                val next = screen.nextUp?.id
                items(screen.episodes, key = { it.id }) { ep ->
                    EpisodeRow(screen, ep, current = ep.id == next, menuClosed = menuFor == null) {
                        screen.focusKey = "more|${ep.id}"
                        menuFor = ep
                    }
                }
            }
            if (screen.collections.isNotEmpty()) item(key = "collections") {
                CardsRow(screen, "collection", tr("Dans la collection", "In the collection")) {
                    items(screen.collections, key = { it.id }) { collection ->
                        PosterCard(collection, Modifier.screenFocus(screen, "collection|${collection.id}", row = "collection")) { openItem(collection) }
                    }
                }
            }
            if (item.cast.isNotEmpty()) item(key = "cast") {
                CardsRow(screen, "person", tr("Distribution", "Cast")) {
                    items(item.cast, key = { it.id }) { person ->
                        PersonCard(person, Modifier.screenFocus(screen, "person|${person.id}", row = "person")) { App.open(PersonScreen(person)) }
                    }
                }
            }
            if (screen.similar.isNotEmpty()) item(key = "similar") {
                CardsRow(screen, "similar", tr("Titres similaires", "Similar titles")) {
                    items(screen.similar, key = { it.id }) { other ->
                        PosterCard(other, Modifier.screenFocus(screen, "similar|${other.id}", row = "similar")) { openItem(other) }
                    }
                }
            }
        } }

        menuFor?.let { ep ->
            EpisodeMenu(
                ep,
                onPlayed = {
                    // the season on screen stays, even if the next episode moves on
                    screen.holdSeason = true
                    scope.launch {
                        attempt {
                            App.client.setPlayed(ep.id, !ep.played)
                            catalogueChanged()
                        }
                    }
                },
                onClose = { closeMenu(ep) },
            )
        }
    }
}

/** What can be done with an episode, apart from playing it with OK on its row. */
@Composable
private fun EpisodeMenu(ep: Item, onPlayed: () -> Unit, onClose: () -> Unit) {
    val resume = if (App.prefs.resume) ep.resumeSecs else 0.0
    val choices = buildList {
        add(Choice(if (resume > 1) tr("Reprendre à ${fmtTime(resume)}", "Resume at ${fmtTime(resume)}") else tr("Lire", "Play"), false) { App.open(PlayerScreen(ep.id, null)) })
        if (resume > 1) add(Choice(tr("Depuis le début", "From the beginning"), false) { App.open(PlayerScreen(ep.id, 0.0)) })
        add(Choice(if (ep.played) tr("Marquer non vu", "Mark as unwatched") else tr("Marquer vu", "Mark as watched"), false, onClick = onPlayed))
        add(Choice(tr("Fiche de l'épisode", "Episode details"), false) { App.open(DetailScreen(ep.id)) })
    }
    val number = ep.indexNumber?.let { "$it. " }.orEmpty()
    ChoiceMenu("$number${ep.name}", choices, onClose = onClose)
}

/**
 * Warms up the file the play button would start (see `Client.warmUp`), while the page is on
 * display: leaving it, or playing, cancels the reads. Not at once: a page only passed through
 * reads nothing, and its images come first.
 */
@Composable
private fun WarmUp(screen: DetailScreen) {
    val item = screen.item ?: return
    val onTop = App.stack.lastOrNull() === screen
    val target = if (item.kind == "Series") nextEpisodeOf(screen)?.id else item.id.takeIf { item.isPlayable }
    LaunchedEffect(target, screen.sourceId, onTop) {
        if (target == null || !onTop) return@LaunchedEffect
        delay(900)
        attempt {
            // (an episode of the series page comes without its files)
            val full = if (item.id == target) item else App.client.playerItem(target).also { screen.nextFiles = it }
            App.client.warmUp(full, if (App.prefs.resume) full.resumeSecs else 0.0, screen.sourceId)
        }
    }
}

/**
 * The title `id` with its files if the page has them, for the player not to ask again. Not
 * while the page is out of date: its resume position would be too.
 */
private fun known(screen: DetailScreen, id: String): Item? {
    if (catalogueStale || screen.loadedVersion != catalogueVersion) return null
    screen.item?.let { if (it.id == id) return it }
    // (the files do not change, the position does: the one of the page is the latest)
    return screen.nextFiles?.takeIf { it.id == id }
        ?.let { files -> nextEpisodeOf(screen)?.takeIf { it.id == id }?.let { files.copy(userData = it.userData) } }
}

/** Episode the play button of a series starts. */
private fun nextEpisodeOf(screen: DetailScreen): Item? =
    screen.nextUp ?: screen.episodes.firstOrNull { !it.played } ?: screen.episodes.firstOrNull()

/**
 * Video, audio, subtitles and file. Focusable, though pressing it does nothing: with a
 * remote, the page only scrolls to what takes the focus.
 */
@Composable
private fun TechInfo(screen: DetailScreen, rows: List<TechRow>) {
    Focusable(
        {},
        Modifier.padding(horizontal = EDGE - 12.dp).fillMaxWidth().screenFocus(screen, "tech"),
        RoundedCornerShape(10.dp),
        scale = 1f,
    ) { focused ->
        Column(
            Modifier
                .fillMaxWidth()
                .background(if (focused) S2 else Color.Transparent)
                // a thin line in the accent beside the title: the block has the focus, but nothing to press
                .drawBehind { if (focused) drawRoundRect(ACCENT, Offset(4.dp.toPx(), 14.dp.toPx()), Size(3.dp.toPx(), 18.dp.toPx()), CornerRadius(2.dp.toPx())) }
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            SectionTitle(tr("Informations techniques", "Technical information"))
            for (row in rows) {
                Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                    Txt(row.label, Modifier.width(110.dp), size = 13.sp, color = T3, weight = FontWeight.SemiBold)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        row.lines.forEach { Txt(it, size = 13.sp, color = T2, lineHeight = 19.sp) }
                    }
                }
            }
        }
    }
}

/** A title, then a row of cards that scrolls sideways. `key`: the row in the keys of its cards. */
@Composable
private fun CardsRow(screen: DetailScreen, key: String, title: String, cards: LazyListScope.() -> Unit) {
    val state = rememberLazyListState()
    Column(Modifier.padding(top = 26.dp)) {
        SectionTitle(title, Modifier.padding(start = EDGE, bottom = 12.dp))
        MinimalScroll(top = EDGE, bottom = EDGE) {
            LazyRow(
                Modifier.entersOn(screen) { screen.entryOf(key, state) },
                state,
                contentPadding = PaddingValues(horizontal = EDGE),
                horizontalArrangement = Arrangement.spacedBy(16.dp),
                content = cards,
            )
        }
    }
}

/** Opens a trailer in the app that plays it (YouTube). */
private fun openTrailer(context: Context, url: String) {
    try {
        context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
    } catch (e: ActivityNotFoundException) {
        Toast.makeText(context, tr("Aucune application pour lire la bande-annonce (YouTube)", "No app to play the trailer (YouTube)"), Toast.LENGTH_LONG).show()
    }
}

/** Poster, then title (its logo when there is one), facts, genres, overview, buttons. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Header(screen: DetailScreen, item: Item) {
    Row(
        Modifier.fillMaxWidth().padding(start = EDGE, end = EDGE, top = 40.dp, bottom = 28.dp),
        horizontalArrangement = Arrangement.spacedBy(32.dp),
    ) {
        Box(
            Modifier
                .size(DETAIL_POSTER_W, DETAIL_POSTER_W * 1.5f)
                .clip(RoundedCornerShape(8.dp))
                .background(S2),
        ) {
            App.client.posterUrl(item, 400)?.let { AsyncImage(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop) }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val logo = App.client.logoUrl(item)
            val series = item.seriesName.takeIf { item.kind == "Episode" }
            val title = series ?: item.name
            val text = @Composable { Txt(title, size = 36.sp, weight = FontWeight.ExtraBold, maxLines = 2, lineHeight = 40.sp) }
            if (logo != null) LogoTitle(logo, 88.dp, 380.dp, text) else text()
            if (series != null) Txt(item.name, size = 20.sp, weight = FontWeight.Bold, maxLines = 2)
            MetaLine(facts(screen, item), rating = item.communityRating)
            if (item.genres.isNotEmpty()) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    item.genres.take(5).forEach { Tag(it) }
                }
            }
            item.overview?.takeIf { it.isNotBlank() }?.let {
                Txt(it, Modifier.fillMaxWidth(0.92f), size = 14.sp, color = T2, maxLines = when (item.kind) { "Series" -> 4; "Episode" -> 12; else -> 6 }, lineHeight = 21.sp)
            }
            Spacer(Modifier.height(2.dp))
            Actions(screen, item)
            if (item.kind != "Series" && leftText(item) != null) ProgressLine(item, 260.dp)
            if (item.isPlayable && item.mediaSources.size > 1) Versions(screen, item)
        }
    }
}

/** Year, rating, duration or seasons and episodes, resolution, HDR. */
private fun facts(screen: DetailScreen, item: Item): List<String> = buildList {
    if (item.kind == "Episode") item.episodeCode?.let { add(it) }
    item.productionYear?.let { add("$it") }
    item.officialRating?.let { add(it) }
    if (item.kind == "Series") {
        val seasons = screen.seasons.size.takeIf { it > 0 } ?: item.childCount
        seasons?.let { add(seasonCount(it)) }
        item.recursiveItemCount?.takeIf { it > 0 }?.let { add(episodeCount(it)) }
        item.userData?.unplayedItemCount?.takeIf { it > 0 }?.let { add(unwatchedCount(it)) }
    } else {
        item.runtimeSecs?.takeIf { it >= 60 }?.let { add(fmtRuntime(it)) }
    }
    item.source(screen.sourceId)?.let { source ->
        source.resolutionLabel?.let { add(it) }
        source.video?.videoRangeType?.takeIf { it != "SDR" }?.let { add(if (it.startsWith("DOVI")) "Dolby Vision" else "HDR") }
    }
}

/**
 * Adds the item of the page to the favorites, or removes it: shown at once, undone if the
 * server refuses. Sent from the app's scope: leaving the page at once does not lose it.
 */
private fun toggleFavorite(screen: DetailScreen, item: Item) {
    // one request at a time: two could reach the server in the wrong order
    if (screen.favoriting) return
    screen.favoriting = true
    val favorite = !item.favorite
    screen.item = item.withFavorite(favorite)
    App.scope.launch {
        try {
            attempt({ screen.item = screen.item?.withFavorite(!favorite) }) {
                App.client.setFavorite(item.id, favorite)
                catalogueChanged()
            }
        } finally {
            screen.favoriting = false
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Actions(screen: DetailScreen, item: Item) {
    val scope = rememberCoroutineScope()
    fun setPlayed(id: String, played: Boolean) {
        scope.launch {
            attempt {
                App.client.setPlayed(id, played)
                catalogueChanged()
            }
        }
    }
    val context = LocalContext.current
    FlowRow(
        // (from below: the main button)
        Modifier.entersOn(screen) { listOf("play", "season-played", "favorite") }.focusGroup(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (item.kind == "Series") {
            val next = nextEpisodeOf(screen)
            if (next != null) {
                val code = next.episodeCode.orEmpty()
                val label = when {
                    next.resumeSecs > 1 -> tr("Reprendre $code à ${fmtTime(next.resumeSecs)}", "Resume $code at ${fmtTime(next.resumeSecs)}")
                    code.isEmpty() -> tr("Lire", "Play")
                    else -> tr("Lire $code", "Play $code")
                }
                PillButton(
                    label,
                    { App.open(PlayerScreen(next.id, null, item = known(screen, next.id))) },
                    Modifier.screenFocus(screen, "play", default = true, version = next.id),
                    primary = true,
                    icon = Icon.Play,
                )
            }
            val season = screen.seasons.firstOrNull { it.id == screen.season }
            if (season != null) {
                PillButton(
                    if (season.played) tr("Marquer la saison non vue", "Mark season as unwatched") else tr("Marquer la saison vue", "Mark season as watched"),
                    { setPlayed(season.id, !season.played) },
                    Modifier.screenFocus(screen, "season-played"),
                    icon = Icon.Check,
                )
            }
        } else if (item.isPlayable) {
            val resume = item.resumeSecs
            PillButton(
                if (resume > 1) tr("Reprendre à ${fmtTime(resume)}", "Resume at ${fmtTime(resume)}") else tr("Lire", "Play"),
                { App.open(PlayerScreen(item.id, null, item.source(screen.sourceId)?.id, item = known(screen, item.id))) },
                Modifier.screenFocus(screen, "play", default = true),
                primary = true,
                icon = Icon.Play,
            )
            if (resume > 1) {
                PillButton(
                    tr("Depuis le début", "From the beginning"),
                    { App.open(PlayerScreen(item.id, 0.0, item.source(screen.sourceId)?.id, item = known(screen, item.id))) },
                    Modifier.screenFocus(screen, "restart"),
                    icon = Icon.Restart,
                )
            }
            PillButton(
                if (item.played) tr("Marquer non vu", "Mark as unwatched") else tr("Marquer vu", "Mark as watched"),
                { setPlayed(item.id, !item.played) },
                Modifier.screenFocus(screen, "played"),
                icon = Icon.Check,
            )
        }
        PillButton(
            if (item.favorite) tr("Retirer des favoris", "Remove from favorites") else tr("Favori", "Favorite"),
            { toggleFavorite(screen, item) },
            Modifier.screenFocus(screen, "favorite"),
            icon = Icon.Heart,
        )
        item.trailerUrl(french = App.prefs.audio == Lang.French)?.let { url ->
            PillButton(tr("Bande-annonce", "Trailer"), { openTrailer(context, url) }, Modifier.screenFocus(screen, "trailer"), icon = Icon.Film)
        }
    }
}

/** Files of an item that has several: the one described on the page, and played, in the accent. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Versions(screen: DetailScreen, item: Item) {
    val current = item.source(screen.sourceId)
    val labels = remember(item.mediaSources) { versionLabels(item.mediaSources) }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Txt("Version", size = 13.sp, color = T3, weight = FontWeight.SemiBold)
        FlowRow(
            Modifier.entersOn(screen) { listOf("version|${current?.id}") }.focusGroup(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item.mediaSources.forEachIndexed { i, source ->
                Chip(
                    labels[i],
                    source.id == current?.id,
                    { if (source.id != current?.id) screen.sourceId = source.id },
                    // (the name may be a whole file name)
                    Modifier.widthIn(max = 420.dp).screenFocus(screen, "version|${source.id}"),
                )
            }
        }
    }
}

/** Seasons as tabs, the one shown underlined in the accent (as on the desktop). */
@Composable
private fun SeasonTabs(screen: DetailScreen, series: Item) {
    val scope = rememberCoroutineScope()
    val state = rememberLazyListState()
    // (the season shown, if its tab is on screen)
    val entry = Modifier.entersOn(screen) { listOf("season|${screen.season}") + screen.entryOf("season", state) }
    Column(Modifier.padding(bottom = 10.dp)) {
        MinimalScroll(top = EDGE, bottom = EDGE) { LazyRow(entry, state, contentPadding = PaddingValues(horizontal = EDGE), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            items(screen.seasons, key = { it.id }) { season ->
                val current = season.id == screen.season
                Focusable({
                    if (current) return@Focusable
                    screen.season = season.id
                    screen.seasonByHand = true
                    scope.launch {
                        attempt { screen.episodes = App.client.episodes(series.id, season.id) }
                    }
                }, Modifier.screenFocus(screen, "season|${season.id}"), RoundedCornerShape(8.dp), scale = 1.04f) { focused ->
                    Column(
                        Modifier.background(if (focused) T1 else Color.Transparent).padding(start = 14.dp, end = 14.dp, top = 10.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Txt(
                            season.name,
                            size = 15.sp,
                            weight = FontWeight.Bold,
                            color = if (focused) BG else if (current) T1 else T3,
                            maxLines = 1,
                        )
                        Spacer(Modifier.height(8.dp))
                        Box(Modifier.width(28.dp).height(3.dp).background(if (current && !focused) ACCENT else Color.Transparent, RoundedCornerShape(50)))
                        Spacer(Modifier.height(4.dp))
                    }
                }
            }
        } }
        Box(Modifier.padding(horizontal = EDGE).fillMaxWidth().height(1.dp).background(LINE))
    }
}

/**
 * Episode: still (progress, watched), "1. Titre", duration, overview on two lines. OK
 * plays it; the "···" button beside it (or the Menu key) opens its options.
 */
@Composable
private fun EpisodeRow(screen: DetailScreen, ep: Item, current: Boolean, menuClosed: Boolean, onMenu: () -> Unit) {
    val shape = RoundedCornerShape(10.dp)
    Row(
        Modifier
            .padding(horizontal = EDGE - 12.dp, vertical = 3.dp)
            .fillMaxWidth()
            // (the episode itself, except along the column of the "···" buttons)
            .entersOn(screen) { if (screen.focusKey?.startsWith("more|") == true) emptyList() else listOf("ep|${ep.id}") }
            .focusGroup()
            .onPreviewKeyEvent {
                if (it.key != Key.Menu) return@onPreviewKeyEvent false
                if (it.type == KeyEventType.KeyDown) onMenu()
                true
            },
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Focusable(
            { App.open(PlayerScreen(ep.id, null)) },
            Modifier.weight(1f).screenFocus(screen, "ep|${ep.id}"),
            shape,
            scale = 1.015f,
        ) { focused ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .background(if (focused) S2 else if (current) S1.copy(alpha = 0.85f) else Color.Transparent)
                    .padding(12.dp),
                horizontalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                Box(Modifier.size(208.dp, 117.dp)) {
                    // (its size on a 1080p interface)
                    CardImage(App.client.landscapeUrl(ep, maxWidth = 416))
                    if (ep.played) {
                        Box(
                            Modifier.align(Alignment.TopEnd).padding(7.dp).size(22.dp).background(Color(0xA8000000), RoundedCornerShape(50)),
                            Alignment.Center,
                        ) { IconView(Icon.Check, 13.dp, T1) }
                    }
                    ep.progress?.let { ProgressBar(it, Modifier.align(Alignment.BottomStart).padding(8.dp).fillMaxWidth(), Color(0x52FFFFFF)) }
                }
                Column(Modifier.weight(1f).padding(top = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (current) Overline(tr("À suivre", "Next up"))
                    val number = ep.indexNumber?.let { "$it. " }.orEmpty()
                    Txt("$number${ep.name}", size = 16.sp, weight = FontWeight.Bold, maxLines = 1)
                    val facts = listOfNotNull(ep.runtimeSecs?.takeIf { it >= 60 }?.let { fmtRuntime(it) }, leftText(ep)?.substringAfter(" · "))
                    if (facts.isNotEmpty()) Txt(facts.joinToString(" · "), size = 12.sp, color = T3, weight = FontWeight.Medium, maxLines = 1)
                    ep.overview?.takeIf { it.isNotBlank() }?.let {
                        Txt(it, size = 13.sp, color = T2, maxLines = 2, lineHeight = 19.sp)
                    }
                }
            }
        }
        Focusable(
            onMenu,
            // (`version`: takes the focus back when the menu closes)
            Modifier.screenFocus(screen, "more|${ep.id}", version = menuClosed),
            RoundedCornerShape(50),
            scale = 1.08f,
        ) { focused ->
            Box(Modifier.size(44.dp).background(if (focused) T1 else Color(0x24FFFFFF)), Alignment.Center) {
                Txt("···", size = 18.sp, color = if (focused) BG else T1, weight = FontWeight.ExtraBold)
            }
        }
    }
}

/** Gradients of the detail backdrop: towards the text on the left and the bottom of the page. */
private val DETAIL_FADE = Faded(
    "detail",
    across = listOf(0f to 0.96f, 0.55f to 0.78f, 1f to 0.35f),
    down = listOf(0.3f to 0f, 0.75f to 0.9f, 1f to 1f),
)
