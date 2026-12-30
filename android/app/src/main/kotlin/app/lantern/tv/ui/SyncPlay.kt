// SyncPlay page: the group joined (participants, leaving it), otherwise the groups open on
// the server, to join, and the creation of one.
package app.lantern.tv.ui

import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.getValue
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.lantern.tv.App
import app.lantern.tv.SyncPlayScreen
import app.lantern.tv.attempt
import app.lantern.tv.jellyfin.SyncPlayGroup
import app.lantern.tv.jellyfin.SyncPlayRequest
import app.lantern.tv.jellyfin.socketNeeded
import app.lantern.tv.tr
import kotlinx.coroutines.delay

/** What a group is doing, in words. */
internal fun stateLabel(group: SyncPlayGroup): String = when (group.state) {
    "Playing" -> tr("Lecture en cours", "Playing")
    "Paused" -> tr("En pause", "Paused")
    "Waiting" -> tr("En attente des participants", "Waiting for participants")
    else -> tr("Rien en lecture", "Nothing playing")
}

/** "Salon · 3", shown in the player. */
internal fun groupBadge(group: SyncPlayGroup): String =
    "${group.groupName} · ${group.participants.size}" + if (group.state == "Waiting") tr(" · en attente", " · waiting") else ""

/** Error of the server, or what it means for a group. */
private fun groupError(e: String) =
    // (a right of the account, given in the server's dashboard)
    if ("HTTP 403" in e) tr("Ton compte n'a pas le droit d'utiliser SyncPlay.", "Your account is not allowed to use SyncPlay.") else e

