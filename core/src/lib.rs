//! Kern des Readers: Datenmodell, lokaler Cache, Konfiguration und Sync.
//!
//! Der lokale Cache ist die Quelle der Wahrheit für „gelesen/ungelesen“.
//! Das Backend (z. B. NewsBlur) liefert nur Artikel und bekommt
//! ausdrückliche Aktionen des Nutzers zurückgemeldet.

pub mod article;
pub mod config;
pub mod db;
pub mod digest;
pub mod fulltext;
pub mod model;
pub mod rules;
pub mod related;
pub mod source;
pub mod sync;
pub mod text;

pub use config::Config;
pub use db::{Db, Sort, DEFAULT_LIMIT, StoryFilter};
pub use model::{Feed, Story};
pub use source::{FeedSource, StateChanges, StoryState};

/// Aktuelle Zeit als Unix-Sekunden.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
