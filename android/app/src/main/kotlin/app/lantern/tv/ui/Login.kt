// Sign-in page: choice of the server (found on the local network or typed), then
// Quick Connect (a code to approve from another device: no typing with the remote)
// or user name and password.
package app.lantern.tv.ui

import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.FoundServer
import app.lantern.tv.jellyfin.JellyfinException
import app.lantern.tv.jellyfin.PublicInfo
import app.lantern.tv.jellyfin.discoverServers
import app.lantern.tv.jellyfin.forNewAccount
import app.lantern.tv.jellyfin.normalizeServer
import app.lantern.tv.tr
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** `adding`: one more account, from the one in use (back returns to it). */
@Composable
fun Login(adding: Boolean = false) {
    // server reached: the second step (sign-in) is shown
    var server by remember { mutableStateOf<Pair<Client, PublicInfo>?>(null) }
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(Modifier.width(560.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                IconView(Icon.Logo, 40.dp, LANTERN)
                Spacer(Modifier.width(12.dp))
                Txt("Lantern", size = 34.sp, weight = FontWeight.ExtraBold)
            }
            Spacer(Modifier.height(6.dp))
            val reached = server
            if (reached == null) {
                ServerStep(adding) { server = it }
            } else {
                BackHandler { server = null }
                SignInStep(reached.first, reached.second, adding)
            }
        }
    }
}

@Composable
private fun ServerStep(adding: Boolean, onReached: (Pair<Client, PublicInfo>) -> Unit) {
    val scope = rememberCoroutineScope()
    var address by remember { mutableStateOf(App.client.session.server) }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var found by remember { mutableStateOf<List<FoundServer>?>(null) }
    val first = remember { FocusRequester() }
    // a key pressed on the address line, or a letter typed: the focus is the user's
    var used by remember { mutableStateOf(false) }

    fun connect(to: String) {
        if (busy || to.isBlank()) return
        busy = true
        error = null
        scope.launch {
            val current = App.client.session
            val address = normalizeServer(to)
            val client = Client(if (adding) current.forNewAccount(address) else current.copy(server = address, token = ""))
            try {
                onReached(client to client.publicInfo())
            } catch (e: JellyfinException) {
                error = tr("Connexion impossible : ${e.message}", "Could not connect: ${e.message}")
            }
            busy = false
        }
    }

    // the focus goes to the first server found; to the address field (which opens the
    // on-screen keyboard) only when there is none
    val firstFound = remember { FocusRequester() }
    // signed out with other accounts left on the device: they come first
    val saved = if (adding) emptyList() else App.accounts
    val savedFocus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        if (saved.isNotEmpty()) runCatching { savedFocus.requestFocus() }
        val servers = discoverServers()
        found = servers
        if (saved.isNotEmpty()) return@LaunchedEffect
        delay(50)
        if (used) return@LaunchedEffect
        runCatching { (if (servers.isEmpty()) first else firstFound).requestFocus() }
    }

    if (saved.isNotEmpty()) {
        Txt(tr("Comptes déjà connectés", "Accounts already signed in"), size = 16.sp, color = T2)
        Spacer(Modifier.height(12.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            saved.take(4).forEachIndexed { i, s ->
                PillButton(s.userName, { App.useClient(Client(s)) }, if (i == 0) Modifier.focusRequester(savedFocus) else Modifier)
            }
        }
        Spacer(Modifier.height(26.dp))
    }
    Txt(if (adding) tr("Ajouter un compte", "Add an account") else tr("Connexion à ton serveur Jellyfin", "Connect to your Jellyfin server"), size = 16.sp, color = T2)
    Spacer(Modifier.height(22.dp))
    Row(
        Modifier.onPreviewKeyEvent {
            used = true
            false
        },
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Field(address, {
            used = true
            address = it
        }, tr("Adresse (ex. 192.168.1.10:8096)", "Address (e.g. 192.168.1.10:8096)"), Modifier.weight(1f).focusRequester(first), url = true) {
            connect(address)
        }
        PillButton(if (busy) tr("Connexion…", "Connecting…") else tr("Continuer", "Continue"), { connect(address) }, primary = true)
    }
    error?.let {
        Spacer(Modifier.height(10.dp))
        Txt(it, size = 13.sp, color = ERR)
    }
    Spacer(Modifier.height(26.dp))
    val servers = found
    Txt(
        when {
            servers == null -> tr("Recherche des serveurs sur le réseau local…", "Looking for servers on the local network…")
            servers.isEmpty() -> tr("Aucun serveur trouvé sur le réseau local.", "No server found on the local network.")
            else -> tr("Serveurs trouvés sur le réseau local", "Servers found on the local network")
        },
        size = 13.sp,
        color = T3,
    )
    Spacer(Modifier.height(10.dp))
    servers?.forEachIndexed { i, s ->
        val focus = if (i == 0) Modifier.focusRequester(firstFound) else Modifier
        Focusable({ address = s.address; connect(s.address) }, focus.padding(vertical = 4.dp), scale = 1.02f) { focused ->
            Column(Modifier.width(560.dp).background(if (focused) T1 else S2).padding(horizontal = 14.dp, vertical = 10.dp)) {
                Txt(s.name, size = 15.sp, color = if (focused) BG else T1, weight = FontWeight.SemiBold)
                Txt(s.address, size = 12.sp, color = if (focused) BG.copy(alpha = 0.7f) else T3)
            }
        }
    }
}

