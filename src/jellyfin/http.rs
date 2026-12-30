//! Requests to the server: the client, its headers and how its errors read.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{CLIENT_NAME, CLIENT_VERSION, Client, Inner, Result, Session, authorization};
use crate::i18n::Text;
use crate::jellyfin::AuthResult;

/// Text of 401 errors: the session is no longer valid (token revoked or expired).
const UNAUTHORIZED: Text = Text::new("session expirée ou révoquée", "session expired or revoked");
/// Text of the other HTTP errors, before their code.
const HTTP_ERROR: Text = Text::new("erreur HTTP", "HTTP error");

/// Does the error indicate a session that is no longer valid?
pub fn is_unauthorized(e: &str) -> bool {
    UNAUTHORIZED.any(|text| e.contains(text))
}

/// Does the error say that the account lacks a right (403)?
pub fn is_forbidden(e: &str) -> bool {
    HTTP_ERROR.any(|text| e.contains(&format!("{text} 403")))
}

/// Longest exchange with the server, unless the request has its own limit.
const TIMEOUT: Duration = Duration::from_secs(30);

impl Client {
    pub fn new(session: Session) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .user_agent(format!("{CLIENT_NAME}/{CLIENT_VERSION}"))
            .build()
            .into();
        Self(Arc::new(Inner { agent, session, known: Mutex::default() }))
    }

    /// The very same client (not another one signed in the same way).
    pub fn is(&self, other: &Client) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn session(&self) -> &Session {
        &self.0.session
    }

    /// The same client, signed in with this authentication result.
    pub fn with_auth(&self, auth: &AuthResult, server_name: &str) -> Self {
        let mut s = self.0.session.clone();
        s.user_id = auth.user.id.clone();
        s.user_name = auth.user.name.clone();
        s.primary_image_tag = auth.user.primary_image_tag.clone();
        s.token = auth.access_token.clone();
        s.server_name = server_name.to_string();
        Self::new(s)
    }

    pub(super) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.0.session.server)
    }

    /// Jellyfin identification header (client, device, token).
    pub(super) fn auth_header(&self) -> String {
        authorization(&self.0.session)
    }

    /// HTTP error → message, with the start of the server's response.
    pub(super) fn check(resp: &mut ureq::http::Response<ureq::Body>, what: &str) -> Result<()> {
        let code = resp.status().as_u16();
        if (200..300).contains(&code) {
            return Ok(());
        }
        // (the start is enough: an error page may be of any size)
        let mut body = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(resp.body_mut().as_reader(), 4 << 10), &mut body);
        let detail: String = String::from_utf8_lossy(&body).chars().take(200).collect();
        Err(match code {
            401 => trf!("{what} : {}", "{what}: {}", UNAUTHORIZED.get()),
            _ if detail.trim().is_empty() => trf!("{what} : {} {code}", "{what}: {} {code}", HTTP_ERROR.get()),
            _ => {
                trf!("{what} : {} {code} — {}", "{what}: {} {code} — {}", HTTP_ERROR.get(), detail.trim())
            }
        })
    }

    pub(super) fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str, query: &[(&str, &str)]) -> Result<T> {
        self.get_json_up_to(10 << 20, path, query)
    }

    /// `limit`: largest answer accepted, in bytes.
    pub(super) fn get_json_up_to<T: serde::de::DeserializeOwned>(
        &self,
        limit: u64,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        self.get_json_within(TIMEOUT, limit, path, query)
    }

    /// `timeout`: for the whole exchange.
    pub(super) fn get_json_within<T: serde::de::DeserializeOwned>(
        &self,
        timeout: Duration,
        limit: u64,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        let mut req = self.0.agent.get(self.url(path)).header("Authorization", self.auth_header());
        req = req.config().timeout_global(Some(timeout)).build();
        for (k, v) in query {
            req = req.query(*k, *v);
        }
        let mut resp = req.call().map_err(|e| trf!("{path} : {e}", "{path}: {e}"))?;
        Self::check(&mut resp, path)?;
        let body = resp.body_mut().with_config().limit(limit);
        body.read_json().map_err(|e| trf!("{path} : réponse illisible ({e})", "{path}: unreadable answer ({e})"))
    }

    pub(super) fn post_json<T: serde::de::DeserializeOwned>(&self, path: &str, body: &serde_json::Value) -> Result<T> {
        let mut resp = self
            .0
            .agent
            .post(self.url(path))
            .header("Authorization", self.auth_header())
            .send_json(body)
            .map_err(|e| trf!("{path} : {e}", "{path}: {e}"))?;
        Self::check(&mut resp, path)?;
        resp.body_mut()
            .read_json()
            .map_err(|e| trf!("{path} : réponse illisible ({e})", "{path}: unreadable answer ({e})"))
    }

    /// POST with no response expected.
    pub(super) fn post(&self, path: &str, body: Option<&serde_json::Value>) -> Result<()> {
        self.post_within(TIMEOUT, path, body)
    }

    /// `timeout`: for the whole exchange.
    pub(super) fn post_within(&self, timeout: Duration, path: &str, body: Option<&serde_json::Value>) -> Result<()> {
        let req = self.0.agent.post(self.url(path)).header("Authorization", self.auth_header());
        let req = req.config().timeout_global(Some(timeout)).build();
        let mut resp = match body {
            Some(b) => req.send_json(b),
            None => req.send_empty(),
        }
        .map_err(|e| trf!("{path} : {e}", "{path}: {e}"))?;
        Self::check(&mut resp, path)
    }

    /// POST whose parameters are all in the address, with no response expected.
    pub(super) fn post_query(&self, path: &str, query: &[(&str, String)]) -> Result<()> {
        let mut req = self.0.agent.post(self.url(path)).header("Authorization", self.auth_header());
        for (k, v) in query {
            req = req.query(*k, v);
        }
        let mut resp = req.send_empty().map_err(|e| trf!("{path} : {e}", "{path}: {e}"))?;
        Self::check(&mut resp, path)
    }

    /// DELETE with no response expected; `what` names it in an error.
    pub(super) fn delete(&self, path: &str, what: &str) -> Result<()> {
        let req = self.0.agent.delete(self.url(path)).header("Authorization", self.auth_header());
        let mut resp = req.call().map_err(|e| e.to_string())?;
        Self::check(&mut resp, what)
    }

    /// Raw bytes (images).
    pub fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let mut req = self.0.agent.get(url);
        // the token only goes to its own server (avatars come from other accounts' too)
        if url.strip_prefix(&self.0.session.server).is_some_and(|rest| rest.starts_with('/')) {
            req = req.header("Authorization", self.auth_header());
        }
        let mut resp = req.call().map_err(|e| e.to_string())?;
        Self::check(&mut resp, "image")?;
        resp.body_mut().with_config().limit(20 << 20).read_to_vec().map_err(|e| e.to_string())
    }
}
