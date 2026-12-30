//! SyncPlay group listing, creation, and joining.

use super::*;

/// The group's news and commands only come through the WebSocket. Away from home, a reverse
/// proxy that does not pass it on is the usual cause: everything else then works.
fn socket_needed() -> &'static str {
    tr(
        "SyncPlay a besoin d'une connexion WebSocket (/socket) au serveur Jellyfin, et elle n'est pas établie. \
         Réessaie dans un instant. Si le serveur est distant, vérifie que son reverse proxy transmet les WebSockets.",
        "SyncPlay needs a live WebSocket connection (/socket) to the Jellyfin server, and it is not established. \
         Try again in a moment. If the server is remote, check that its reverse proxy forwards WebSockets.",
    )
}

impl Browser {
    /// Groups open on the server.
    pub(super) fn load_groups(&mut self, cx: &mut Context<Self>) {
        // (a slow server: the requests would pile up)
        if self.groups.loading || self.client.is_none() {
            return;
        }
        self.groups.loading = true;
        self.groups.asked_at = Some(Instant::now());
        self.fetch(
            false,
            cx,
            |c| c.sync_play_groups(),
            |this, r, _| {
                this.groups.loading = false;
                match r {
                    Ok(open) => this.groups.open = Some(open),
                    Err(e) => this.groups.error = Some(Self::group_error(e)),
                }
            },
        );
    }

    pub(super) fn group_error(e: String) -> String {
        // (a right of the account, given in the server's dashboard)
        if crate::jellyfin::is_forbidden(&e) {
            tr("Ton compte n'a pas le droit d'utiliser SyncPlay.", "Your account is not allowed to use SyncPlay.")
                .into()
        } else {
            e
        }
    }

    /// Joins or creates a group; the server's news then tell the player which one it is in.
    pub(super) fn enter_group(&mut self, request: syncplay::Request, cx: &mut Context<Self>) {
        if self.groups.joining.is_some() {
            return;
        }
        if !self.live.as_ref().is_some_and(|l| l.connected()) {
            self.groups.error = Some(socket_needed().into());
            cx.notify();
            return;
        }
        self.groups.error = None;
        self.groups.joining = Some(Instant::now());
        cx.notify();
        self.fetch(
            false,
            cx,
            move |c| c.sync_play(&request),
            |this, r, _| {
                if let Err(e) = r {
                    this.groups.joining = None;
                    this.groups.error = Some(Self::group_error(e));
                }
            },
        );
    }

    pub(super) fn join_group(&mut self, group_id: String, cx: &mut Context<Self>) {
        self.enter_group(syncplay::Request::Join { group_id }, cx);
    }

    pub(super) fn create_group(&mut self, cx: &mut Context<Self>) {
        let name = trf!("Groupe de {}", "{}'s group", self.session.user_name);
        self.enter_group(syncplay::Request::New { name }, cx);
    }

    /// The player joined a group, left it, or its participants changed.
    pub fn set_group(&mut self, group: Option<SyncPlayGroup>, cx: &mut Context<Self>) {
        self.groups.joining = None;
        if group.is_some() {
            self.groups.error = None;
        } else {
            self.groups.asked_at = None; // (the list is asked again)
        }
        self.groups.joined = group;
        cx.notify();
    }

    /// The server did not let this account in.
    pub fn group_refused(&mut self, message: &str, cx: &mut Context<Self>) {
        self.groups.joining = None;
        self.groups.error = Some(message.into());
        self.groups.asked_at = None;
        cx.notify();
    }

    /// While the SyncPlay page is shown outside a group: its list stays up to date.
    pub(super) fn follow_groups(&mut self, idle: bool, cx: &mut Context<Self>) {
        const EVERY: Duration = Duration::from_secs(5);
        // (whatever is on screen: nothing could be joined any more otherwise)
        if self.groups.joining.is_some_and(|t| t.elapsed() > EVERY * 2) {
            self.groups.joining = None;
            self.groups.error = Some(tr("Le serveur n'a pas répondu.", "The server did not answer.").into());
            cx.notify();
        }
        if !idle || self.groups.joined.is_some() || !matches!(self.stack.last(), Some(Page::SyncPlay)) {
            return;
        }
        if self.groups.asked_at.is_none_or(|t| t.elapsed() >= EVERY) {
            self.load_groups(cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{UiLang, tests::with_lang};

    #[test]
    fn a_missing_socket_is_explained() {
        for lang in [UiLang::French, UiLang::English] {
            let text = with_lang(lang, socket_needed);
            assert!(["/socket", "WebSocket", "reverse proxy"].iter().all(|w| text.contains(w)), "{text}");
            assert!(!text.contains("  "), "{text}");
        }
    }
}
