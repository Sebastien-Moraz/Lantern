//! Authentication, network server discovery, and multi-account management.

use super::*;

impl Browser {
    /// Unauthenticated client for the typed address.
    pub(super) fn anonymous_client(&self, cx: &App) -> Client {
        let server = normalize_server(&self.login.server.read(cx).text);
        if self.adding {
            return Client::new(Session::for_new_account(server));
        }
        let mut s = self.session.clone();
        s.server = server;
        s.token.clear();
        Client::new(s)
    }

    /// Looks for Jellyfin servers on the local network (waits 2 s for replies).
    pub(super) fn scan_network(&mut self, cx: &mut Context<Self>) {
        if self.login.scan.running {
            return;
        }
        self.login.scan.running = true;
        self.login.scan.error = None;
        cx.notify();
        let search = self.workers.run(|| crate::jellyfin::discovery::discover(Duration::from_secs(2)));
        cx.spawn(async move |this, cx| {
            let result = search.await.unwrap_or(Ok(Vec::new()));
            let _ = this.update(cx, |this, cx| {
                let scan = &mut this.login.scan;
                scan.running = false;
                scan.done = true;
                match result {
                    Ok(found) => scan.found = found,
                    Err(e) => scan.error = Some(e),
                }
                // a single server and nothing typed: offer it directly
                if let [only] = scan.found.as_slice()
                    && this.login.server.read(cx).text.trim().is_empty()
                {
                    let address = only.address.clone();
                    this.login.server.update(cx, |f, cx| f.set_text(&address, cx));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Picking a found server: its address goes into the field.
    pub(super) fn pick_server(&mut self, address: &str, cx: &mut Context<Self>) {
        self.login.server.update(cx, |f, cx| f.set_text(address, cx));
        self.login.error = None;
        cx.notify();
    }

    pub(super) fn start_quick_connect(&mut self, cx: &mut Context<Self>) {
        // (Enter, held or pressed again: one attempt at a time)
        if self.login.busy {
            return;
        }
        let client = self.anonymous_client(cx);
        self.login.busy = true;
        self.login.error = None;
        self.login.attempt += 1;
        let attempt = self.login.attempt;
        cx.notify();
        let workers = self.workers.clone();
        cx.spawn(async move |this, cx| {
            let interrupted = || tr("requête interrompue", "request interrupted").to_string();
            let c = client.clone();
            let start = workers
                .run(move || {
                    let info = c.public_info()?;
                    if !c.quick_connect_enabled() {
                        return Err(tr(
                            "Quick Connect est désactivé sur ce serveur : utilise le mot de passe.",
                            "Quick Connect is disabled on this server: use your password.",
                        )
                        .into());
                    }
                    Ok((info, c.quick_connect_start()?))
                })
                .await
                .unwrap_or_else(|_| Err(interrupted()));
            let (info, qc) = match start {
                Ok(x) => x,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| this.login_failed(e, attempt, cx));
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.login.step = LoginStep::QuickConnect { code: qc.code.clone() };
                cx.notify();
            });
            // wait for approval (10 min at most)
            for _ in 0..300 {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let still_waiting = this.update(cx, |this, _| this.login.attempt == attempt).unwrap_or(false);
                if !still_waiting {
                    return;
                }
                let (c, secret) = (client.clone(), qc.secret.clone());
                let r = workers
                    .run(move || {
                        if c.quick_connect_check(&secret)? {
                            c.quick_connect_finish(&secret).map(Some)
                        } else {
                            Ok(None)
                        }
                    })
                    .await
                    .unwrap_or_else(|_| Err(interrupted()));
                match r {
                    Ok(Some(auth)) => {
                        let c = client.with_auth(&auth, &info.server_name);
                        let _ = this.update(cx, |this, cx| this.logged(c, cx));
                        return;
                    }
                    Ok(None) => {}
                    Err(e) => {
                        let _ = this.update(cx, |this, cx| this.login_failed(e, attempt, cx));
                        return;
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.login_failed(
                    tr("Code expiré, recommence.", "The code has expired, try again.").into(),
                    attempt,
                    cx,
                )
            });
        })
        .detach();
    }

    pub(super) fn login_password(&mut self, cx: &mut Context<Self>) {
        if self.login.busy {
            return;
        }
        let client = self.anonymous_client(cx);
        let user = self.login.user.read(cx).text.clone();
        let password = self.login.password.read(cx).text.clone();
        self.login.busy = true;
        self.login.error = None;
        self.login.attempt += 1;
        let attempt = self.login.attempt;
        cx.notify();
        let signed_in = self.workers.run(move || {
            let info = client.public_info()?;
            let auth = client.login_password(&user, &password)?;
            Ok::<_, String>(client.with_auth(&auth, &info.server_name))
        });
        cx.spawn(async move |this, cx| {
            let r =
                signed_in.await.unwrap_or_else(|_| Err(tr("requête interrompue", "request interrupted").to_string()));
            let _ = this.update(cx, |this, cx| match r {
                Ok(c) => this.logged(c, cx),
                Err(e) => this.login_failed(e, attempt, cx),
            });
        })
        .detach();
        // the password does not stay in memory in the field
        self.login.password.update(cx, |f, cx| f.set_text("", cx));
    }

    pub(super) fn login_failed(&mut self, error: String, attempt: u64, cx: &mut Context<Self>) {
        if self.login.attempt == attempt {
            self.login.busy = false;
            self.login.error = Some(error);
            if matches!(self.login.step, LoginStep::QuickConnect { .. }) {
                self.login.step = LoginStep::Server;
            }
            cx.notify();
        }
    }

    /// Nothing of the account in use stays on screen, nor in memory.
    pub(super) fn reset_account_state(&mut self) {
        self.live = None;
        self.leave_page();
        self.stop_warming();
        self.warmed.clear();
        self.hovered = None;
        self.home = Home::default();
        self.stack.clear();
        self.row_scroll.borrow_mut().clear();
        self.retry_at = None;
        self.news = News::default();
        self.groups = GroupsPage::default();
        self.quote_search = QuoteSearch::default();
        self.favoriting.clear();
        self.marking.clear();
        self.offline_error = None;
        self.images.clear_memory();
    }

    pub(super) fn logged(&mut self, client: Client, cx: &mut Context<Self>) {
        client.session().save();
        self.session = client.session().clone();
        crate::jellyfin::accounts::add(&mut self.accounts, &self.session);
        crate::jellyfin::accounts::save(&self.accounts);
        self.adding = false;
        self.local_only = false;
        self.login.step = LoginStep::Server;
        self.login.error = None;
        self.login.attempt += 1; // (a Quick Connect code still waiting is given up)
        self.reset_account_state();
        self.images.set_client(Some(client.clone()));
        self.live = Some(crate::jellyfin::live::Live::with_client(&client));
        self.client = Some(client);
        self.login.busy = false;
        self.load_home(cx);
        cx.notify();
    }

    /// Goes on with another account signed in on this computer.
    pub(super) fn switch_account(&mut self, session: Session, cx: &mut Context<Self>) {
        self.logged(Client::new(session), cx);
    }

    /// Another account than the one in use leaves this computer, signed out of its server.
    pub(super) fn forget_account(&mut self, account: &Session, cx: &mut Context<Self>) {
        self.offline.cancel_account(account);
        let client = Client::new(account.clone());
        drop(self.workers.run(move || client.logout()));
        crate::jellyfin::accounts::remove(&mut self.accounts, account);
        crate::jellyfin::accounts::save(&self.accounts);
        cx.notify();
    }

    /// Login page to sign one more account in; the current one stays signed in.
    pub(super) fn add_account(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = true;
        self.login.step = LoginStep::Server;
        self.login.error = None;
        self.login.busy = false;
        self.login.user.update(cx, |f, cx| f.set_text("", cx));
        self.login.server.update(cx, |field, cx| field.focus(window, cx));
        self.scan_network(cx);
        cx.notify();
    }

    pub(super) fn cancel_adding(&mut self, cx: &mut Context<Self>) {
        self.adding = false;
        self.login.attempt += 1;
        self.login.busy = false;
        cx.notify();
    }

    /// The session in use is over: it leaves the accounts.
    pub(super) fn forget_session(&mut self) {
        crate::jellyfin::accounts::remove(&mut self.accounts, &self.session);
        crate::jellyfin::accounts::save(&self.accounts);
        self.session.token.clear();
        self.session.save();
    }

    /// The session is no longer accepted by the server: log in again.
    pub(super) fn session_expired(&mut self, cx: &mut Context<Self>) {
        self.client = None;
        self.reset_account_state();
        self.forget_session();
        self.images.set_client(None);
        self.images.clear_disk();
        self.login.step = LoginStep::Server;
        self.login.busy = false;
        self.login.error = Some(tr("Session expirée : reconnecte-toi.", "Session expired: sign in again.").into());
        cx.notify();
    }

    pub fn logout(&mut self, cx: &mut Context<Self>) {
        self.offline.cancel_account(&self.session);
        if let Some(c) = self.client.take() {
            drop(self.workers.run(move || c.logout()));
        }
        self.reset_account_state();
        self.forget_session();
        self.images.set_client(None);
        self.images.clear_disk();
        cx.notify();
    }
}