@Composable
private fun SignInStep(client: Client, info: PublicInfo, adding: Boolean) {
    val scope = rememberCoroutineScope()
    var code by remember { mutableStateOf<String?>(null) }
    var user by remember { mutableStateOf(if (adding) "" else App.client.session.userName) }
    var password by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val first = remember { FocusRequester() }

    // Quick Connect: shows a code and waits for its approval
    LaunchedEffect(client) {
        runCatching { first.requestFocus() }
        if (!client.quickConnectEnabled()) return@LaunchedEffect
        try {
            val qc = client.quickConnectStart()
            code = qc.code
            while (true) {
                delay(2000)
                if (client.quickConnectCheck(qc.secret)) {
                    App.useClient(client.withAuth(client.quickConnectFinish(qc.secret), info.serverName))
                    return@LaunchedEffect
                }
            }
        } catch (e: JellyfinException) {
            code = null
        }
    }

    fun signIn() {
        if (busy || user.isBlank()) return
        busy = true
        error = null
        scope.launch {
            try {
                App.useClient(client.withAuth(client.loginPassword(user.trim(), password), info.serverName))
            } catch (e: JellyfinException) {
                error = if (e.unauthorized) tr("Nom d'utilisateur ou mot de passe incorrect.", "Wrong user name or password.") else tr("Connexion impossible : ${e.message}", "Could not connect: ${e.message}")
            }
            busy = false
        }
    }

    Txt(tr("Serveur « ${info.serverName} » · Jellyfin ${info.version}", "Server “${info.serverName}” · Jellyfin ${info.version}"), size = 16.sp, color = T2)
    Spacer(Modifier.height(22.dp))
    code?.let {
        Column(Modifier.background(S1, RoundedCornerShape(12.dp)).padding(18.dp).width(524.dp)) {
            Txt("Quick Connect", size = 13.sp, color = T3, weight = FontWeight.SemiBold)
            Spacer(Modifier.height(4.dp))
            Txt(it, size = 40.sp, weight = FontWeight.ExtraBold, color = ACCENT)
            Spacer(Modifier.height(4.dp))
            Txt(
                tr("Sur un appareil déjà connecté à Jellyfin : Paramètres → Quick Connect, puis saisis ce code.", "On a device already signed in to Jellyfin: Settings → Quick Connect, then enter this code."),
                size = 13.sp,
                color = T2,
            )
        }
        Spacer(Modifier.height(22.dp))
        Txt(tr("Ou avec ton compte", "Or with your account"), size = 13.sp, color = T3)
        Spacer(Modifier.height(10.dp))
    }
    Field(user, { user = it }, tr("Nom d'utilisateur", "User name"))
    Spacer(Modifier.height(10.dp))
    Field(password, { password = it }, tr("Mot de passe", "Password"), password = true) { signIn() }
    Spacer(Modifier.height(14.dp))
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        // (takes the first focus: on a field, the on-screen keyboard would hide the code)
        PillButton(if (busy) tr("Connexion…", "Connecting…") else tr("Se connecter", "Sign in"), { signIn() }, Modifier.focusRequester(first), primary = true)
    }
    error?.let {
        Spacer(Modifier.height(10.dp))
        Txt(it, size = 13.sp, color = ERR)
    }
}
