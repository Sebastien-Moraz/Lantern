//! "Continue on…": hands the playback off to another device, and what another device sends
//! along with a title when it hands one off to this player.

use super::*;
use crate::jellyfin::RemoteSession;

/// A speed received this long before its title still goes with it.
const RATE_KEPT: Duration = Duration::from_secs(5);

impl Player {
    /// Something the server knows is playing, and for this player only: a group has its own way
    /// to share a playback.
    pub(in crate::player) fn can_hand_off(&self) -> bool {
        let known = |j: &JellyfinPlayback| !j.item.id.is_empty() && j.client.session().logged_in();
        self.sync.is_none() && !self.preparing && self.jellyfin.as_ref().is_some_and(known)
    }

    /// Looks for the devices of the "Continuer sur…" menu.
    pub(in crate::player) fn find_devices(&mut self, cx: &mut Context<Self>) {
        self.devices = None;
        let Some(client) = self.jellyfin.as_ref().map(|j| j.client.clone()) else { return };
        self.ask_for_playback(cx, move || client.list_sessions(), |this, found| this.devices = Some(found));
    }

    /// Goes on with the playback on `target`: paused here, and closed once the server has passed
    /// it on. (left open, its reports would put the resume point back to where it stands here)
    pub(in crate::player) fn hand_off(&mut self, target: RemoteSession, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu();
        cx.notify();
        if !self.can_hand_off() {
            return;
        }
        self.set_paused(true, cx);
        self.report_progress(true);
        let Some(j) = &self.jellyfin else { return };
        let (client, item, source) = (j.client.clone(), j.item.id.clone(), j.source.id.clone());
        let ticks = (j.last_pos * TICKS_PER_SEC) as i64;
        let tracks = j.tracks_now(&self.tracks);
        let speed = self.st.speed;
        let seq = self.play_seq;
        let name = target.device_name.clone();
        self.osd(trf!("Envoi vers {name}…", "Sending to {name}…"), cx);
        cx.spawn_in(window, async move |this, cx| {
            let send = move || {
                let id = &target.session_id;
                client.send_play_command(id, &item, ticks, Some(&source), tracks.audio, tracks.subtitle)?;
                // (it plays all the same without its speed)
                // (1× too: the other may be playing faster, or start so by default)
                if target.is_lantern
                    && let Err(e) = client.send_playback_rate(id, speed)
                {
                    eprintln!("Jellyfin: {e}");
                }
                Ok::<(), String>(())
            };
            let sent = cx.background_executor().spawn(async move { send() }).await;
            let _ = this.update_in(cx, |this, window, cx| match sent {
                Ok(()) => {
                    // (unless something else plays by now)
                    if this.play_seq == seq {
                        this.stop_playback(window, cx);
                    }
                    this.osd(trf!("La lecture continue sur {name}", "Playback continues on {name}"), cx);
                }
                Err(e) => this.osd(trf!("Envoi impossible : {e}", "Could not send: {e}"), cx),
            });
        })
        .detach();
    }

    /// Speed asked for by another device: for the title being opened if there is one, otherwise
    /// for the one playing, or the one about to be asked for.
    pub(in crate::player) fn remote_rate(&mut self, rate: f64, cx: &mut Context<Self>) {
        if self.sync.is_some() {
            return; // (a group plays at the normal speed)
        }
        if self.is_opening() {
            self.opening_rate = Some(rate);
            return;
        }
        self.early_rate = Some((rate, Instant::now()));
        if !self.st.idle {
            self.set_speed(rate, cx);
        }
    }

    /// Another device has just asked for a title: a speed received right before goes with it.
    pub(in crate::player) fn take_early_rate(&mut self) {
        let early = self.early_rate.take().filter(|(_, at)| at.elapsed() < RATE_KEPT);
        if self.is_opening() {
            self.opening_rate = early.map(|(rate, _)| rate);
        }
    }

    fn is_opening(&self) -> bool {
        self.opening == Some(self.play_seq)
    }
}
