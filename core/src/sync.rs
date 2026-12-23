//! Abgleich zwischen lokalem Cache und Backend.
//!
//! Ablauf:
//! 1. Lokale Aktionen (Outbox) ans Backend senden.
//! 2. Feed-Liste holen.
//! 3. Alle Artikel seit dem letzten Sync holen (minus Überlappung) –
//!    gelesene wie ungelesene, damit Artikel, die das Backend nach ein paar
//!    Wochen von selbst als gelesen markiert, lokal ungelesen bleiben.
//! 4. Übernehmen, was andere Geräte an älteren Artikeln geändert haben.
//! 5. Aufräumen nach den Aufbewahrungsregeln.
//! 6. Regeln anwenden: ausblenden, hervorheben, Neues merken.
//! 7. Doppelte und ähnliche Artikel suchen.

use crate::config::Config;
use crate::db::{Action, Db};
use crate::source::FeedSource;
use crate::now;
use anyhow::{Context, Result};

const LAST_SYNC: &str = "last_sync";
const DAY: i64 = 86_400;

#[derive(Debug, Default, Clone)]
pub struct SyncReport {
    pub source: &'static str,
    pub pushed: usize,
    pub feeds: usize,
    pub new_stories: usize,
    pub updated_stories: usize,
    /// Auf anderen Geräten gelesen oder gemerkt.
    pub changed_states: usize,
    pub removed_stories: usize,
    /// Automatisch gemerkte neue Artikel.
    pub starred: usize,
    /// Von anderen Geräten übernommene oder dort gelöschte Regeln.
    pub changed_rules: usize,
    /// Warum der Abgleich mit anderen Geräten nicht geklappt hat. Der übrige Sync läuft trotzdem.
    pub state_error: Option<String>,
}

impl std::fmt::Display for SyncReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "über {}: {} Feeds, {} neue Artikel, {} aktualisiert, {} von anderen Geräten, {} Aktionen gesendet, \
             {} aufgeräumt",
            self.source,
            self.feeds,
            self.new_stories,
            self.updated_stories,
            self.changed_states,
            self.pushed,
            self.removed_stories
        )?;
        if self.starred > 0 {
            write!(f, ", {} automatisch gemerkt", self.starred)?;
        }
        if self.changed_rules > 0 {
            write!(f, ", {} Regeln abgeglichen", self.changed_rules)?;
        }
        match &self.state_error {
            Some(e) => write!(f, " – Abgleich mit anderen Geräten fehlgeschlagen: {e}"),
            None => Ok(()),
        }
    }
}

pub fn sync(db: &mut Db, src: &mut dyn FeedSource, cfg: &Config) -> Result<SyncReport> {
    let mut report = SyncReport { source: src.name(), ..Default::default() };
    let started = now();

    report.pushed = push_outbox(db, src)?;

    let feeds = src.fetch_feeds()?;
    report.feeds = feeds.len();
    db.replace_feeds(&feeds).context("Feeds speichern")?;

    let since = match db.get_kv(LAST_SYNC)?.and_then(|v| v.parse::<i64>().ok()) {
        Some(last) => last - cfg.sync.overlap_hours * 3600,
        None => started - cfg.sync.initial_days * DAY,
    };
    let feed_ids: Vec<String> = feeds.iter().map(|f| f.id.clone()).collect();
    let stories = if feed_ids.is_empty() { Vec::new() } else { src.fetch_stories_since(&feed_ids, since)? };

    // Ab diesem Alter markiert das Backend selbst – sein "gelesen" sagt dann nichts.
    let auto_read_before = if src.auto_marks_old_as_read() {
        started - cfg.sync.backend_unread_cutoff_days * DAY
    } else {
        i64::MIN
    };

    let mut new_ids = Vec::new();
    for s in &stories {
        match db.local_state(&s.id)? {
            None => {
                let read = s.read && s.published >= auto_read_before;
                db.insert_story(s, read).with_context(|| format!("Artikel {} speichern", s.id))?;
                new_ids.push(s.id.clone());
            }
            Some(local) => {
                db.update_story_content(s, !local.pending)
                    .with_context(|| format!("Artikel {} aktualisieren", s.id))?;
                if s.read && !local.read && !local.pending && s.published >= auto_read_before {
                    db.mark_read_from_remote(&s.id)?;
                }
                report.updated_stories += 1;
            }
        }
    }

    // Was älter ist, würde das Aufräumen bald wieder löschen.
    let keep_since = started - cfg.retention.unread_days * DAY;
    match src.fetch_missing(&db.story_ids()?, keep_since) {
        Ok(missing) => {
            for s in missing.iter().filter(|s| s.published >= keep_since) {
                if db.local_state(&s.id)?.is_none() {
                    db.insert_story(s, s.read).with_context(|| format!("Artikel {} speichern", s.id))?;
                    new_ids.push(s.id.clone());
                }
            }
        }
        Err(e) => report.state_error = Some(format!("{e:#}")),
    }

    // Näher an der Grenze ist unklar, ob ein Mensch oder das Backend den Artikel gelesen hat.
    let unread = db.unread_between(auto_read_before.saturating_add(DAY), since)?;
    let cursor_key = format!("state_cursor_{}", src.name());
    let cursor = db.get_kv(&cursor_key)?.and_then(|v| v.parse().ok());
    match src.fetch_state_changes(cursor, &unread) {
        Ok(states) => {
            for s in &states.changes {
                report.changed_states += usize::from(db.apply_state(s)?);
            }
            if let Some(cursor) = states.cursor {
                db.set_kv(&cursor_key, &cursor.to_string())?;
            }
        }
        Err(e) => report.state_error = Some(format!("{e:#}")),
    }

    let rules = db.rules_to_sync()?;
    match src.sync_rules(&rules) {
        Ok(Some(shared)) => report.changed_rules = db.adopt_rules(&rules, &shared)?,
        Ok(None) => {}
        Err(e) => report.state_error = Some(format!("{e:#}")),
    }

    report.removed_stories = db.cleanup(&cfg.retention).context("Aufräumen")?;
    report.new_stories = new_ids.len();
    db.apply_rules().context("Regeln anwenden")?;
    if !src.stars_by_rules() {
        report.starred = db.star_by_rules(&new_ids).context("Automatisch merken")?;
    }
    db.update_relations().context("Doppelte und ähnliche Artikel suchen")?;
    db.set_kv(LAST_SYNC, &started.to_string())?;
    Ok(report)
}

