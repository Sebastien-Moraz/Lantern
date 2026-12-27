// Side navigation, as in the desktop app: home, search, SyncPlay, the
// libraries, the account.
// Icons only along the left edge; it opens with the labels over the page as soon as the
// focus enters it (left key from the first card), and closes when the focus leaves it.
package app.lantern.tv.ui

import androidx.compose.ui.layout.layout
import androidx.compose.runtime.derivedStateOf
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.foundation.focusGroup
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.AccountsScreen
import app.lantern.tv.App
import app.lantern.tv.HomeScreen
import app.lantern.tv.LibraryScreen
import app.lantern.tv.SearchScreen
import app.lantern.tv.SettingsScreen
import app.lantern.tv.SyncPlayScreen
import app.lantern.tv.jellyfin.Item
import app.lantern.tv.tr

/** Width of the closed navigation: the pages start after it. */
val RAIL_W = 76.dp
private val RAIL_OPEN_W = 250.dp

/** Icon of a library: films, series, anime (star), playlists, otherwise a folder (as on the desktop). */
fun libraryIcon(lib: Item): Icon = when {
    // (a collection or a folder opened as a library, whatever its name)
    lib.kind == "BoxSet" || lib.kind == "Folder" -> Icon.Folder
    lib.kind == "Playlist" || lib.collectionType == "playlists" -> Icon.Playlist
    lib.name.lowercase().contains("anim") -> Icon.Star
    lib.collectionType == "movies" -> Icon.Film
    lib.collectionType == "tvshows" -> Icon.Tv
    else -> Icon.Folder
}

/** Where the page shown sits in the navigation. */
sealed class NavPlace {
    data object Home : NavPlace()
    data object Search : NavPlace()
    data object SyncPlay : NavPlace()
    data object Settings : NavPlace()
    data class Library(val id: String) : NavPlace()
}

/**
 * The navigation, drawn over the left edge of the page. `focus`: given by the page, to
 * move the focus into it (back key on the home page).
 */
@Composable
fun SideNav(place: NavPlace, focus: FocusRequester = remember { FocusRequester() }) {
    var open by remember { mutableStateOf(false) }
    val width = animateDpAsState(if (open) RAIL_OPEN_W else RAIL_W, tween(160), label = "nav")
    val fade = animateFloatAsState(if (open) 1f else 0f, tween(if (open) 180 else 80), label = "labels")
    // (the animated values are read while laying out and drawing: the entries are not
    // recomposed at each frame of the opening)
    val labels = remember { { fade.value } }
    val labelled by remember { derivedStateOf { fade.value > 0f } }
    val openVeil = remember { Brush.horizontalGradient(0f to S0, 0.56f to S0, 0.75f to S0.copy(alpha = 0.8f), 1f to Color.Transparent) }
    val closedVeil = remember { Brush.horizontalGradient(0f to BG.copy(alpha = 0.85f), 1f to Color.Transparent) }
    // the entry of the page shown: takes the focus when it enters the navigation
    val current = remember { FocusRequester() }
    // a collection or a folder has no entry of its own: the home one stands in
    val unlisted = place is NavPlace.Library && App.views.none { it.id == place.id }

    Box(Modifier.fillMaxHeight().width(RAIL_OPEN_W + 200.dp)) {
        // veil over the page: the closed navigation keeps its icons readable over the
        // backdrop, the open one hides what is under its labels
        Box(
            Modifier
                .fillMaxHeight()
                .fillMaxWidth()
                .graphicsLayer { alpha = labels(); compositingStrategy = CompositingStrategy.ModulateAlpha }
                .background(openVeil),
        )
        Box(Modifier.fillMaxHeight().width(RAIL_W + 24.dp).graphicsLayer { alpha = 1f - labels(); compositingStrategy = CompositingStrategy.ModulateAlpha }
            .background(closedVeil))
        Column(
            Modifier
                .fillMaxHeight()
                .layout { measurable, constraints ->
                    val w = width.value.roundToPx().coerceIn(constraints.minWidth, constraints.maxWidth)
                    val placeable = measurable.measure(constraints.copy(minWidth = w, maxWidth = w))
                    layout(placeable.width, placeable.height) { placeable.place(0, 0) }
                }
                .padding(start = 14.dp, end = 14.dp, top = 26.dp, bottom = 22.dp)
                .focusRequester(focus)
                .onFocusChanged { open = it.hasFocus }
                // (entering it always gives the focus to the entry of the page shown, wherever
                // it comes from: a card low on the page would otherwise land on a library)
                .focusProperties { onEnter = { current.requestFocus() } }
                .focusGroup(),
            // (compact: four libraries fit in the 540 dp of a TV)
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            // logo
            Row(Modifier.height(44.dp).padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                IconView(Icon.Logo, 24.dp, LANTERN)
                Spacer(Modifier.width(12.dp))
                Txt("Lantern", Modifier.graphicsLayer { alpha = labels(); compositingStrategy = CompositingStrategy.ModulateAlpha }, size = 17.sp, weight = FontWeight.ExtraBold, maxLines = 1)
            }
            Spacer(Modifier.height(10.dp))
            NavEntry(Icon.Home, tr("Accueil", "Home"), place == NavPlace.Home, labels, current, entry = unlisted) { App.navigate(HomeScreen()) }
            NavEntry(Icon.Search, tr("Rechercher", "Search"), place == NavPlace.Search, labels, current) { App.navigate(SearchScreen()) }
            // (in a group: its number of participants)
            val group = App.sync?.group
            NavEntry(Icon.Users, if (group != null) "SyncPlay · ${group.participants.size}" else "SyncPlay", place == NavPlace.SyncPlay, labels, current) {
                if (place != NavPlace.SyncPlay) App.navigate(SyncPlayScreen())
            }
            if (App.views.isNotEmpty()) {
                Spacer(Modifier.height(8.dp))
                Box(Modifier.height(18.dp).padding(start = 12.dp), Alignment.CenterStart) {
                    if (labelled) {
                        Txt(tr("BIBLIOTHÈQUES", "LIBRARIES"), Modifier.graphicsLayer { alpha = labels(); compositingStrategy = CompositingStrategy.ModulateAlpha }, size = 11.sp, color = T3, weight = FontWeight.Bold, maxLines = 1)
                    } else {
                        Box(Modifier.width(24.dp).height(1.dp).background(LINE))
                    }
                }
                Spacer(Modifier.height(4.dp))
                for (lib in App.views) {
                    val here = place == NavPlace.Library(lib.id)
                    NavEntry(libraryIcon(lib), lib.name, here, labels, current) {
                        if (!here) App.navigate(LibraryScreen(lib))
                    }
                }
            }
            Spacer(Modifier.weight(1f))
            NavEntry(Icon.Settings, tr("Réglages", "Settings"), place == NavPlace.Settings, labels, current) {
                if (place != NavPlace.Settings) App.navigate(SettingsScreen())
            }
            Spacer(Modifier.height(6.dp))
            Account(labels)
        }
    }
}

