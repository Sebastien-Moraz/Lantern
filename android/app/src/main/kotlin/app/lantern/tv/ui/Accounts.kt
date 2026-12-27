// Choice of the account, among those signed in on this device, or one more.
package app.lantern.tv.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.AccountsScreen
import app.lantern.tv.AddAccountScreen
import app.lantern.tv.App
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.sameAccount
import app.lantern.tv.tr

@Composable
fun Accounts(screen: AccountsScreen) {
    Column(Modifier.fillMaxSize(), Arrangement.Center, Alignment.CenterHorizontally) {
        Txt(tr("Qui regarde ?", "Who's watching?"), size = 30.sp, weight = FontWeight.ExtraBold)
        Spacer(Modifier.height(34.dp))
        LazyRow(contentPadding = PaddingValues(horizontal = EDGE, vertical = 12.dp), horizontalArrangement = Arrangement.spacedBy(26.dp)) {
            items(App.accounts, key = { "${it.server}|${it.userId}" }) { account ->
                val name = account.userName.ifEmpty { tr("Compte", "Account") }
                val current = account.sameAccount(App.client.session)
                Tile(
                    name,
                    if (current) tr("Compte actuel", "Current account") else account.serverName.ifEmpty { account.server.substringAfter("://") },
                    Modifier.screenFocus(screen, "${account.server}|${account.userId}", default = current),
                    { if (current) App.back() else App.useClient(Client(account)) },
                ) {
                    Txt(initials(name), size = 38.sp, color = if (current) ACCENT else T1, weight = FontWeight.ExtraBold)
                    // (the client's session in use may be fresher than the saved one)
                    Avatar(if (current) App.client.session else account)
                }
            }
            item(key = "add") {
                Tile(tr("Ajouter un compte", "Add an account"), null, Modifier.screenFocus(screen, "add"), { App.open(AddAccountScreen()) }) {
                    IconView(Icon.Add, 40.dp, T2)
                }
            }
        }
    }
}

/** A disc with what stands for the account, its name and a second line. */
@Composable
private fun Tile(name: String, detail: String?, modifier: Modifier, onClick: () -> Unit, picture: @Composable () -> Unit) {
    Column(Modifier.width(150.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Focusable(onClick, modifier.size(112.dp), RoundedCornerShape(50), scale = 1.08f) {
            Box(Modifier.fillMaxSize().background(S3), Alignment.Center) { picture() }
        }
        Spacer(Modifier.height(14.dp))
        Txt(name, size = 15.sp, weight = FontWeight.Bold, maxLines = 1)
        if (detail != null) Txt(detail, size = 12.sp, color = T3, maxLines = 1)
    }
}
