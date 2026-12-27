// Page of an actor or a director: their films and series of the catalogue.
package app.lantern.tv.ui

import androidx.compose.ui.unit.sp
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.getValue
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.lantern.tv.App
import app.lantern.tv.PersonScreen
import app.lantern.tv.attempt
import app.lantern.tv.catalogueVersion
import app.lantern.tv.titleCount
import app.lantern.tv.tr

@Composable
fun PersonPage(screen: PersonScreen) {
    var retry by remember { mutableIntStateOf(0) }
    LaunchedEffect(catalogueVersion, retry) {
        attempt({ screen.error = it }) { screen.items = App.client.personItems(screen.person.id) }
    }
    val items = screen.items
    when {
        items != null -> Box(Modifier.fillMaxSize().padding(start = 20.dp)) {
            PosterGrid(screen, screen.grid, items, withKind = true) {
                fullLine("title") {
                    PageTitle(null, screen.person.name, titleCount(items.size))
                }
            }
        }
        screen.error != null -> Column(Modifier.fillMaxSize(), Arrangement.Center, Alignment.CenterHorizontally) {
            Txt(tr("Chargement impossible : ${screen.error}", "Could not load: ${screen.error}"), Modifier.padding(horizontal = EDGE), size = 16.sp, color = ERR, align = TextAlign.Center)
            Spacer(Modifier.height(20.dp))
            PillButton(
                tr("Réessayer", "Retry"),
                {
                    // (the button goes: the first poster takes the focus once loaded)
                    screen.focusKey = null
                    screen.error = null
                    retry++
                },
                Modifier.screenFocus(screen, "retry", default = true),
                primary = true,
                icon = Icon.Retry,
            )
        }
        else -> Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
    }
}