/** An entry: icon, then the label once the navigation is open. The page shown has its icon in the accent. */
@Composable
private fun NavEntry(
    icon: Icon,
    label: String,
    here: Boolean,
    labels: () -> Float,
    current: FocusRequester,
    // takes the focus when it enters the navigation
    entry: Boolean = false,
    onClick: () -> Unit,
) {
    val shape = RoundedCornerShape(8.dp)
    Focusable(
        // (the home page is not entered again from itself)
        onClick = { if (!(here && icon == Icon.Home)) onClick() },
        modifier = Modifier.fillMaxWidth().then(if (here || entry) Modifier.focusRequester(current) else Modifier),
        shape = shape,
        scale = 1f,
    ) { focused ->
        Row(
            Modifier
                .fillMaxWidth()
                .height(40.dp)
                .background(
                    when {
                        focused -> T1
                        here -> S3.copy(alpha = 0.9f)
                        else -> Color.Transparent
                    },
                )
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconView(icon, 22.dp, if (focused) BG else if (here) ACCENT else T2)
            Spacer(Modifier.width(14.dp))
            Txt(
                label,
                Modifier.graphicsLayer { alpha = labels(); compositingStrategy = CompositingStrategy.ModulateAlpha },
                size = 15.sp,
                color = if (focused) BG else if (here) T1 else T2,
                weight = FontWeight.SemiBold,
                maxLines = 1,
            )
        }
    }
}

/**
 * The account: initial, name and server. Pressing it opens the choice of the account
 * (signing out is in the settings).
 */
@Composable
private fun Account(labels: () -> Float) {
    val session = App.client.session
    val name = session.userName.ifEmpty { tr("Compte", "Account") }
    Focusable(
        onClick = { App.open(AccountsScreen()) },
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(8.dp),
        scale = 1f,
    ) { focused ->
        Row(
            Modifier.fillMaxWidth().background(if (focused) T1 else Color.Transparent).padding(horizontal = 8.dp, vertical = 7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(32.dp).background(if (focused) Color(0x1F000000) else S3, RoundedCornerShape(50)), Alignment.Center) {
                Txt(name.take(1).uppercase(), size = 13.sp, color = if (focused) BG else T1, weight = FontWeight.ExtraBold)
                Avatar(session, maxWidth = 96)
            }
            Spacer(Modifier.width(10.dp))
            Column(Modifier.graphicsLayer { alpha = labels(); compositingStrategy = CompositingStrategy.ModulateAlpha }) {
                Txt(
                    name,
                    size = 13.sp,
                    color = if (focused) BG else T1,
                    weight = FontWeight.Bold,
                    maxLines = 1,
                )
                Txt(
                    if (focused) tr("Changer de compte", "Switch account") else session.server.substringAfter("://"),
                    size = 11.sp,
                    color = if (focused) BG.copy(alpha = 0.7f) else T3,
                    maxLines = 1,
                )
            }
        }
    }
}