@Composable
fun SyncPlayPage(screen: SyncPlayScreen) {
    val group = App.sync?.group
    val joined = group != null
    // joining or leaving replaces the controls: the one remembered is gone, and the new
    // default ("leave" or "create") takes the focus
    val kept = screen.focusKey
    if (kept != null && (if (joined) kept != "leave" else kept == "leave")) screen.focusKey = null
    // error of the last request to join or create: a refresh of the list does not erase it
    var refusal by remember { mutableStateOf<String?>(null) }

    // the list stays up to date while it is shown
    LaunchedEffect(joined) {
        while (!joined) {
            attempt({ screen.error = groupError(it) }) {
                screen.groups = App.client.syncPlayGroups()
                if (screen.error != refusal) screen.error = null
            }
            delay(5_000)
        }
    }
    // the server's news tell which group this device is in
    LaunchedEffect(joined, screen.entering) {
        if (joined) {
            screen.entering = null
            screen.error = null
        }
        val request = screen.entering ?: return@LaunchedEffect
        screen.error = null
        attempt({
            refusal = groupError(it)
            screen.error = refusal
        }) {
            App.client.syncPlay(request)
            delay(10_000)
            refusal = tr("Le serveur n'a pas répondu.", "The server did not answer.")
            screen.error = refusal
        }
        screen.entering = null
    }
    val enter = { request: SyncPlayRequest ->
        if (App.live?.connected != true) {
            refusal = socketNeeded()
            screen.error = refusal
        } else if (screen.entering == null) {
            screen.entering = request
        }
    }

    Box(Modifier.fillMaxSize()) {
        LazyColumn(
            Modifier.fillMaxSize().padding(start = RAIL_W),
            contentPadding = PaddingValues(start = PAGE_X, end = EDGE + 40.dp, bottom = 60.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            item("title") {
                Column {
                    PageTitle(Icon.Users, "SyncPlay", null)
                    Txt(
                        tr("Regarde une vidéo à plusieurs : lecture, pause et avancement sont les mêmes pour tout le groupe.", "Watch a video together: play, pause and position are the same for the whole group."),
                        Modifier.padding(bottom = 12.dp),
                        size = 14.sp,
                        color = T2,
                    )
                    screen.error?.let { Txt(it, Modifier.padding(bottom = 12.dp), size = 14.sp, color = ERR) }
                }
            }
            if (group != null) {
                item("group") { JoinedGroup(screen, group) }
            } else {
                item("create") {
                    Row(horizontalArrangement = Arrangement.spacedBy(16.dp), verticalAlignment = Alignment.CenterVertically) {
                        PillButton(
                            tr("Créer un groupe", "Create a group"),
                            {
                                val user = App.client.session.userName
                                val name = if (user.isBlank()) tr("Groupe Lantern", "Lantern group") else tr("Groupe de $user", "$user's group")
                                enter(SyncPlayRequest.New(name))
                            },
                            Modifier.screenFocus(screen, "create", default = true),
                            primary = true,
                            icon = Icon.Add,
                        )
                        if (screen.entering != null) Spinner(size = 24.dp)
                    }
                }
                item("open") { SectionTitle(tr("Groupes ouverts", "Open groups"), Modifier.padding(top = 22.dp, bottom = 4.dp)) }
                val groups = screen.groups
                when {
                    groups == null -> if (screen.error == null) item("loading") { Spinner(size = 28.dp) }
                    groups.isEmpty() -> item("none") { Txt(tr("Aucun groupe sur le serveur pour l'instant.", "No group on the server yet."), size = 14.sp, color = T3) }
                    else -> items(groups, key = { it.groupId }) { g ->
                        GroupRow(g, Modifier.screenFocus(screen, g.groupId)) { enter(SyncPlayRequest.Join(g.groupId)) }
                    }
                }
            }
        }
        SideNav(NavPlace.SyncPlay)
    }
}

/** A group to join: the whole line answers OK. */
@Composable
private fun GroupRow(group: SyncPlayGroup, modifier: Modifier, onJoin: () -> Unit) {
    Focusable(onJoin, modifier.fillMaxWidth(), RoundedCornerShape(10.dp), scale = 1.02f) { focused ->
        Row(
            Modifier.fillMaxWidth().background(if (focused) T1 else S1).padding(horizontal = 16.dp, vertical = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.size(40.dp).background(if (focused) Color(0x1F000000) else S3, RoundedCornerShape(8.dp)), Alignment.Center) {
                IconView(Icon.Users, 20.dp, if (focused) BG else T2)
            }
            Column(Modifier.weight(1f)) {
                Txt(group.groupName, size = 16.sp, color = if (focused) BG else T1, weight = FontWeight.Bold, maxLines = 1)
                Txt(
                    "${stateLabel(group)} · ${group.participants.joinToString(", ")}",
                    size = 12.sp,
                    color = if (focused) BG.copy(alpha = 0.7f) else T3,
                    maxLines = 1,
                )
            }
            Txt(tr("Rejoindre", "Join"), size = 14.sp, color = if (focused) BG else ACCENT, weight = FontWeight.Bold, maxLines = 1)
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun JoinedGroup(screen: SyncPlayScreen, group: SyncPlayGroup) {
    val shape = RoundedCornerShape(12.dp)
    Column(Modifier.fillMaxWidth().background(S1, shape).border(1.dp, LINE, shape).padding(20.dp)) {
        Txt(group.groupName, size = 20.sp, weight = FontWeight.ExtraBold, maxLines = 1)
        Txt(stateLabel(group), size = 13.sp, color = T3)
        Spacer(Modifier.height(18.dp))
        SectionTitle("Participants · ${group.participants.size}")
        Spacer(Modifier.height(10.dp))
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            for (name in group.participants) Tag(name)
        }
        Spacer(Modifier.height(18.dp))
        Txt(tr("Lance un film ou un épisode du catalogue : il démarre chez tout le monde.", "Play a movie or an episode from the catalogue: it starts for everyone."), size = 13.sp, color = T2)
        Spacer(Modifier.height(18.dp))
        PillButton(tr("Quitter le groupe", "Leave the group"), { App.leaveGroup() }, Modifier.screenFocus(screen, "leave", default = true), icon = Icon.SignOut)
    }
}
