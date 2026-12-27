//! The accounts signed in on this computer: one can be left for another without signing
//! in again. Kept in `~/.local/state/lantern/accounts.json`, readable only by the user;
//! the one in use is also in `jellyfin.json` (see [`Session`]).

use super::{Session, random_id};

fn file() -> Option<std::path::PathBuf> {
    Some(crate::paths::state_dir()?.join("accounts.json"))
}

/// Accounts known, `current` (the session in use) among them if it is signed in.
pub fn load(current: &Session) -> Vec<Session> {
    let mut list: Vec<Session> = file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    add(&mut list, current);
    list
}

pub fn save(list: &[Session]) {
    let Some(f) = file() else { return };
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    let Ok(text) = serde_json::to_string_pretty(list) else { return };
    use std::io::Write;
    if let Ok(mut out) = crate::paths::create_private(&f) {
        let _ = out.write_all(text.as_bytes());
    }
}

/// Puts `session` in the list: in the place of the same account, otherwise at the end.
pub fn add(list: &mut Vec<Session>, session: &Session) {
    if !session.logged_in() {
        return;
    }
    match list.iter_mut().find(|s| s.same_account(session)) {
        Some(known) => *known = session.clone(),
        None => list.push(session.clone()),
    }
}

pub fn remove(list: &mut Vec<Session>, session: &Session) {
    list.retain(|s| !s.same_account(session));
}

impl Session {
    /// The same user of the same server (whatever the token).
    pub fn same_account(&self, other: &Session) -> bool {
        self.server == other.server && self.user_id == other.user_id
    }

    /// Session to sign another account in with. Its own device id: Jellyfin follows the
    /// sessions by device, two accounts sharing one would mix up their playbacks.
    pub fn for_new_account(server: String) -> Session {
        Session { server, device_id: random_id(), ..Default::default() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(server: &str, user: &str, token: &str) -> Session {
        Session { server: server.into(), user_id: user.into(), token: token.into(), ..Default::default() }
    }

    #[test]
    fn signing_in_again_replaces_the_account_in_its_place() {
        let mut list = vec![session("a", "1", "old"), session("a", "2", "t2")];
        add(&mut list, &session("a", "1", "new"));
        assert_eq!(list.iter().map(|s| s.token.as_str()).collect::<Vec<_>>(), ["new", "t2"]);
    }

    #[test]
    fn same_user_id_on_another_server_is_another_account() {
        let mut list = vec![session("a", "1", "t")];
        add(&mut list, &session("b", "1", "t"));
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn signed_out_session_is_not_an_account() {
        let mut list = Vec::new();
        add(&mut list, &session("a", "1", ""));
        assert!(list.is_empty());
    }

    #[test]
    fn leaving_an_account_keeps_the_others() {
        let mut list = vec![session("a", "1", "t1"), session("a", "2", "t2")];
        remove(&mut list, &session("a", "1", "expired"));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].user_id, "2");
    }

    #[test]
    fn device_ids_are_unique() {
        let (a, b) = (Session::for_new_account("a".into()), Session::for_new_account("a".into()));
        assert_eq!(a.device_id.len(), 32);
        assert_ne!(a.device_id, b.device_id);
        assert!(!a.logged_in());
    }
}
