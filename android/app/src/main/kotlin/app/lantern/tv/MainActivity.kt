// Lantern for Android TV: Jellyfin catalogue driven with the remote, playback by libmpv.
package app.lantern.tv

import android.content.Intent
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.focusGroup
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.draw.drawWithContent
import app.lantern.tv.jellyfin.Client
import app.lantern.tv.jellyfin.JellyfinException
import app.lantern.tv.ui.Accounts
import app.lantern.tv.ui.BG
import app.lantern.tv.ui.Detail
import app.lantern.tv.ui.Home
import app.lantern.tv.ui.Library
import app.lantern.tv.ui.Login
import app.lantern.tv.ui.PersonPage
import app.lantern.tv.ui.Player
import app.lantern.tv.ui.Search
import app.lantern.tv.ui.Settings
import app.lantern.tv.ui.SyncPlayPage
import app.lantern.tv.ui.Toast
import kotlinx.coroutines.delay
import app.lantern.tv.jellyfin.Live

/** Changes each time the catalogue may have changed (playback ended, "watched" toggled). */
var catalogueVersion by mutableIntStateOf(0)

/** Changes each time the app leaves the screen: the player pauses. */
var leftScreen by mutableIntStateOf(0)

/** Runs a server request; a revoked session sends back to the sign-in page. */
suspend fun <T> attempt(onError: (String) -> Unit = {}, block: suspend () -> T): T? {
    val client = App.client
    return try {
        block()
    } catch (e: JellyfinException) {
        // (the late answer to an account left meanwhile must not sign the new one out)
        if (!e.unauthorized) onError(e.message ?: tr("erreur", "error")) else if (App.client === client) App.signOut()
        null
    }
}

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        debugSession()
        // (not when the system builds the activity again: the link was followed already)
        if (savedInstanceState == null) followLink(intent)
        setContent { Root() }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        followLink(intent)
    }

    /** A title chosen in the "Continue watching" row of the TV (see `WatchNext`). */
    private fun followLink(intent: Intent) {
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        playLinkId(intent.dataString)?.let { App.playFromTv(it) }
    }

    override fun onStop() {
        super.onStop()
        leftScreen++
        App.refreshOnTv()
        stoppedAt = System.currentTimeMillis()
    }

    /** Back to the front after a while: the catalogue catches up with the server. */
    override fun onStart() {
        super.onStart()
        if (stoppedAt > 0 && System.currentTimeMillis() - stoppedAt > 10_000) catalogueVersion++
    }

    private var stoppedAt = 0L

    /**
     * Test builds only: `adb shell am start -n … --es server … --es token … --es user …`
     * signs in without going through the sign-in page.
     */
    private fun debugSession() {
        if (!BuildConfig.DEBUG) return
        val server = intent.getStringExtra("server") ?: return
        val token = intent.getStringExtra("token") ?: return
        val user = intent.getStringExtra("user") ?: return
        App.useClient(Client(App.client.session.copy(server = server, token = token, userId = user, primaryImageTag = null)))
        intent.getStringExtra("open")?.let { App.open(DetailScreen(it)) }
        intent.getStringExtra("play")?.let { App.open(PlayerScreen(it, intent.getStringExtra("at")?.toDoubleOrNull())) }
    }
}

@Composable
private fun Root() {
    val screen = App.stack.lastOrNull()
    BackHandler(enabled = App.stack.size > 1 && screen !is PlayerScreen) { App.back() }
    // catalogue on screen, caught up in place (new episodes, watched marks): as soon as the
    // server tells, while the app is on screen; every minute while it cannot tell
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    val client = App.client
    val live = remember(client) { Live(client, App::onRemote) }
    LaunchedEffect(client.session.userId, client.session.server, catalogueVersion) { App.refreshAvatar() }
    DisposableEffect(live, lifecycle) {
        val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
            when (event) {
                androidx.lifecycle.Lifecycle.Event.ON_START -> live.start()
                androidx.lifecycle.Lifecycle.Event.ON_STOP -> {
                    // (without the server's news the group cannot be followed, and it would wait)
                    App.leaveGroup()
                    live.stop()
                }
                else -> {}
            }
        }
        lifecycle.addObserver(observer)
        onDispose {
            lifecycle.removeObserver(observer)
            live.stop()
        }
    }
    // (news during a playback, its own progress among them: the end of the playback
    // reloads the catalogue anyway). A burst of news (a library scan) gives one reload.
    var caughtUp by remember(live) { mutableIntStateOf(0) }
    LaunchedEffect(live.changes, screen is PlayerScreen) {
        if (screen is PlayerScreen) caughtUp = live.changes
        if (live.changes == caughtUp) return@LaunchedEffect
        delay(1500)
        caughtUp = live.changes
        if (BuildConfig.DEBUG) android.util.Log.d("LanternLive", "catalogue reloaded")
        catalogueVersion++
    }
    LaunchedEffect(screen is PlayerScreen, live.connected) {
        if (screen is PlayerScreen || live.connected) return@LaunchedEffect
        while (true) {
            delay(60_000)
            if (lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.STARTED)) catalogueVersion++
        }
    }
    // (the player draws nothing behind the video: no background)
    // The screen under the player stays composed, hidden: leaving the player shows it at
    // once, instead of building it again (about 2 s for the home page).
    val under = if (screen is PlayerScreen) App.stack.getOrNull(App.stack.size - 2) else null
    // (no background: the window's (BG, see themes.xml) is there already; painting it again
    // made the graphics chip fill the whole screen once more at each frame)
    Box(Modifier.fillMaxSize()) {
        for (shown in listOfNotNull(under) + listOf(screen)) key(shown) {
            val hidden = shown !== screen
            Box(
                if (!hidden) Modifier.fillMaxSize()
                else Modifier.fillMaxSize()
                    .drawWithContent { }
                    .focusProperties { onEnter = { cancelFocusChange() } }
                    .focusGroup(),
            ) { ScreenContent(shown, hidden) }
        }
        App.message?.let { text ->
            LaunchedEffect(text) {
                delay(4000)
                App.say(null)
            }
            Toast(text)
        }
    }
}

@Composable
private fun ScreenContent(screen: Screen?, hidden: Boolean) {
    if (screen != null) {
        // back from under the player: the focus is given back
        var covered by remember { mutableStateOf(false) }
        LaunchedEffect(hidden) {
            if (hidden) {
                covered = true
            } else if (covered) {
                covered = false
                screen.restoring = true
                screen.returns++
                delay(800)
                screen.restoring = false
            }
        }
        // covered by another screen, then shown again: its focus is to be given back
        // (given up after a moment: the control may be gone)
        DisposableEffect(Unit) { onDispose { screen.restoring = true } }
        LaunchedEffect(Unit) {
            delay(800)
            screen.restoring = false
        }
    }
    when (screen) {
        null -> Login()
        is HomeScreen -> Home(screen)
        is LibraryScreen -> Library(screen)
        is DetailScreen -> Detail(screen)
        is SearchScreen -> Search(screen)
        is SettingsScreen -> Settings(screen)
        is SyncPlayScreen -> SyncPlayPage(screen)
        is PersonScreen -> PersonPage(screen)
        is AccountsScreen -> Accounts(screen)
        is AddAccountScreen -> Login(adding = true)
        is PlayerScreen -> Player(screen)
    }
}
