// Page of an actor or a director: their films and series of the catalogue.
package app.lantern.tv.ui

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

@Composable
fun PersonPage(screen: PersonScreen) {
    LaunchedEffect(catalogueVersion) {
        attempt({ screen.error = it }) { screen.items = App.client.personItems(screen.person.id) }
    }
    val items = screen.items
    when {
        items != null -> Box(Modifier.fillMaxSize().padding(start = 20.dp)) {
            PosterGrid(screen, screen.grid, items, withKind = true) {
                fullLine("title") {
                    PageTitle(null, screen.person.name, if (items.size > 1) "${items.size} titres" else "${items.size} titre")
                }
            }
        }
        screen.error != null -> Notice("Chargement impossible : ${screen.error}", error = true)
        else -> Box(Modifier.fillMaxSize(), Alignment.Center) { Spinner() }
    }
}
