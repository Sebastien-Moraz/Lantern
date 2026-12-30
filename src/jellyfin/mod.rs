//! Jellyfin client: sign-in (Quick Connect or password), catalogue, images,
//! playback (direct stream) and playback tracking (resume, "watched").
//!
//! All functions are blocking: call them from a background thread.
//! The session (server, user, token) is kept in
//! `~/.local/state/lantern/jellyfin.json`, readable only by the user.

pub mod accounts;
mod auth;
pub mod blurhash;
mod catalogue;
pub mod discovery;
mod download;
mod handoff;
pub mod hls;
mod http;
pub mod images;
mod library;
pub mod live;
pub mod models;
pub mod pending;
mod playback;
pub mod quotes;
mod session;
pub mod syncplay;
#[cfg(test)]
mod tests;
pub mod tracks;

use std::sync::{Arc, Mutex};

use library::Known;

pub use handoff::{NO_SUBTITLE, RemoteSession};
pub use http::{is_forbidden, is_unauthorized};
pub use images::ImageCache;
pub use library::has_resolution_filter;
pub use models::*;
pub use playback::{load_quality, save_quality};
pub(crate) use session::authorization;
use session::random_id;
pub use session::{Session, normalize_server};

const CLIENT_NAME: &str = "Lantern";
const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

struct Inner {
    agent: ureq::Agent,
    session: Session,
    known: Mutex<Known>,
}

/// HTTP client shareable between threads (connections are reused).
#[derive(Clone)]
pub struct Client(Arc<Inner>);

pub type Result<T> = std::result::Result<T, String>;
