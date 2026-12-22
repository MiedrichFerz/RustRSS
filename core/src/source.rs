use crate::model::{Feed, Story};
use anyhow::Result;

/// Ein Backend, aus dem Feeds und Artikel kommen (NewsBlur, später
/// Google-Reader-API, direktes RSS, der eigene Homeserver …).
///
/// Absichtlich blockierend: Sync läuft in einem eigenen Thread, die GUI
/// bleibt davon unberührt.
pub trait FeedSource {
    /// Anzeigename, z. B. für Statusmeldungen.
    fn name(&self) -> &'static str;

    /// `true`, wenn das Backend ältere Artikel von selbst als gelesen
    /// markiert (NewsBlur). Dann wird sein „gelesen“ für Artikel jenseits von
    /// `backend_unread_cutoff_days` ignoriert. Der Homeserver liefert dagegen
    /// schon bereinigte Daten.
    fn auto_marks_old_as_read(&self) -> bool {
        true
    }

    fn fetch_feeds(&mut self) -> Result<Vec<Feed>>;

    /// Alle Artikel (gelesen und ungelesen) der angegebenen Feeds, die seit
    /// `since` erschienen sind, neueste zuerst.
    fn fetch_stories_since(&mut self, feed_ids: &[String], since: i64) -> Result<Vec<Story>>;

    fn mark_read(&mut self, story_ids: &[String]) -> Result<()>;
    fn mark_unread(&mut self, story_id: &str) -> Result<()>;
    fn set_starred(&mut self, story_id: &str, starred: bool) -> Result<()>;
}