/// Sendet ausstehende Aktionen. Fehlgeschlagene bleiben in der Outbox.
fn push_outbox(db: &Db, src: &mut dyn FeedSource) -> Result<usize> {
    let pending = db.outbox()?;
    let mut done = Vec::new();

    let reads: Vec<_> = pending.iter().filter(|(_, _, a)| *a == Action::Read).collect();
    for chunk in reads.chunks(100) {
        let ids: Vec<String> = chunk.iter().map(|(_, s, _)| s.clone()).collect();
        src.mark_read(&ids)?;
        done.extend(chunk.iter().map(|(id, _, _)| *id));
    }
    for (id, story, action) in &pending {
        let res = match action {
            Action::Read => continue,
            Action::Unread => src.mark_unread(story),
            Action::Star => src.set_starred(story, true),
            Action::Unstar => src.set_starred(story, false),
        };
        res?;
        done.push(*id);
    }
    db.outbox_remove(&done)?;
    Ok(done.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Feed, Story};
    use crate::source::{StateChanges, StoryState};

    struct Fake {
        stories: Vec<Story>,
        marked: Vec<String>,
        /// Lokal ungelesene Artikel, nach denen der Sync gefragt hat.
        asked: Vec<String>,
    }

    impl FeedSource for Fake {
        fn name(&self) -> &'static str {
            "Test"
        }
        fn fetch_feeds(&mut self) -> Result<Vec<Feed>> {
            Ok(vec![Feed {
                id: "1".into(),
                title: "F".into(),
                folder: String::new(),
                site_url: String::new(),
                favicon: String::new(),
            }])
        }
        fn fetch_stories_since(&mut self, _: &[String], since: i64) -> Result<Vec<Story>> {
            Ok(self.stories.iter().filter(|s| s.published >= since).cloned().collect())
        }
        fn fetch_state_changes(&mut self, _: Option<i64>, unread: &[String]) -> Result<StateChanges> {
            self.asked = unread.to_vec();
            let read = |id: &String| StoryState { id: id.clone(), read: Some(true), starred: None };
            Ok(StateChanges { cursor: None, changes: unread.iter().map(read).collect() })
        }
        fn mark_read(&mut self, ids: &[String]) -> Result<()> {
            self.marked.extend_from_slice(ids);
            Ok(())
        }
        fn mark_unread(&mut self, _: &str) -> Result<()> {
            Ok(())
        }
        fn set_starred(&mut self, _: &str, _: bool) -> Result<()> {
            Ok(())
        }
    }

    fn story(id: &str, age_days: i64, read: bool) -> Story {
        Story {
            id: id.into(),
            feed_id: "1".into(),
            title: id.into(),
            author: String::new(),
            url: String::new(),
            content: String::new(),
            tags: vec![],
            published: now() - age_days * DAY,
            score: 0,
            read,
            starred: false,
            snoozed_until: None,
        }
    }

    #[test]
    fn backend_auto_read_is_ignored_but_real_reads_count() {
        let mut db = Db::open_in_memory().unwrap();
        let mut cfg = Config::default();
        cfg.sync.initial_days = 30;
        let mut src = Fake {
            stories: vec![story("old-auto", 20, true), story("fresh-read", 1, true), story("new", 0, false)],
            marked: vec![],
            asked: vec![],
        };
        let r = sync(&mut db, &mut src, &cfg).unwrap();
        assert_eq!(r.new_stories, 3);
        assert!(!db.story("old-auto").unwrap().unwrap().read, "vom Backend automatisch gelesen");
        assert!(db.story("fresh-read").unwrap().unwrap().read);
        assert!(!db.story("new").unwrap().unwrap().read);

        db.set_read("new", true).unwrap();
        let r = sync(&mut db, &mut src, &cfg).unwrap();
        assert_eq!(r.pushed, 1);
        assert_eq!(src.marked, vec!["new".to_string()]);
    }

    #[test]
    fn reads_of_older_stories_arrive_from_other_devices() {
        let mut db = Db::open_in_memory().unwrap();
        let mut cfg = Config::default();
        cfg.sync.initial_days = 30;
        let stories = vec![story("alt", 20, false), story("mittel", 5, false), story("neu", 0, false)];
        let mut src = Fake { stories, marked: vec![], asked: vec![] };
        sync(&mut db, &mut src, &cfg).unwrap();
        assert!(src.asked.is_empty(), "beim ersten Sync kommt der Status mit den Artikeln");
        let r = sync(&mut db, &mut src, &cfg).unwrap();
        // „neu“ liefert der normale Abruf, bei „alt“ sagt „gelesen“ nichts mehr aus.
        assert_eq!((src.asked.join(","), r.changed_states), ("mittel".to_string(), 1));
        assert!(db.story("mittel").unwrap().unwrap().read && !db.story("alt").unwrap().unwrap().read);
        assert!(db.outbox().unwrap().is_empty());
    }
}
