//! Homeserver-Anbindung – komplett optional.
//!
//! * `server`: `reader serve` läuft auf dem Homeserver, synchronisiert
//!   regelmäßig mit NewsBlur und stellt seinen Cache im Heimnetz bereit.
//! * `client`: Der Desktop nutzt den Homeserver als `FeedSource`.
//! * `page`: lädt komplette Artikel von den Seiten der Blogs.
//! * `preload`: lädt neue Artikel auf dem Homeserver vorab.
//! * [`connect`]: wählt die Quelle – Homeserver, wenn eingerichtet und
//!   erreichbar, sonst direkt NewsBlur. Ohne Homeserver läuft alles wie bisher.

pub mod client;
pub mod page;
pub mod preload;
pub mod server;
pub mod web;

use anyhow::{bail, Result};
use reader_core::{Config, Db, FeedSource};
use reader_newsblur::NewsBlur;

pub use client::HomeClient;

/// Schlüssel des NewsBlur-Session-Cookies in der lokalen Datenbank.
pub const SESSION_KEY: &str = "newsblur_session";

/// Wählt die Sync-Quelle: Homeserver bevorzugt, NewsBlur als Rückfall.
pub fn connect(cfg: &Config, db: &Db) -> Result<Box<dyn FeedSource + Send>> {
    let mut home_err = None;
    if let Some(h) = &cfg.homeserver {
        match HomeClient::new(h).and_then(|c| c.ping().map(|_| c)) {
            Ok(c) => return Ok(Box::new(c)),
            Err(e) => home_err = Some(e),
        }
    }
    match (db.get_kv(SESSION_KEY)?, home_err) {
        (Some(session), _) => Ok(Box::new(NewsBlur::with_session(session)?)),
        (None, Some(e)) => bail!("Homeserver nicht erreichbar ({e:#}) und kein NewsBlur-Login vorhanden"),
        (None, None) => bail!("Nicht angemeldet – bitte bei NewsBlur anmelden"),
    }
}

/// Muss sich der Nutzer anmelden, bevor gesynct werden kann?
pub fn needs_login(cfg: &Config, db: &Db) -> bool {
    cfg.homeserver.is_none() && db.get_kv(SESSION_KEY).ok().flatten().is_none()
}
