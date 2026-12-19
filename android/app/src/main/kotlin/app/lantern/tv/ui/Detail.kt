// Page of a film or a series: backdrop, title, facts, overview, playback buttons,
// and for a series its seasons and episodes.
package app.lantern.tv.ui

import androidx.compose.foundation.background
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
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.DetailScreen
import app.lantern.tv.PlayerScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueVersion
import app.lantern.tv.jellyfin.Item
import coil3.compose.AsyncImage
import kotlinx.coroutines.launch

@Composable
fun Detail(screen: DetailScreen) {
    LaunchedEffect(catalogueVersion) {
        attempt({ screen.error = it }) {
            val item = App.client.item(screen.itemId)
            screen.item = item
            if (item.kind == "Series") {
                val previousNext = screen.nextUp?.seasonId
                screen.nextUp = App.client.seriesNextUp(item.id)
                screen.seasons = App.client.seasons(item.id)
                // opens on the season of the next episode to watch, and follows it when it
                // moves on to the next season (unless a season was picked by hand)
                val followsNext = screen.season == null || (!screen.seasonByHand && screen.season == previousNext)
                val season = (if (followsNext) screen.nextUp?.seasonId else null) ?: screen.season ?: screen.seasons.firstOrNull()?.id
                screen.season = season
                if (season != null) screen.episodes = App.client.episodes(item.id, season)
            }
        }
    }

    val item = screen.item
    if (item == null) {
        screen.error?.let { Notice("Chargement impossible : $it", error = true) } ?: Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
        return
    }

    Box(Modifier.fillMaxSize()) {
        App.client.backdropUrl(item)?.let {
            AsyncImage(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
        }
        Box(Modifier.fillMaxSize().background(Brush.horizontalGradient(0f to BG.copy(alpha = 0.94f), 0.5f to BG.copy(alpha = 0.72f), 1f to BG.copy(alpha = 0.3f))))
        Box(Modifier.fillMaxSize().background(Brush.verticalGradient(0.35f to Color.Transparent, 0.7f to BG.copy(alpha = 0.85f), 1f to BG)))

        Column(Modifier.fillMaxSize().padding(top = 34.dp)) {
            Column(Modifier.padding(horizontal = EDGE).fillMaxWidth(0.6f)) {
                val logo = App.client.logoUrl(item)
                if (logo != null) {
                    AsyncImage(logo, item.name, Modifier.height(84.dp).width(340.dp), contentScale = ContentScale.Fit, alignment = Alignment.CenterStart)
                } else {
                    Txt(item.name, size = 34.sp, weight = FontWeight.ExtraBold, maxLines = 2, lineHeight = 38.sp)
                }
                Spacer(Modifier.height(12.dp))
                MetaLine(
                    buildList {
                        item.productionYear?.let { add("$it") }
                        item.officialRating?.let { add(it) }
                        item.runtimeSecs?.takeIf { it >= 60 }?.let { add(fmtRuntime(it)) }
                        if (item.kind == "Series") item.childCount?.let { add(if (it > 1) "$it saisons" else "1 saison") }
                        item.communityRating?.let { add("★ %.1f".format(it)) }
                        item.mediaSources.firstOrNull()?.let { source ->
                            source.resolutionLabel?.let { add(it) }
                            source.video?.videoRangeType?.takeIf { it != "SDR" }?.let { add(if (it.startsWith("DOVI")) "Dolby Vision" else "HDR") }
                        }
                    },
                )
                if (item.genres.isNotEmpty()) {
                    Spacer(Modifier.height(4.dp))
                    Txt(item.genres.take(4).joinToString(" · "), size = 13.sp, color = T3, maxLines = 1)
                }
                item.overview?.takeIf { it.isNotBlank() }?.let {
                    Spacer(Modifier.height(12.dp))
                    Txt(it, size = 14.sp, color = T2, maxLines = if (item.kind == "Series") 4 else 7, lineHeight = 20.sp)
                }
                Spacer(Modifier.height(18.dp))
                Actions(screen, item)
            }
            if (item.kind == "Series") {
                Spacer(Modifier.weight(1f))
                Seasons(screen, item)
            }
        }
    }
}

@Composable
private fun Actions(screen: DetailScreen, item: Item) {
    val scope = rememberCoroutineScope()
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (item.kind == "Series") {
            val next = screen.nextUp ?: screen.episodes.firstOrNull()
            if (next != null) {
                val started = next.resumeSecs > 1 || next.parentIndexNumber != 1 || next.indexNumber != 1
                PillButton(
                    "▶  ${if (started) "Reprendre" else "Lecture"} ${next.episodeCode.orEmpty()}",
                    { App.open(PlayerScreen(next.id, null)) },
                    Modifier.screenFocus(screen, "play", default = true, version = next.id),
                    primary = true,
                )
            }
        } else if (item.isPlayable) {
            val resume = item.resumeSecs
            PillButton(
                if (resume > 1) "▶  Reprendre à ${fmtTime(resume)}" else "▶  Lecture",
                { App.open(PlayerScreen(item.id, null)) },
                Modifier.screenFocus(screen, "play", default = true),
                primary = true,
            )
            if (resume > 1) {
                PillButton("Depuis le début", { App.open(PlayerScreen(item.id, 0.0)) }, Modifier.screenFocus(screen, "restart"))
            }
            PillButton(if (item.played) "Marquer non vu" else "Marquer vu", {
                scope.launch {
                    attempt {
                        App.client.setPlayed(item.id, !item.played)
                        catalogueVersion++
                    }
                }
            }, Modifier.screenFocus(screen, "played"))
        }
    }
}

@Composable
private fun Seasons(screen: DetailScreen, series: Item) {
    val scope = rememberCoroutineScope()
    Column(Modifier.padding(bottom = 26.dp)) {
        if (screen.seasons.size > 1) {
            LazyRow(contentPadding = PaddingValues(horizontal = EDGE), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                itemsIndexed(screen.seasons, key = { _, it -> it.id }) { _, season ->
                    val current = season.id == screen.season
                    Focusable({
                        screen.season = season.id
                        screen.seasonByHand = true
                        scope.launch {
                            attempt {
                                screen.episodes = App.client.episodes(series.id, season.id)
                                screen.episodeRow.scrollToItem(0)
                            }
                        }
                    }, Modifier.screenFocus(screen, "season|${season.id}"), scale = 1.04f) { focused ->
                        Box(Modifier.background(if (focused) T1 else if (current) S3 else Color(0x1FFFFFFF)).padding(horizontal = 14.dp, vertical = 7.dp)) {
                            Txt(season.name, size = 13.sp, weight = FontWeight.SemiBold, color = if (focused) BG else if (current) T1 else T2, maxLines = 1)
                        }
                    }
                }
            }
            Spacer(Modifier.height(14.dp))
        }
        LazyRow(
            state = screen.episodeRow,
            contentPadding = PaddingValues(horizontal = EDGE),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            itemsIndexed(screen.episodes, key = { _, it -> it.id }) { _, ep ->
                val number = ep.indexNumber?.let { "$it. " }.orEmpty()
                LandscapeCard(
                    ep,
                    "$number${ep.name}",
                    ep.runtimeSecs?.let { fmtRuntime(it) },
                    Modifier.screenFocus(screen, "ep|${ep.id}"),
                ) { App.open(PlayerScreen(ep.id, null)) }
            }
        }
    }
}
