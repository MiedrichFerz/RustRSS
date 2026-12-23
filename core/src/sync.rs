//! Abgleich zwischen lokalem Cache und Backend.
//!
//! Ablauf:
//! 1. Lokale Aktionen (Outbox) ans Backend senden.
//! 2. Feed-Liste holen.
//! 3. Alle Artikel seit dem letzten Sync holen (minus Überlappung) –
//!    gelesene wie ungelesene, damit Artikel, die das Backend nach ein paar
//!    Wochen von selbst als gelesen markiert, lokal ungelesen bleiben.
//! 4. Aufräumen nach den Aufbewahrungsregeln.
//! 5. Stummgeschaltetes ausblenden.
//! 6. Doppelte und ähnliche Artikel suchen.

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
    pub removed_stories: usize,
}

impl std::fmt::Display for SyncReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "über {}: {} Feeds, {} neue Artikel, {} aktualisiert, {} Aktionen gesendet, {} aufgeräumt",
            self.source, self.feeds, self.new_stories, self.updated_stories, self.pushed, self.removed_stories
        )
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

    for s in &stories {
        match db.local_state(&s.id)? {
            None => {
                let read = s.read && s.published >= auto_read_before;
                db.insert_story(s, read).with_context(|| format!("Artikel {} speichern", s.id))?;
                report.new_stories += 1;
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

    report.removed_stories = db.cleanup(&cfg.retention).context("Aufräumen")?;
    db.apply_mutes().context("Stummschalten")?;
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

    struct Fake {
        stories: Vec<Story>,
        marked: Vec<String>,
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
}
