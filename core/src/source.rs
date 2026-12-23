use crate::model::{Feed, Story};
use crate::rules::{RuleSync, SharedRules};
use anyhow::Result;
use std::collections::HashSet;

/// Gelesen- und Gemerkt-Status eines Artikels beim Backend, `None` = unbekannt.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StoryState {
    pub id: String,
    pub read: Option<bool>,
    pub starred: Option<bool>,
}

/// Was sich auf anderen Geräten geändert hat.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StateChanges {
    /// Lesezeichen für die nächste Abfrage, `None` = das Backend kennt keins.
    pub cursor: Option<i64>,
    pub changes: Vec<StoryState>,
}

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

    /// Ungelesene Artikel ab `since`, die in `known` fehlen. Der normale Abruf reicht nicht immer
    /// bis dorthin zurück, etwa bei der Einrichtung oder wenn ein Blog Artikel nachträgt.
    fn fetch_missing(&mut self, _known: &HashSet<String>, _since: i64) -> Result<Vec<Story>> {
        Ok(Vec::new())
    }

    /// Auf anderen Geräten Gelesenes und Gemerktes, egal wie alt der Artikel ist.
    ///
    /// `cursor` stammt von der letzten Abfrage bei diesem Backend. `unread` sind lokal ungelesene
    /// Artikel, die `fetch_stories_since` nicht mehr liefert, für Backends ohne Änderungsliste.
    fn fetch_state_changes(&mut self, _cursor: Option<i64>, _unread: &[String]) -> Result<StateChanges> {
        Ok(StateChanges::default())
    }

    /// `true`, wenn das Backend die Regeln selbst anwendet und Artikel schon gemerkt liefert.
    fn stars_by_rules(&self) -> bool {
        false
    }

    /// Gleicht die Regeln für Wörter ab. `None`, wenn das Backend keine kennt.
    fn sync_rules(&mut self, _local: &RuleSync) -> Result<Option<SharedRules>> {
        Ok(None)
    }

    fn mark_read(&mut self, story_ids: &[String]) -> Result<()>;
    fn mark_unread(&mut self, story_id: &str) -> Result<()>;
    fn set_starred(&mut self, story_id: &str, starred: bool) -> Result<()>;
}
