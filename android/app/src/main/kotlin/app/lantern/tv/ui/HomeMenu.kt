// Menu of a card of the home page (OK held down, or the Menu key): play or details, watched
// mark, favorite, removal from "Reprendre". The rows change at once, before the server answers.
package app.lantern.tv.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import app.lantern.tv.App
import app.lantern.tv.DetailScreen
import app.lantern.tv.HomeData
import app.lantern.tv.HomeRow
import app.lantern.tv.HomeScreen
import app.lantern.tv.PlayerScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueChanged
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.jellyfin.UserData
import app.lantern.tv.tr
import kotlinx.coroutines.launch

/** The card whose menu is open; `data`: the page as it was then. */
internal class CardMenu(val item: Item, val row: HomeRow, val data: HomeData)

/** Rows made of what is being watched. */
private val WATCHING = setOf("resume", "nextup")

private fun HomeData.withItem(id: String, change: (Item) -> Item) =
    copy(rows = rows.map { r -> if (r.items.none { it.id == id }) r else r.copy(items = r.items.map { if (it.id == id) change(it) else it }) })

/** Without the title in the rows `keys`; a row left empty goes too. */
private fun HomeData.without(id: String, keys: Set<String>) =
    copy(rows = rows.map { r -> if (r.key in keys) r.copy(items = r.items.filter { it.id != id }) else r }.filter { it.items.isNotEmpty() })

/** Watched or not, a title starts again from its beginning: it is no longer in progress. */
internal fun HomeData.withPlayed(id: String, played: Boolean): HomeData =
    withItem(id) { it.copy(userData = (it.userData ?: UserData()).copy(playbackPositionTicks = 0, playedPercentage = null, played = played)) }
        .without(id, if (played) WATCHING else setOf("resume"))

/** The title is taken out of "Reprendre", without being marked as watched. */
internal fun HomeData.withoutResume(id: String): HomeData = withPlayed(id, false)

/** The title has its mark, and its place in the favorites (films and series, by name) or not. */
internal fun HomeData.withFavorite(item: Item, favorite: Boolean): HomeData {
    val marked = withItem(item.id) { it.withFavorite(favorite) }
    if (!favorite) return marked.without(item.id, setOf("favorites"))
    if (item.kind != "Movie" && item.kind != "Series") return marked
    val row = marked.rows.firstOrNull { it.key == "favorites" }
    if (row != null && row.items.any { it.id == item.id }) return marked
    val added = item.withFavorite(true)
    if (row == null) {
        // (after what is being watched, before the latest additions)
        val at = marked.rows.indexOfLast { it.key in WATCHING } + 1
        return marked.copy(rows = marked.rows.take(at) + HomeRow("favorites", listOf(added), false) + marked.rows.drop(at))
    }
    // (not quite the server's order, that the next loading brings)
    val name = item.name.lowercase()
    val at = row.items.indexOfFirst { it.name.lowercase() > name }.let { if (it < 0) row.items.size else it }
    val items = row.items.take(at) + added + row.items.drop(at)
    return marked.copy(rows = marked.rows.map { if (it.key == "favorites") it.copy(items = items) else it })
}

/**
 * The server refused a watched mark or a removal from "Reprendre": the title is again as it was
 * in `before`. (Its favorite mark may have been changed meanwhile: it stays.)
 */
internal fun HomeData.restored(before: HomeData, item: Item): HomeData {
    val favorite = rows.firstNotNullOfOrNull { r -> r.items.firstOrNull { it.id == item.id } }?.favorite ?: item.favorite
    val known = (item.userData ?: UserData()).copy(isFavorite = favorite)
    val rows = withItem(item.id) { it.copy(userData = known) }.rows.toMutableList()
    before.rows.forEachIndexed { index, old ->
        val at = old.items.indexOfFirst { it.id == item.id }
        if (old.key !in WATCHING || at < 0) return@forEachIndexed
        val back = old.items[at].copy(userData = known)
        val now = rows.indexOfFirst { it.key == old.key }
        if (now < 0) {
            rows.add(index.coerceAtMost(rows.size), old.copy(items = listOf(back)))
        } else if (rows[now].items.none { it.id == item.id }) {
            val items = rows[now].items
            rows[now] = rows[now].copy(items = items.take(at) + back + items.drop(at))
        }
    }
    return copy(rows = rows)
}

/**
 * Key of the card to give the focus to once the menu of the card `id` of the row `row` closes:
 * the card itself, otherwise the next one of its row, the previous one, or the first card of
 * the row that took its place. `before`: the page when the menu opened.
 */
