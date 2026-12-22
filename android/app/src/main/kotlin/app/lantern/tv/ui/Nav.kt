// Side navigation, as in the desktop app: home, search, the libraries, the account.
// Icons only along the left edge; it opens with the labels over the page as soon as the
// focus enters it (left key from the first card), and closes when the focus leaves it.
package app.lantern.tv.ui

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
import androidx.compose.runtime.LaunchedEffect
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
import app.lantern.tv.App
import app.lantern.tv.HomeScreen
import app.lantern.tv.LibraryScreen
import app.lantern.tv.SearchScreen
import app.lantern.tv.SettingsScreen
import app.lantern.tv.jellyfin.Item
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** Width of the closed navigation: the pages start after it. */
val RAIL_W = 76.dp
private val RAIL_OPEN_W = 250.dp

/** Icon of a library: films, series, anime (star), otherwise a folder (as on the desktop). */
fun libraryIcon(lib: Item): Icon = when {
    lib.name.lowercase().contains("anim") -> Icon.Star
    lib.collectionType == "movies" -> Icon.Film
    lib.collectionType == "tvshows" -> Icon.Tv
    else -> Icon.Folder
}

/** Where the page shown sits in the navigation. */
sealed class NavPlace {
    data object Home : NavPlace()
    data object Search : NavPlace()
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
    val width by animateDpAsState(if (open) RAIL_OPEN_W else RAIL_W, tween(160), label = "nav")
    val labels by animateFloatAsState(if (open) 1f else 0f, tween(if (open) 180 else 80), label = "labels")
    // the entry of the page shown: takes the focus when it enters the navigation
    val current = remember { FocusRequester() }

    Box(Modifier.fillMaxHeight().width(RAIL_OPEN_W + 200.dp)) {
        // veil over the page: the closed navigation keeps its icons readable over the
        // backdrop, the open one hides what is under its labels
        Box(
            Modifier
                .fillMaxHeight()
                .fillMaxWidth()
                .graphicsLayer { alpha = labels; compositingStrategy = CompositingStrategy.ModulateAlpha }
                .background(Brush.horizontalGradient(0f to S0, 0.56f to S0, 0.75f to S0.copy(alpha = 0.8f), 1f to Color.Transparent)),
        )
        Box(Modifier.fillMaxHeight().width(RAIL_W + 24.dp).graphicsLayer { alpha = 1f - labels; compositingStrategy = CompositingStrategy.ModulateAlpha }
            .background(Brush.horizontalGradient(0f to BG.copy(alpha = 0.85f), 1f to Color.Transparent)))
        Column(
            Modifier
                .fillMaxHeight()
                .width(width)
                .padding(start = 14.dp, end = 14.dp, top = 26.dp, bottom = 22.dp)
                .focusRequester(focus)
                .onFocusChanged { open = it.hasFocus }
                // (entering it always gives the focus to the entry of the page shown, wherever
                // it comes from: a card low on the page would otherwise land on a library)
                .focusProperties { onEnter = { current.requestFocus() } }
                .focusGroup(),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            // logo
            Row(Modifier.height(44.dp).padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                IconView(Icon.Logo, 24.dp, LANTERN)
                Spacer(Modifier.width(12.dp))
                Txt("Lantern", Modifier.graphicsLayer { alpha = labels; compositingStrategy = CompositingStrategy.ModulateAlpha }, size = 17.sp, weight = FontWeight.ExtraBold, maxLines = 1)
            }
            Spacer(Modifier.height(18.dp))
            NavEntry(Icon.Home, "Accueil", place == NavPlace.Home, labels, current) { App.navigate(HomeScreen()) }
            NavEntry(Icon.Search, "Rechercher", place == NavPlace.Search, labels, current) { App.navigate(SearchScreen()) }
            if (App.views.isNotEmpty()) {
                Spacer(Modifier.height(14.dp))
                Box(Modifier.height(18.dp).padding(start = 12.dp), Alignment.CenterStart) {
                    if (labels > 0f) {
                        Txt("BIBLIOTHÈQUES", Modifier.graphicsLayer { alpha = labels; compositingStrategy = CompositingStrategy.ModulateAlpha }, size = 11.sp, color = T3, weight = FontWeight.Bold, maxLines = 1)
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
            NavEntry(Icon.Settings, "Réglages", place == NavPlace.Settings, labels, current) {
                if (place != NavPlace.Settings) App.navigate(SettingsScreen())
            }
            Spacer(Modifier.height(6.dp))
            Account(labels)
        }
    }
}

/** An entry: icon, then the label once the navigation is open. The page shown has its icon in the accent. */
@Composable
private fun NavEntry(icon: Icon, label: String, here: Boolean, labels: Float, current: FocusRequester, onClick: () -> Unit) {
    val shape = RoundedCornerShape(8.dp)
    Focusable(
        // (the home page is not entered again from itself)
        onClick = { if (!(here && icon == Icon.Home)) onClick() },
        modifier = Modifier.fillMaxWidth().then(if (here) Modifier.focusRequester(current) else Modifier),
        shape = shape,
        scale = 1f,
    ) { focused ->
        Row(
            Modifier
                .fillMaxWidth()
                .height(44.dp)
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
                Modifier.graphicsLayer { alpha = labels; compositingStrategy = CompositingStrategy.ModulateAlpha },
                size = 15.sp,
                color = if (focused) BG else if (here) T1 else T2,
                weight = FontWeight.SemiBold,
                maxLines = 1,
            )
        }
    }
}

/**
 * The account: initial, name and server. Pressing it signs out; signing in again with a
 * remote is tedious, so a second press confirms.
 */
@Composable
private fun Account(labels: Float) {
    var confirming by remember { mutableStateOf(false) }
    LaunchedEffect(confirming) {
        if (confirming) {
            delay(5000)
            confirming = false
        }
    }
    val session = App.client.session
    val name = session.userName.ifEmpty { "Compte" }
    Focusable(
        onClick = {
            if (!confirming) {
                confirming = true
            } else {
                val client = App.client
                App.scope.launch { client.logout() }
                App.signOut()
            }
        },
        modifier = Modifier.fillMaxWidth().onFocusChanged { if (!it.isFocused) confirming = false },
        shape = RoundedCornerShape(8.dp),
        scale = 1f,
    ) { focused ->
        Row(
            Modifier.fillMaxWidth().background(if (focused) T1 else Color.Transparent).padding(horizontal = 8.dp, vertical = 7.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(32.dp).background(if (focused) Color(0x1F000000) else S3, RoundedCornerShape(50)), Alignment.Center) {
                Txt(name.take(1).uppercase(), size = 13.sp, color = if (focused) BG else T1, weight = FontWeight.ExtraBold)
            }
            Spacer(Modifier.width(10.dp))
            Column(Modifier.graphicsLayer { alpha = labels; compositingStrategy = CompositingStrategy.ModulateAlpha }) {
                Txt(
                    if (confirming) "Confirmer ?" else name,
                    size = 13.sp,
                    color = if (focused) BG else T1,
                    weight = FontWeight.Bold,
                    maxLines = 1,
                )
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                    if (focused) IconView(Icon.SignOut, 12.dp, BG.copy(alpha = 0.7f))
                    Txt(
                        when {
                            confirming -> "Appuie encore pour te déconnecter"
                            focused -> "Se déconnecter"
                            else -> session.server.substringAfter("://")
                        },
                        size = 11.sp,
                        color = if (focused) BG.copy(alpha = 0.7f) else T3,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}