internal fun cardAfter(before: HomeData, now: HomeData, row: String, id: String): String? {
    val old = before.rows.firstOrNull { it.key == row }?.items.orEmpty().map { it.id }
    val left = now.rows.firstOrNull { it.key == row }?.items.orEmpty().map { it.id }.toSet()
    val at = old.indexOf(id).coerceAtLeast(0)
    (old.drop(at) + old.take(at).reversed()).firstOrNull { it in left }?.let { return "$row|$it" }
    val place = before.rows.indexOfFirst { it.key == row }.coerceAtLeast(0)
    val other = now.rows.getOrNull(place) ?: now.rows.lastOrNull() ?: return null
    return other.items.firstOrNull()?.let { "${other.key}|${it.id}" }
}

/** The page changes in place; the card described at its top follows. */
internal fun HomeScreen.put(new: HomeData) {
    data = new
    described = described?.let { (item, row) ->
        new.rows.firstOrNull { it.key == row.key }?.let { r -> r.items.firstOrNull { it.id == item.id }?.let { it to r } }
    } ?: described
}

/**
 * Changes a title of the page: shown at once, undone if the server refuses. Sent from the app's
 * scope: leaving the page at once does not lose it.
 */
private fun HomeScreen.change(
    item: Item,
    shown: (HomeData) -> HomeData,
    undone: (HomeData) -> HomeData,
    request: suspend (Client) -> Unit,
) {
    // one request at a time per title: two could reach the server in the wrong order
    if (!marking.add(item.id)) return
    data?.let { put(shown(it)) }
    App.scope.launch {
        try {
            attempt({ error ->
                data?.let { put(undone(it)) }
                App.say(error)
            }) {
                request(App.client)
                // (a refresh under way may have brought the old state back)
                data?.let { put(shown(it)) }
                catalogueChanged()
            }
        } finally {
            marking.remove(item.id)
        }
    }
}

/** What can be done with a card, apart from pressing OK on it. */
@Composable
internal fun HomeCardMenu(screen: HomeScreen, menu: CardMenu, onClose: () -> Unit) {
    val item = menu.item
    val resume = if (App.prefs.resume) item.resumeSecs else 0.0
    val choices = buildList {
        if (item.isPlayable) {
            add(Choice(if (resume > 1) tr("Reprendre à ${fmtTime(resume)}", "Resume at ${fmtTime(resume)}") else tr("Lire", "Play"), false) { App.open(PlayerScreen(item.id, null)) })
            add(Choice(tr("Ouvrir la fiche", "Open details"), false) { App.open(DetailScreen(item.id)) })
            val played = !item.played
            add(
                Choice(if (played) tr("Marquer vu", "Mark as watched") else tr("Marquer non vu", "Mark as unwatched"), false) {
                    screen.change(item, { it.withPlayed(item.id, played) }, { it.restored(menu.data, item) }) { it.setPlayed(item.id, played) }
                },
            )
        } else {
            add(Choice(tr("Ouvrir la fiche", "Open details"), false) { openItem(item) })
        }
        val favorite = !item.favorite
        add(
            Choice(if (favorite) tr("Ajouter aux favoris", "Add to favorites") else tr("Retirer des favoris", "Remove from favorites"), false) {
                screen.change(item, { it.withFavorite(item, favorite) }, { it.withFavorite(item, !favorite) }) { it.setFavorite(item.id, favorite) }
            },
        )
        if (item.isPlayable && (menu.row.key == "resume" || item.resumeSecs > 0)) {
            add(
                Choice(tr("Retirer de « Reprendre »", "Remove from Continue watching"), false) {
                    screen.change(item, { it.withoutResume(item.id) }, { it.restored(menu.data, item) }) { it.clearResume(item.id) }
                },
            )
        }
    }
    BackHandler { onClose() }
    // OK is still held down when the menu opens: the key repeats, then its release, must not
    // choose the first line (which plays). Only a new press counts.
    var pressed by remember { mutableStateOf(false) }
    Box(
        Modifier.fillMaxSize().onPreviewKeyEvent {
            if (it.key != Key.DirectionCenter && it.key != Key.Enter && it.key != Key.NumPadEnter) return@onPreviewKeyEvent false
            if (it.type == KeyEventType.KeyDown && it.nativeKeyEvent.repeatCount == 0) pressed = true
            !pressed
        },
    ) {
        val number = item.episodeCode?.takeIf { item.kind == "Episode" }?.let { "$it · " }.orEmpty()
        ChoiceMenu("$number${item.name}", choices, onClose = onClose)
    }
}
