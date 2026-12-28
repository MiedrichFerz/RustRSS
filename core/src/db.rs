use crate::config::Retention;
use crate::model::{Feed, Story};
use crate::rules::{Effect, Matcher, Rule, RuleSync, SharedRules, WordRule};
use crate::related::{analyze, Doc};
use crate::now;
use crate::source::{StateChanges, StoryState};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS feeds (
    id       TEXT PRIMARY KEY,
    title    TEXT NOT NULL,
    folder   TEXT NOT NULL DEFAULT '',
    site_url TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS stories (
    id            TEXT PRIMARY KEY,
    feed_id       TEXT NOT NULL,
    title         TEXT NOT NULL,
    author        TEXT NOT NULL DEFAULT '',
    url           TEXT NOT NULL DEFAULT '',
    content       TEXT NOT NULL DEFAULT '',
    tags          TEXT NOT NULL DEFAULT '',
    published     INTEGER NOT NULL,
    score         INTEGER NOT NULL DEFAULT 0,
    read          INTEGER NOT NULL DEFAULT 0,
    read_at       INTEGER,
    starred       INTEGER NOT NULL DEFAULT 0,
    snoozed_until INTEGER,
    fetched_at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS stories_feed ON stories(feed_id, published);
CREATE INDEX IF NOT EXISTS stories_unread ON stories(read, published);

-- Lokale Aktionen, die noch ans Backend gemeldet werden müssen.
CREATE TABLE IF NOT EXISTS outbox (
    id         INTEGER PRIMARY KEY,
    story_id   TEXT NOT NULL,
    action     TEXT NOT NULL,
    created_at INTEGER NOT NULL
);

-- Artikel anderer Blogs zum selben Thema, nach jedem Sync neu berechnet.
CREATE TABLE IF NOT EXISTS similar (
    story_id TEXT NOT NULL,
    other_id TEXT NOT NULL,
    score    REAL NOT NULL,
    PRIMARY KEY (story_id, other_id)
) WITHOUT ROWID;

-- Regeln für Wörter, feed_id NULL = alle Blogs. Was sie bewirken, steht in `effect` (siehe migrate).
CREATE TABLE IF NOT EXISTS mutes (
    id      INTEGER PRIMARY KEY,
    text    TEXT NOT NULL,
    feed_id TEXT
);

-- Letzte Änderung an gelesen/gemerkt je Artikel, fortlaufend nummeriert. Daraus erfahren andere
-- Geräte über den Homeserver, was sich seit ihrem letzten Sync geändert hat.
CREATE TABLE IF NOT EXISTS changes (
    rev      INTEGER PRIMARY KEY AUTOINCREMENT,
    story_id TEXT NOT NULL UNIQUE
);
CREATE TRIGGER IF NOT EXISTS stories_state AFTER UPDATE OF read, starred ON stories
WHEN old.read != new.read OR old.starred != new.starred BEGIN
    INSERT OR REPLACE INTO changes(story_id) VALUES (new.id);
END;
CREATE TRIGGER IF NOT EXISTS stories_state_ad AFTER DELETE ON stories BEGIN
    DELETE FROM changes WHERE story_id = old.id;
END;

CREATE TABLE IF NOT EXISTS kv (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
"#;

/// Volltextsuche (SQLite FTS5), synchron gehalten per Trigger.
/// Durchsuchbar ist der nachgeladene Volltext, sonst der Inhalt aus dem Feed. Prüfung und Neuaufbau
/// lesen aus `stories_search`, deshalb muss die Ansicht dasselbe liefern, was die Trigger eintragen.
const SEARCH: &str = r#"
DROP TABLE IF EXISTS stories_fts;
DROP VIEW IF EXISTS stories_search;
CREATE VIEW stories_search AS
    SELECT rowid AS story_rowid, title, author, tags, COALESCE(full_text, content) AS content FROM stories;
CREATE VIRTUAL TABLE stories_fts USING fts5(
    title, author, tags, content,
    content = 'stories_search', content_rowid = 'story_rowid',
    tokenize = 'unicode61 remove_diacritics 2'
);
INSERT INTO stories_fts(stories_fts) VALUES ('rebuild');
DROP TRIGGER IF EXISTS stories_ai;
CREATE TRIGGER stories_ai AFTER INSERT ON stories BEGIN
    INSERT INTO stories_fts(rowid, title, author, tags, content)
    VALUES (new.rowid, new.title, new.author, new.tags, COALESCE(new.full_text, new.content));
END;
DROP TRIGGER IF EXISTS stories_ad;
CREATE TRIGGER stories_ad AFTER DELETE ON stories BEGIN
    INSERT INTO stories_fts(stories_fts, rowid, title, author, tags, content)
    VALUES ('delete', old.rowid, old.title, old.author, old.tags, COALESCE(old.full_text, old.content));
END;
DROP TRIGGER IF EXISTS stories_au;
CREATE TRIGGER stories_au AFTER UPDATE OF title, author, tags, content, full_text ON stories BEGIN
    INSERT INTO stories_fts(stories_fts, rowid, title, author, tags, content)
    VALUES ('delete', old.rowid, old.title, old.author, old.tags, COALESCE(old.full_text, old.content));
    INSERT INTO stories_fts(rowid, title, author, tags, content)
    VALUES (new.rowid, new.title, new.author, new.tags, COALESCE(new.full_text, new.content));
END;
"#;

/// Regeln nach dem letzten Abgleich mit dem Homeserver.
const RULES_BASE: &str = "mutes_synced";

/// So viele Artikel zeigt eine Liste höchstens, wenn nichts anderes verlangt ist.
pub const DEFAULT_LIMIT: u32 = 500;

/// Reihenfolge einer Artikelliste.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sort {
    /// Bei einer Suche die besten Treffer zuerst, sonst wie `Newest`.
    #[default]
    Relevance,
    Newest,
    Oldest,
    /// Nach Blog gruppiert, darin neueste zuerst.
    Feed,
}

/// Welche Artikel eine Liste zeigen soll.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoryFilter {
    pub feed_id: Option<String>,
    pub folder: Option<String>,
    pub unread_only: bool,
    /// Nur Artikel mit positiver Bewertung.
    pub focus_only: bool,
    pub starred_only: bool,
    /// Negativ bewertete Artikel und stummgeschaltete mit anzeigen.
    pub show_hidden: bool,
    /// Auch überholte Fassungen aktualisierter Artikel anzeigen.
    pub show_outdated: bool,
    /// Suchbegriffe (Volltext). Leer = keine Suche.
    pub query: String,
    pub sort: Sort,
    /// Erschienen ab diesem Zeitpunkt …
    pub since: Option<i64>,
    /// … und vor diesem (Unix-Sekunden).
    pub until: Option<i64>,
    pub limit: u32,
}

/// Aktion in der Outbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Read,
    Unread,
    Star,
    Unstar,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Action::Read => "read",
            Action::Unread => "unread",
            Action::Star => "star",
            Action::Unstar => "unstar",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "read" => Action::Read,
            "unread" => Action::Unread,
            "star" => Action::Star,
            "unstar" => Action::Unstar,
            _ => return None,
        })
    }
}

/// Lokaler Zustand eines Artikels, den der Sync beim Abgleich braucht.
#[derive(Debug, Clone, Copy)]
pub struct LocalState {
    pub read: bool,
    pub pending: bool,
}

pub struct Db {
    conn: Connection,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self { conn })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(Self { conn })
    }

    // ---------- Schlüssel/Wert ----------

    pub fn get_kv(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO kv(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn delete_kv(&self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM kv WHERE key = ?1", [key])?;
        Ok(())
    }

    // ---------- Feeds ----------

    /// Ersetzt die Feed-Liste. Artikel abbestellter Feeds bleiben bis zur
    /// normalen Aufbewahrungsgrenze erhalten.
    pub fn replace_feeds(&mut self, feeds: &[Feed]) -> Result<()> {
        let tx = self.conn.transaction()?;
        // Vorhandene Icons behalten, falls das Backend diesmal keines liefert.
        let old_icons: std::collections::HashMap<String, String> = {
            let mut stmt = tx.prepare("SELECT id, favicon FROM feeds WHERE favicon != ''")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
        };
        tx.execute("DELETE FROM feeds", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO feeds(id, title, folder, site_url, favicon) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for f in feeds {
                let icon = if f.favicon.is_empty() {
                    old_icons.get(&f.id).map(String::as_str).unwrap_or_default()
                } else {
                    &f.favicon
                };
                stmt.execute(params![f.id, f.title, f.folder, f.site_url, icon])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn feeds(&self) -> Result<Vec<Feed>> {
        Ok(self.feeds_with_unread(false)?.into_iter().map(|(f, _)| f).collect())
    }

    /// Alle Artikel (jeder Status), die seit `since` erschienen sind –
    /// für den Homeserver, der seinen Cache an Clients weitergibt.
    pub fn stories_published_since(&self, since: i64) -> Result<Vec<Story>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {STORY_COLS} FROM stories s WHERE s.published >= ?1 ORDER BY s.published DESC"
        ))?;
        let rows = stmt.query_map([since], story_from_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Kennungen aller Artikel im Cache.
    pub fn story_ids(&self) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT id FROM stories")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    pub fn feed_ids(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT id FROM feeds")?;
        let ids = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// Feeds mit Anzahl sichtbarer ungelesener Artikel, sortiert nach Ordner und Titel.
    pub fn feeds_with_unread(&self, count_outdated: bool) -> Result<Vec<(Feed, u32)>> {
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.title, f.folder, f.site_url, f.favicon,
                    (SELECT COUNT(*) FROM stories s
                     WHERE s.feed_id = f.id AND s.read = 0 AND s.score >= 0
                       AND (s.muted = 0 OR s.starred = 1)
                       AND (?2 OR s.newer_id IS NULL OR s.starred = 1)
                       AND (s.snoozed_until IS NULL OR s.snoozed_until <= ?1))
             FROM feeds f
             ORDER BY f.folder COLLATE NOCASE, f.title COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map(params![now(), count_outdated], |r| {
                Ok((
                    Feed {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        folder: r.get(2)?,
                        site_url: r.get(3)?,
                        favicon: r.get(4)?,
                    },
                    r.get(5)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    // ---------- Artikel ----------

    pub fn local_state(&self, id: &str) -> Result<Option<LocalState>> {
        Ok(self
            .conn
            .query_row(
                "SELECT read, EXISTS(SELECT 1 FROM outbox o WHERE o.story_id = s.id)
                 FROM stories s WHERE id = ?1",
                [id],
                |r| Ok(LocalState { read: r.get(0)?, pending: r.get(1)? }),
            )
            .optional()?)
    }

    /// Fügt einen neuen Artikel ein. `read` ist der lokal gewünschte Status.
    pub fn insert_story(&self, s: &Story, read: bool) -> Result<()> {
        let t = now();
        self.conn.execute(
            "INSERT INTO stories(id, feed_id, title, author, url, content, tags, published,
                                 score, read, read_at, starred, fetched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                s.id,
                s.feed_id,
                s.title,
                s.author,
                s.url,
                s.content,
                s.tags.join(", "),
                s.published,
                s.score,
                read,
                read.then_some(t),
                s.starred,
                t
            ],
        )?;
        Ok(())
    }

    /// Aktualisiert Inhalt und Bewertung eines vorhandenen Artikels.
    /// Lokaler Gelesen-Status und Aufschub bleiben unangetastet.
    pub fn update_story_content(&self, s: &Story, update_starred: bool) -> Result<()> {
        self.conn.execute(
            "UPDATE stories SET title = ?2, author = ?3, url = ?4, content = ?5, tags = ?6,
                                published = ?7, score = ?8,
                                full_text = CASE WHEN title = ?2 AND content = ?5 THEN full_text END,
                                full_tries = CASE WHEN title = ?2 AND content = ?5 THEN full_tries ELSE 0 END,
                                starred = CASE WHEN ?10 THEN ?9 ELSE starred END
             WHERE id = ?1",
            params![
                s.id,
                s.title,
                s.author,
                s.url,
                s.content,
                s.tags.join(", "),
                s.published,
                s.score,
                s.starred,
                update_starred
            ],
        )?;
        Ok(())
    }

    pub fn story(&self, id: &str) -> Result<Option<Story>> {
        Ok(self
            .conn
            .query_row(&format!("SELECT {STORY_COLS} FROM stories s WHERE s.id = ?1"), [id], story_from_row)
            .optional()?)
    }

    /// Beginn des Tages vor `days_ago` Tagen in Ortszeit. SQLite kennt Zeitzone und Zeitumstellung.
    pub fn day_start(&self, days_ago: u32) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT CAST(strftime('%s', 'now', 'localtime', 'start of day', ?1, 'utc') AS INTEGER)",
            [format!("-{days_ago} days")],
            |r| r.get(0),
        )?)
    }

    pub fn stories(&self, f: &StoryFilter) -> Result<Vec<Story>> {
        let mut sql = format!("SELECT {STORY_COLS} FROM stories s");
        let mut conds: Vec<String> = Vec::new();
        let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

        let query = fts_query(&f.query);
        if let Some(q) = &query {
            sql.push_str(" JOIN stories_fts ON stories_fts.rowid = s.rowid");
            args.push(Box::new(q.clone()));
            conds.push(format!("stories_fts MATCH ?{}", args.len()));
        }
        if let Some(feed) = &f.feed_id {
            args.push(Box::new(feed.clone()));
            conds.push(format!("s.feed_id = ?{}", args.len()));
        }
        if let Some(folder) = &f.folder {
            args.push(Box::new(folder.clone()));
            conds.push(format!(
                "s.feed_id IN (SELECT id FROM feeds WHERE folder = ?{})",
                args.len()
            ));
        }
        if let Some(since) = f.since {
            args.push(Box::new(since));
            conds.push(format!("s.published >= ?{}", args.len()));
        }
        if let Some(until) = f.until {
            args.push(Box::new(until));
            conds.push(format!("s.published < ?{}", args.len()));
        }
        if f.unread_only {
            args.push(Box::new(now()));
            conds.push(format!(
                "s.read = 0 AND (s.snoozed_until IS NULL OR s.snoozed_until <= ?{})",
                args.len()
            ));
        }
        if f.focus_only {
            conds.push("s.score > 0".into());
        } else if !f.show_hidden {
            conds.push("s.score >= 0".into());
        }
        if !f.show_hidden {
            conds.push("(s.muted = 0 OR s.starred = 1)".into());
        }
        if !f.show_outdated {
            // Was ausdrücklich gemerkt ist, bleibt immer sichtbar.
            conds.push("(s.newer_id IS NULL OR s.starred = 1)".into());
        }
        if f.starred_only {
            conds.push("s.starred = 1".into());
        }
        if !conds.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conds.join(" AND "));
        }
        sql.push_str(match f.sort {
            Sort::Relevance if query.is_some() => " ORDER BY bm25(stories_fts), s.published DESC",
            Sort::Relevance | Sort::Newest => " ORDER BY s.published DESC",
            Sort::Oldest => " ORDER BY s.published ASC",
            Sort::Feed => {
                " ORDER BY (SELECT title FROM feeds WHERE id = s.feed_id) COLLATE NOCASE, s.feed_id, s.published DESC"
            }
        });
        let limit = if f.limit == 0 { DEFAULT_LIMIT } else { f.limit };
        sql.push_str(&format!(" LIMIT {limit}"));

        let mut stmt = self.conn.prepare(&sql)?;
        let params: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
        let rows = stmt.query_map(params.as_slice(), story_from_row)?.collect::<Result<_, _>>()?;
        Ok(rows)
    }

    // ---------- Nutzeraktionen (lokal + Outbox) ----------

    /// Wer die neueste Fassung gelesen hat, hat auch die überholten gelesen.
    pub fn set_read(&self, id: &str, read: bool) -> Result<()> {
        if read {
            self.mark_older_read(id)?;
        }
        self.set_one_read(id, read)
    }

    fn mark_older_read(&self, id: &str) -> Result<()> {
        let mut stmt = self.conn.prepare("SELECT id FROM stories WHERE newer_id = ?1 AND read = 0")?;
        let older: Vec<String> = stmt.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        older.iter().try_for_each(|old| self.set_one_read(old, true))
    }

    fn set_one_read(&self, id: &str, read: bool) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE stories SET read = ?2, read_at = CASE WHEN ?2 THEN ?3 ELSE NULL END
             WHERE id = ?1 AND read != ?2",
            params![id, read, now()],
        )?;
        if changed > 0 {
            self.enqueue(id, if read { Action::Read } else { Action::Unread })?;
        }
        Ok(())
    }

    pub fn set_starred(&self, id: &str, starred: bool) -> Result<()> {
        let changed = self.conn.execute(
            "UPDATE stories SET starred = ?2 WHERE id = ?1 AND starred != ?2",
            params![id, starred],
        )?;
        if changed > 0 {
            self.enqueue(id, if starred { Action::Star } else { Action::Unstar })?;
        }
        Ok(())
    }

    /// Schiebt einen Artikel auf: Er verschwindet bis `until` aus „Ungelesen“.
    pub fn snooze(&self, id: &str, until: Option<i64>) -> Result<()> {
        self.conn
            .execute("UPDATE stories SET snoozed_until = ?2 WHERE id = ?1", params![id, until])?;
        Ok(())
    }

    /// Markiert alle ungelesenen Artikel eines Feeds (oder aller Feeds),
    /// die vor `before` erschienen sind, als gelesen.
    pub fn mark_all_read(&mut self, feed_id: Option<&str>, before: i64) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM stories
                 WHERE read = 0 AND published < ?1 AND (?2 IS NULL OR feed_id = ?2)
                   AND (muted = 0 OR starred = 1)",
            )?;
            stmt.query_map(params![before, feed_id], |r| r.get(0))?.collect::<Result<_, _>>()?
        };
        let t = now();
        for id in &ids {
            tx.execute("UPDATE stories SET read = 1, read_at = ?2 WHERE id = ?1", params![id, t])?;
            tx.execute(
                "INSERT INTO outbox(story_id, action, created_at) VALUES (?1, 'read', ?2)",
                params![id, t],
            )?;
        }
        tx.commit()?;
        Ok(ids.len())
    }

    /// Vom Sync: Backend meldet „gelesen“ (z. B. auf dem Handy gelesen).
    pub fn mark_read_from_remote(&self, id: &str) -> Result<()> {
        self.mark_older_read(id)?;
        self.conn.execute(
            "UPDATE stories SET read = 1, read_at = ?2 WHERE id = ?1 AND read = 0",
            params![id, now()],
        )?;
        Ok(())
    }

    /// Vom Sync: übernimmt den Status eines anderen Geräts, ohne ihn zurückzumelden. Was hier noch
    /// auf das Senden wartet, hat Vorrang. `true`, wenn sich etwas geändert hat.
    pub fn apply_state(&self, s: &StoryState) -> Result<bool> {
        let Some(local) = self.local_state(&s.id)?.filter(|l| !l.pending) else { return Ok(false) };
        let mut changed = 0;
        match s.read {
            Some(true) if !local.read => {
                self.mark_read_from_remote(&s.id)?;
                changed += 1;
            }
            Some(false) if local.read => {
                changed +=
                    self.conn.execute("UPDATE stories SET read = 0, read_at = NULL WHERE id = ?1", params![s.id])?;
            }
            _ => {}
        }
        if let Some(starred) = s.starred {
            changed += self.conn.execute(
                "UPDATE stories SET starred = ?2 WHERE id = ?1 AND starred != ?2",
                params![s.id, starred],
            )?;
        }
        Ok(changed > 0)
    }

    /// Änderungen an gelesen/gemerkt nach dem Lesezeichen `after`. Ohne gültiges Lesezeichen alles,
    /// was gelesen oder gemerkt ist.
    pub fn state_changes(&self, after: Option<i64>) -> Result<StateChanges> {
        // Die höchste je vergebene Nummer, auch wenn der Artikel dazu schon aufgeräumt ist.
        let rev: i64 = self.conn.query_row(
            "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'changes'), 0)",
            [],
            |r| r.get(0),
        )?;
        let changes = match after.filter(|a| (0..=rev).contains(a)) {
            Some(after) => {
                let mut stmt = self.conn.prepare(
                    "SELECT s.id, s.read, s.starred FROM changes c JOIN stories s ON s.id = c.story_id
                     WHERE c.rev > ?1 ORDER BY c.rev",
                )?;
                stmt.query_map([after], |r| {
                    Ok(StoryState { id: r.get(0)?, read: Some(r.get(1)?), starred: Some(r.get(2)?) })
                })?
                .collect::<Result<_, _>>()?
            }
            None => {
                let mut stmt =
                    self.conn.prepare("SELECT id, read, starred FROM stories WHERE read = 1 OR starred = 1")?;
                stmt.query_map([], |r| {
                    let known = |on: bool| on.then_some(true);
                    Ok(StoryState { id: r.get(0)?, read: known(r.get(1)?), starred: known(r.get(2)?) })
                })?
                .collect::<Result<_, _>>()?
            }
        };
        Ok(StateChanges { cursor: Some(rev), changes })
    }

    /// Ungelesene Artikel abonnierter Feeds aus einem Zeitraum, neueste zuerst.
    pub fn unread_between(&self, from: i64, until: i64) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM stories WHERE read = 0 AND published >= ?1 AND published < ?2
               AND feed_id IN (SELECT id FROM feeds)
               AND id NOT IN (SELECT story_id FROM outbox) ORDER BY published DESC",
        )?;
        Ok(stmt.query_map([from, until], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    fn enqueue(&self, id: &str, action: Action) -> Result<()> {
        // Gegenläufige, noch nicht gesendete Aktion verwerfen statt beide zu senden.
        let opposite = match action {
            Action::Read => Action::Unread,
            Action::Unread => Action::Read,
            Action::Star => Action::Unstar,
            Action::Unstar => Action::Star,
        };
        let removed = self.conn.execute(
            "DELETE FROM outbox WHERE story_id = ?1 AND action = ?2",
            params![id, opposite.as_str()],
        )?;
        if removed == 0 {
            self.conn.execute(
                "INSERT INTO outbox(story_id, action, created_at) VALUES (?1, ?2, ?3)",
                params![id, action.as_str(), now()],
            )?;
        }
        Ok(())
    }

    pub fn outbox(&self) -> Result<Vec<(i64, String, Action)>> {
        let mut stmt = self.conn.prepare("SELECT id, story_id, action FROM outbox ORDER BY id")?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
            .filter_map(|r| r.ok())
            .filter_map(|(id, s, a)| Action::parse(&a).map(|a| (id, s, a)))
            .collect();
        Ok(rows)
    }

    pub fn outbox_remove(&self, ids: &[i64]) -> Result<()> {
        let mut stmt = self.conn.prepare("DELETE FROM outbox WHERE id = ?1")?;
        for id in ids {
            stmt.execute([id])?;
        }
        Ok(())
    }

    // ---------- Wartung ----------

    /// Prüft Datenbank und Suchindex. Gibt eine lesbare Liste der Befunde zurück.
    pub fn check(&self) -> Result<Vec<String>> {
        let mut out = Vec::new();
        let mut stmt = self.conn.prepare("PRAGMA integrity_check")?;
        let rows: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        out.push(format!("Datenbank: {}", rows.join("; ")));
        let fts = self
            .conn
            .execute("INSERT INTO stories_fts(stories_fts, rank) VALUES ('integrity-check', 1)", []);
        out.push(match fts {
            Ok(_) => "Suchindex: ok".into(),
            Err(e) => format!("Suchindex: FEHLER ({e})"),
        });
        Ok(out)
    }

    /// Baut den Suchindex komplett neu aus den Artikeln auf.
    pub fn rebuild_search_index(&self) -> Result<()> {
        self.conn.execute("INSERT INTO stories_fts(stories_fts) VALUES ('rebuild')", [])?;
        Ok(())
    }

    // ---------- Aufbewahrung ----------

    // ---------- Regeln für Wörter ----------

    /// Alle Regeln mit der Anzahl betroffener Artikel, neueste zuerst.
    pub fn rules(&self) -> Result<Vec<(Rule, usize)>> {
        let mut stmt = self.conn.prepare("SELECT id, text, feed_id, effect FROM mutes ORDER BY id DESC")?;
        let rules: Vec<Rule> = stmt
            .query_map([], |r| Ok(Rule { id: r.get(0)?, text: r.get(1)?, feed_id: r.get(2)?, effect: effect_from(r, 3)? }))?
            .collect::<Result<_, _>>()?;
        rules.into_iter().map(|r| Ok((r.clone(), self.rule_matches(&r.text, r.feed_id.as_deref())?.len()))).collect()
    }

    /// Titel der Artikel, die eine Regel treffen würde, neueste zuerst.
    pub fn rule_matches(&self, text: &str, feed_id: Option<&str>) -> Result<Vec<String>> {
        let Some(m) = Matcher::new(text, feed_id) else { return Ok(Vec::new()) };
        let mut stmt = self.conn.prepare("SELECT feed_id, title, tags FROM stories ORDER BY published DESC")?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let title: String = r.get(1)?;
            if m.matches(r.get_ref(0)?.as_str()?, &title, r.get_ref(2)?.as_str()?) {
                out.push(title);
            }
        }
        Ok(out)
    }

    /// Legt eine Regel an. `false`, wenn es sie schon gibt oder der Text nichts Suchbares enthält.
    pub fn add_rule(&mut self, text: &str, feed_id: Option<&str>, effect: Effect) -> Result<bool> {
        let text = text.trim();
        if Matcher::new(text, feed_id).is_none() {
            return Ok(false);
        }
        let n = self.conn.execute(
            "INSERT INTO mutes(text, feed_id, effect) SELECT ?1, ?2, ?3
             WHERE NOT EXISTS (SELECT 1 FROM mutes WHERE text = ?1 COLLATE NOCASE AND feed_id IS ?2 AND effect = ?3)",
            params![text, feed_id, effect.as_str()],
        )?;
        self.apply_rules()?;
        Ok(n > 0)
    }

    pub fn remove_rule(&mut self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM mutes WHERE id = ?1", [id])?;
        self.apply_rules()
    }

    fn rule_list(&self) -> Result<Vec<WordRule>> {
        let mut stmt = self.conn.prepare("SELECT text, feed_id, effect FROM mutes ORDER BY id")?;
        Ok(stmt.query_map([], |r| Ok(WordRule { text: r.get(0)?, feed_id: r.get(1)?, effect: effect_from(r, 2)? }))?.collect::<Result<_, _>>()?)
    }

    /// Ergänzt und löscht Regeln in einem Schritt und gibt zurück, wie viele sich geändert haben.
    fn change_rules<'a>(
        &mut self,
        add: impl Iterator<Item = &'a WordRule>,
        remove: impl Iterator<Item = &'a WordRule>,
    ) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut n = 0;
        for m in remove {
            n += tx.execute(
                "DELETE FROM mutes WHERE text = ?1 COLLATE NOCASE AND feed_id IS ?2 AND effect = ?3",
                params![m.text, m.feed_id, m.effect.as_str()],
            )?;
        }
        for m in add.filter(|m| Matcher::new(&m.text, None).is_some()) {
            n += tx.execute(
                "INSERT INTO mutes(text, feed_id, effect) SELECT ?1, ?2, ?3
                 WHERE NOT EXISTS
                     (SELECT 1 FROM mutes WHERE text = ?1 COLLATE NOCASE AND feed_id IS ?2 AND effect = ?3)",
                params![m.text.trim(), m.feed_id, m.effect.as_str()],
            )?;
        }
        tx.commit()?;
        if n > 0 {
            self.apply_rules()?;
        }
        Ok(n)
    }

    /// Gerät: eigene Regeln und der Stand nach dem letzten Abgleich.
    pub fn rules_to_sync(&self) -> Result<RuleSync> {
        let base = self.get_kv(RULES_BASE)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        Ok(RuleSync { base, rules: self.rule_list()? })
    }

    /// Gerät: übernimmt den gemeinsamen Stand. Was seit `sent` hier geändert wurde, bleibt für den
    /// nächsten Abgleich stehen.
    pub fn adopt_rules(&mut self, sent: &RuleSync, shared: &SharedRules) -> Result<usize> {
        let add = shared.rules.iter().filter(|m| !m.is_in(&sent.rules));
        let n = self.change_rules(add, sent.rules.iter().filter(|m| !m.is_in(&shared.rules)))?;
        self.set_kv(RULES_BASE, &serde_json::to_string(shared)?)?;
        Ok(n)
    }

    /// Server: arbeitet die Änderungen eines Geräts ein und gibt den gemeinsamen Stand zurück.
    /// `store` ist die Kennung dieser Datenbank.
    pub fn merge_rules(&mut self, store: &str, device: &RuleSync) -> Result<SharedRules> {
        let base: &[WordRule] = if device.base.store == store { &device.base.rules } else { &[] };
        let add = device.rules.iter().filter(|m| !m.is_in(base));
        self.change_rules(add, base.iter().filter(|m| !m.is_in(&device.rules)))?;
        Ok(SharedRules { store: store.into(), rules: self.rule_list()? })
    }

    /// Wendet die Regeln auf alle Artikel an, nach Änderungen und nach jedem Sync.
    /// Der Gelesen-Status bleibt unberührt, so lässt sich jede Regel folgenlos zurücknehmen.
    pub fn apply_rules(&mut self) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let matchers = |effect| matchers(&tx, effect);
            let (mute, highlight) = (matchers(Effect::Mute)?, matchers(Effect::Highlight)?);
            let mut changed = Vec::new();
            let mut stmt = tx.prepare("SELECT rowid, feed_id, title, tags, muted, highlighted FROM stories")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let (feed, title, tags) = (r.get_ref(1)?.as_str()?, r.get_ref(2)?.as_str()?, r.get_ref(3)?.as_str()?);
                let hit = |rules: &[Matcher]| rules.iter().any(|m| m.matches(feed, title, tags));
                let state = (hit(&mute), hit(&highlight));
                if state != (r.get::<_, bool>(4)?, r.get::<_, bool>(5)?) {
                    changed.push((r.get::<_, i64>(0)?, state));
                }
            }
            let mut stmt = tx.prepare("UPDATE stories SET muted = ?2, highlighted = ?3 WHERE rowid = ?1")?;
            for (rowid, (muted, highlighted)) in changed {
                stmt.execute(params![rowid, muted, highlighted])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// IDs aller hervorgehobenen Artikel.
    pub fn highlighted(&self) -> Result<HashSet<String>> {
        let mut stmt = self.conn.prepare("SELECT id FROM stories WHERE highlighted = 1")?;
        Ok(stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    /// Merkt von den neuen Artikeln `ids` die, auf die eine Regel passt. Nur neue, damit ein
    /// entfernter Stern nicht wiederkommt. Gelesenes und Ausgeblendetes bleibt, wie es ist.
    pub fn star_by_rules(&self, ids: &[String]) -> Result<usize> {
        let rules = matchers(&self.conn, Effect::Star)?;
        if rules.is_empty() {
            return Ok(0);
        }
        let mut n = 0;
        let mut stmt = self.conn.prepare(
            "SELECT feed_id, title, tags FROM stories WHERE id = ?1 AND starred = 0 AND read = 0 AND muted = 0",
        )?;
        for id in ids {
            let story: Option<(String, String, String)> =
                stmt.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?;
            if story.is_some_and(|(feed, title, tags)| rules.iter().any(|m| m.matches(&feed, &title, &tags))) {
                self.set_starred(id, true)?;
                n += 1;
            }
        }
        Ok(n)
    }

    // ---------- Volltext ----------

    /// Von der Webseite nachgeladener Artikel, bereinigtes HTML.
    pub fn full_text(&self, id: &str) -> Result<Option<String>> {
        let text = self.conn.query_row("SELECT full_text FROM stories WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(text.flatten())
    }

    pub fn set_full_text(&self, id: &str, html: &str) -> Result<()> {
        self.conn.execute("UPDATE stories SET full_text = ?2 WHERE id = ?1", params![id, html])?;
        Ok(())
    }

    /// Ungelesene Artikel seit `since`, deren Volltext noch fehlt, die neuesten zuerst.
    /// Nach zwei vergeblichen Versuchen bleiben sie außen vor.
    pub fn without_full_text(&self, since: i64, limit: u32) -> Result<Vec<Story>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {STORY_COLS} FROM stories s
             WHERE s.read = 0 AND s.muted = 0 AND s.newer_id IS NULL AND s.published >= ?1
               AND s.full_text IS NULL AND s.full_tries < 2 AND s.url LIKE 'http%'
             ORDER BY s.published DESC LIMIT ?2"
        ))?;
        let list = stmt.query_map(params![since, limit], story_from_row)?.collect::<Result<_, _>>()?;
        Ok(list)
    }

    pub fn count_full_text_try(&self, id: &str) -> Result<()> {
        self.conn.execute("UPDATE stories SET full_tries = full_tries + 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    // ---------- Doppelte und ähnliche Artikel ----------

    /// Sucht überholte Fassungen und ähnliche Artikel im ganzen Cache.
    pub fn update_relations(&mut self) -> Result<()> {
        let docs = {
            let mut stmt = self.conn.prepare("SELECT id, feed_id, title, url, content, published FROM stories")?;
            stmt.query_map([], |r| {
                Ok(Doc {
                    id: r.get(0)?,
                    feed_id: r.get(1)?,
                    title: r.get(2)?,
                    url: r.get(3)?,
                    content: r.get(4)?,
                    published: r.get(5)?,
                })
            })?
            .collect::<Result<_, _>>()?
        };
        let relations = analyze(docs);
        let tx = self.conn.transaction()?;
        tx.execute("UPDATE stories SET newer_id = NULL WHERE newer_id IS NOT NULL", [])?;
        tx.execute("DELETE FROM similar", [])?;
        {
            let mut stmt = tx.prepare("UPDATE stories SET newer_id = ?2 WHERE id = ?1")?;
            for (old, new) in &relations.outdated {
                stmt.execute([old, new])?;
            }
            let mut stmt = tx.prepare("INSERT INTO similar(story_id, other_id, score) VALUES (?1, ?2, ?3)")?;
            for (a, b, score) in &relations.similar {
                stmt.execute(params![a, b, score])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Artikel anderer Blogs zum selben Thema, ähnlichste zuerst.
    pub fn similar(&self, id: &str) -> Result<Vec<Story>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {STORY_COLS} FROM similar x JOIN stories s ON s.id = x.other_id
             WHERE x.story_id = ?1 AND s.score >= 0 AND s.muted = 0 ORDER BY x.score DESC"
        ))?;
        Ok(stmt.query_map([id], story_from_row)?.collect::<Result<_, _>>()?)
    }

    /// Anzahl ähnlicher Artikel je Artikel.
    pub fn similar_counts(&self) -> Result<HashMap<String, u32>> {
        self.counts(
            "SELECT x.story_id, COUNT(*) FROM similar x JOIN stories s ON s.id = x.other_id
             WHERE s.score >= 0 AND s.muted = 0 GROUP BY x.story_id",
        )
    }

    /// Anzahl überholter Fassungen je aktuellem Artikel.
    pub fn outdated_counts(&self) -> Result<HashMap<String, u32>> {
        self.counts("SELECT newer_id, COUNT(*) FROM stories WHERE newer_id IS NOT NULL GROUP BY newer_id")
    }

    /// Zu jedem Artikel die IDs ähnlicher Artikel anderer Blogs.
    pub fn similar_ids(&self) -> Result<HashMap<String, Vec<String>>> {
        let mut stmt = self.conn.prepare("SELECT story_id, other_id FROM similar ORDER BY score DESC")?;
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            out.entry(r.get(0)?).or_default().push(r.get(1)?);
        }
        Ok(out)
    }

    fn counts(&self, sql: &str) -> Result<HashMap<String, u32>> {
        let mut stmt = self.conn.prepare(sql)?;
        Ok(stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
    }

    /// Räumt alte Artikel nach den Aufbewahrungsregeln auf.
    pub fn cleanup(&self, r: &Retention) -> Result<usize> {
        let t = now();
        let day = 86_400;
        let n = self.conn.execute(
            "DELETE FROM stories
             WHERE NOT (?1 AND starred = 1)
               AND id NOT IN (SELECT story_id FROM outbox)
               AND ((read = 1 AND COALESCE(read_at, fetched_at) < ?2)
                 OR (read = 0 AND published < ?3 AND fetched_at < ?3))",
            params![r.keep_starred, t - r.read_days * day, t - r.unread_days * day],
        )?;
        Ok(n)
    }
}

fn effect_from(r: &Row, col: usize) -> rusqlite::Result<Effect> {
    Ok(Effect::parse(r.get_ref(col)?.as_str()?).unwrap_or_default())
}

fn matchers(conn: &Connection, effect: Effect) -> Result<Vec<Matcher>> {
    let mut stmt = conn.prepare("SELECT text, feed_id FROM mutes WHERE effect = ?1")?;
    let rules = stmt
        .query_map([effect.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rules.into_iter().filter_map(|(text, feed)| Matcher::new(&text, feed.as_deref())).collect())
}

/// Ergänzt ältere Datenbanken um neue Spalten.
fn migrate(conn: &Connection) -> Result<()> {
    let has_favicon: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('feeds') WHERE name = 'favicon'",
        [],
        |r| r.get(0),
    )?;
    if !has_favicon {
        conn.execute_batch("ALTER TABLE feeds ADD COLUMN favicon TEXT NOT NULL DEFAULT ''")?;
    }
    // Verweist bei überholten Fassungen auf den neuesten Artikel.
    let has_newer: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('stories') WHERE name = 'newer_id'",
        [],
        |r| r.get(0),
    )?;
    if !has_newer {
        conn.execute_batch("ALTER TABLE stories ADD COLUMN newer_id TEXT")?;
    }
    conn.execute_batch("CREATE INDEX IF NOT EXISTS stories_newer ON stories(newer_id) WHERE newer_id IS NOT NULL")?;
    let has_full_text: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('stories') WHERE name = 'full_text'",
        [],
        |r| r.get(0),
    )?;
    if !has_full_text {
        conn.execute_batch("ALTER TABLE stories ADD COLUMN full_text TEXT")?;
    }
    let has_tries: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('stories') WHERE name = 'full_tries'",
        [],
        |r| r.get(0),
    )?;
    if !has_tries {
        conn.execute_batch("ALTER TABLE stories ADD COLUMN full_tries INTEGER NOT NULL DEFAULT 0")?;
    }
    // Früher las der Index direkt aus `stories` und kannte beim Neuaufbau keine Volltexte.
    let has_search: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM sqlite_master WHERE name = 'stories_fts' AND sql LIKE '%stories_search%'",
        [],
        |r| r.get(0),
    )?;
    if !has_search {
        conn.execute_batch(&format!("BEGIN IMMEDIATE; {SEARCH} COMMIT;"))?;
    }
    let has_muted: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('stories') WHERE name = 'muted'",
        [],
        |r| r.get(0),
    )?;
    if !has_muted {
        conn.execute_batch("ALTER TABLE stories ADD COLUMN muted INTEGER NOT NULL DEFAULT 0")?;
    }
    let has_effect: bool = conn.query_row(
        "SELECT COUNT(*) > 0 FROM pragma_table_info('mutes') WHERE name = 'effect'",
        [],
        |r| r.get(0),
    )?;
    if !has_effect {
        conn.execute_batch(
            "BEGIN IMMEDIATE;
             ALTER TABLE mutes ADD COLUMN effect TEXT NOT NULL DEFAULT 'mute';
             ALTER TABLE stories ADD COLUMN highlighted INTEGER NOT NULL DEFAULT 0;
             COMMIT;",
        )?;
    }
    Ok(())
}

const STORY_COLS: &str = "s.id, s.feed_id, s.title, s.author, s.url, s.content, s.tags, \
                          s.published, s.score, s.read, s.starred, s.snoozed_until";

fn story_from_row(r: &Row) -> rusqlite::Result<Story> {
    let tags: String = r.get(6)?;
    Ok(Story {
        id: r.get(0)?,
        feed_id: r.get(1)?,
        title: r.get(2)?,
        author: r.get(3)?,
        url: r.get(4)?,
        content: r.get(5)?,
        tags: tags.split(", ").filter(|t| !t.is_empty()).map(String::from).collect(),
        published: r.get(7)?,
        score: r.get(8)?,
        read: r.get(9)?,
        starred: r.get(10)?,
        snoozed_until: r.get(11)?,
    })
}

/// Wandelt Nutzereingabe in eine sichere FTS5-Abfrage: jedes Wort als
/// Präfixsuche, alle Wörter müssen vorkommen. Gibt `None` bei leerer Eingabe.
fn fts_query(input: &str) -> Option<String> {
    let terms: Vec<String> = input
        .split_whitespace()
        .map(|w| w.replace('"', ""))
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{w}\"*"))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story(id: &str, title: &str, published: i64) -> Story {
        Story {
            id: id.into(),
            feed_id: "1".into(),
            title: title.into(),
            author: "Ada".into(),
            url: String::new(),
            content: "<p>Ein Artikel über Rust und Async</p>".into(),
            tags: vec!["rust".into()],
            published,
            score: 0,
            read: false,
            starred: false,
            snoozed_until: None,
        }
    }

    #[test]
    fn search_finds_prefix_and_survives_quotes() {
        let db = Db::open_in_memory().unwrap();
        db.insert_story(&story("a", "Neues in Tokio", now()), false).unwrap();
        db.insert_story(&story("b", "Kochrezepte", now()), false).unwrap();
        let f = StoryFilter { query: "tok".into(), ..Default::default() };
        let hits = db.stories(&f).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "a");
        let f = StoryFilter { query: "\"broken".into(), ..Default::default() };
        assert!(db.stories(&f).unwrap().is_empty());
    }

    #[test]
    fn sorts_stories() {
        let mut db = Db::open_in_memory().unwrap();
        let feed = |id: &str, title: &str| Feed {
            id: id.into(),
            title: title.into(),
            folder: String::new(),
            site_url: String::new(),
            favicon: String::new(),
        };
        db.replace_feeds(&[feed("1", "Zoo"), feed("2", "apfel")]).unwrap();
        for (id, feed_id, published) in [("a", "1", 10), ("b", "2", 20), ("c", "1", 30)] {
            db.insert_story(&Story { feed_id: feed_id.into(), ..story(id, "Rust", published) }, false).unwrap();
        }
        let ids = |sort, query: &str| {
            let f = StoryFilter { sort, query: query.into(), ..Default::default() };
            db.stories(&f).unwrap().into_iter().map(|s| s.id).collect::<String>()
        };
        assert_eq!(ids(Sort::Newest, ""), "cba");
        assert_eq!(ids(Sort::Oldest, ""), "abc");
        assert_eq!(ids(Sort::Feed, ""), "bca");
        assert_eq!(ids(Sort::Oldest, "rust"), "abc");
    }

    #[test]
    fn full_text_is_searchable_until_article_changes() {
        let db = Db::open_in_memory().unwrap();
        let s = story("1", "Akku", now());
        db.insert_story(&s, false).unwrap();
        let hits = |q: &str| db.stories(&StoryFilter { query: q.into(), ..Default::default() }).unwrap().len();
        db.set_full_text("1", "<p>Lithiumschwefel</p>").unwrap();
        assert_eq!(hits("lithiumschwefel"), 1);
        db.update_story_content(&s, false).unwrap();
        assert!(db.full_text("1").unwrap().is_some());
        db.update_story_content(&Story { content: "Neufassung".into(), ..s }, false).unwrap();
        assert_eq!(db.full_text("1").unwrap(), None);
        assert_eq!((hits("lithiumschwefel"), hits("neufassung")), (0, 1));
    }

    #[test]
    fn check_and_repair_know_full_texts() {
        let db = Db::open_in_memory().unwrap();
        let ok = |db: &Db| assert_eq!(db.check().unwrap(), ["Datenbank: ok", "Suchindex: ok"]);
        let hits = |db: &Db, q: &str| db.stories(&StoryFilter { query: q.into(), ..Default::default() }).unwrap().len();
        db.insert_story(&Story { content: "Kurzfassung".into(), ..story("1", "Akku", now()) }, false).unwrap();
        db.set_full_text("1", "<p>Lithiumschwefel</p>").unwrap();
        ok(&db);
        db.rebuild_search_index().unwrap();
        ok(&db);
        assert_eq!((hits(&db, "lithiumschwefel"), hits(&db, "kurzfassung")), (1, 0));
        db.set_full_text("1", "<p>Natrium</p>").unwrap();
        assert_eq!((hits(&db, "lithiumschwefel"), hits(&db, "natrium")), (0, 1));
        // Eine kaputte Suche muss die Prüfung weiterhin melden.
        db.conn.execute("INSERT INTO stories_fts(rowid, title) VALUES (99, 'verwaist')", []).unwrap();
        assert!(db.check().unwrap()[1].contains("FEHLER"));
        db.rebuild_search_index().unwrap();
        ok(&db);
        db.conn.execute("DELETE FROM stories", []).unwrap();
        ok(&db);
    }

    #[test]
    fn old_search_index_is_converted() {
        let db = Db::open_in_memory().unwrap();
        db.insert_story(&story("1", "Akku", now()), false).unwrap();
        db.conn
            .execute_batch(
                "DROP TABLE stories_fts; DROP VIEW stories_search;
                 CREATE VIRTUAL TABLE stories_fts USING fts5(
                     title, author, tags, content, content = 'stories', content_rowid = 'rowid',
                     tokenize = 'unicode61 remove_diacritics 2');
                 INSERT INTO stories_fts(stories_fts) VALUES ('rebuild');",
            )
            .unwrap();
        db.set_full_text("1", "<p>Lithiumschwefel</p>").unwrap();
        assert!(db.check().unwrap()[1].contains("FEHLER"), "der alte Fehlalarm");
        migrate(&db.conn).unwrap();
        assert_eq!(db.check().unwrap()[1], "Suchindex: ok");
        let f = StoryFilter { query: "lithiumschwefel".into(), ..Default::default() };
        assert_eq!(db.stories(&f).unwrap().len(), 1);
    }

    #[test]
    fn records_state_changes_for_other_devices() {
        let mut db = Db::open_in_memory().unwrap();
        for id in ["a", "b", "c"] {
            db.insert_story(&story(id, id, 100), id == "c").unwrap();
        }
        let state = |id: &str, read, starred| StoryState { id: id.into(), read, starred };
        // Erste Abfrage: nur was gelesen oder gemerkt ist, ohne „ungelesen“ zu behaupten.
        let first = db.state_changes(None).unwrap();
        assert_eq!((first.cursor, first.changes), (Some(0), vec![state("c", Some(true), None)]));
        db.set_read("a", true).unwrap();
        db.set_starred("b", true).unwrap();
        db.set_read("a", false).unwrap();
        let next = db.state_changes(first.cursor).unwrap();
        assert_eq!(next.changes, [state("b", Some(false), Some(true)), state("a", Some(false), Some(false))]);
        assert!(db.state_changes(next.cursor).unwrap().changes.is_empty());
        assert_eq!(db.mark_all_read(None, 200).unwrap(), 2);
        assert_eq!(db.state_changes(next.cursor).unwrap().changes.len(), 2);
        // Lesezeichen einer früheren Datenbank: von vorn.
        assert_eq!(db.state_changes(Some(999)).unwrap().changes.len(), 3);
    }

    #[test]
    fn local_actions_win_over_other_devices() {
        let db = Db::open_in_memory().unwrap();
        db.insert_story(&story("a", "a", 100), false).unwrap();
        db.insert_story(&story("b", "b", 100), true).unwrap();
        let state = |id: &str, read| StoryState { id: id.into(), read: Some(read), starred: Some(true) };
        assert!(db.apply_state(&state("a", true)).unwrap() && db.apply_state(&state("b", false)).unwrap());
        let get = |id| db.story(id).unwrap().unwrap();
        assert!(get("a").read && get("a").starred && !get("b").read);
        assert!(db.outbox().unwrap().is_empty(), "nichts zurückmelden");
        assert!(!db.apply_state(&state("a", true)).unwrap());
        db.set_read("a", false).unwrap();
        assert!(!db.apply_state(&state("a", true)).unwrap() && !get("a").read);
        assert!(!db.apply_state(&state("unbekannt", true)).unwrap());
    }

    #[test]
    fn filters_by_time() {
        let db = Db::open_in_memory().unwrap();
        for (id, at) in [("a", 100), ("b", 200), ("c", 300)] {
            db.insert_story(&story(id, id, at), false).unwrap();
        }
        let ids = |since, until| {
            let f = StoryFilter { since, until, ..Default::default() };
            db.stories(&f).unwrap().into_iter().map(|s| s.id).collect::<String>()
        };
        assert_eq!((ids(Some(200), None), ids(Some(100), Some(300))), ("cb".into(), "ba".into()));
    }

    #[test]
    fn muted_stories_disappear_and_come_back() {
        let mut db = Db::open_in_memory().unwrap();
        let f = Feed { id: "1".into(), title: "x".into(), folder: "".into(), site_url: "".into(), favicon: "".into() };
        db.replace_feeds(&[f]).unwrap();
        for (id, title) in [("ad", "Anzeige: Lego"), ("star", "Anzeige: Gemerkt"), ("ok", "Neue Grafikkarte")] {
            db.insert_story(&Story { starred: id == "star", ..story(id, title, now()) }, false).unwrap();
        }
        let ids = |db: &Db, show_hidden| {
            let list = db.stories(&StoryFilter { show_hidden, ..Default::default() }).unwrap();
            let mut ids: Vec<_> = list.into_iter().map(|s| s.id).collect();
            ids.sort();
            ids
        };
        assert!(db.add_rule(" Anzeige: ", None, Effect::Mute).unwrap());
        assert!(!db.add_rule("anzeige:", None, Effect::Mute).unwrap(), "doppelte Regel");
        assert!(!db.add_rule(":", None, Effect::Mute).unwrap());
        assert_eq!(ids(&db, false), ["ok", "star"]);
        assert_eq!(ids(&db, true).len(), 3);
        assert_eq!(db.feeds_with_unread(false).unwrap()[0].1, 2);
        let rules = db.rules().unwrap();
        assert_eq!((rules.len(), rules[0].1), (1, 2));
        // „Alles gelesen“ lässt Ausgeblendetes in Ruhe.
        assert_eq!(db.mark_all_read(None, now() + 10).unwrap(), 2);
        db.remove_rule(rules[0].0.id).unwrap();
        assert_eq!(ids(&db, false).len(), 3);
        assert!(!db.story("ad").unwrap().unwrap().read);
    }

    #[test]
    fn rules_highlight_and_star() {
        let mut db = Db::open_in_memory().unwrap();
        let add = |db: &Db, id: &str, title: &str, read| db.insert_story(&story(id, title, now()), read).unwrap();
        add(&db, "alt", "Rust 1.99 ist da", false);
        assert!(db.add_rule("Rust 1", None, Effect::Highlight).unwrap());
        assert!(db.add_rule("rust 1", None, Effect::Star).unwrap(), "gleiches Wort, andere Wirkung");
        assert!(!db.add_rule("RUST 1", None, Effect::Star).unwrap());
        assert_eq!(db.highlighted().unwrap(), HashSet::from(["alt".to_string()]));
        assert!(!db.story("alt").unwrap().unwrap().starred, "gemerkt werden nur neue Artikel");
        assert_eq!(db.stories(&StoryFilter::default()).unwrap().len(), 1, "nichts ausgeblendet");

        add(&db, "neu", "Rust 1.100 ist da", false);
        add(&db, "gelesen", "Rust 1.100 im Test", true);
        add(&db, "anderes", "Go 2", false);
        add(&db, "stumm", "Anzeige: Rust 1 lernen", false);
        db.add_rule("Anzeige:", None, Effect::Mute).unwrap();
        let ids = ["neu", "gelesen", "anderes", "stumm"].map(String::from);
        assert_eq!(db.star_by_rules(&ids).unwrap(), 1);
        assert!(db.story("neu").unwrap().unwrap().starred);
        assert_eq!(db.outbox().unwrap().len(), 1, "geht auch an NewsBlur");
        assert_eq!(db.highlighted().unwrap().len(), 4);
        for (rule, _) in db.rules().unwrap() {
            db.remove_rule(rule.id).unwrap();
        }
        assert!(db.highlighted().unwrap().is_empty() && db.story("neu").unwrap().unwrap().starred);
    }

    #[test]
    fn mutes_are_merged_between_devices() {
        let mut server = Db::open_in_memory().unwrap();
        let (mut mac, mut pc) = (Db::open_in_memory().unwrap(), Db::open_in_memory().unwrap());
        let sync = |device: &mut Db, server: &mut Db, store: &str| {
            let sent = device.rules_to_sync().unwrap();
            let shared = server.merge_rules(store, &sent).unwrap();
            device.adopt_rules(&sent, &shared).unwrap()
        };
        let texts = |db: &Db| {
            let mut t: Vec<String> = db.rule_list().unwrap().into_iter().map(|m| m.text).collect();
            t.sort();
            t.join(",")
        };
        let remove = |db: &mut Db, text: &str| {
            let id = db.rules().unwrap().into_iter().find(|(r, _)| r.text == text).unwrap().0.id;
            db.remove_rule(id).unwrap();
        };
        // Beide hatten schon Regeln: zusammenlegen, ohne Doppelte.
        mac.add_rule("Anzeige:", None, Effect::Mute).unwrap();
        mac.add_rule("Lego", Some("1"), Effect::Mute).unwrap();
        pc.add_rule("anzeige:", None, Effect::Mute).unwrap();
        pc.add_rule("Fußball", None, Effect::Mute).unwrap();
        assert_eq!(sync(&mut mac, &mut server, "s1"), 0);
        assert_eq!(sync(&mut pc, &mut server, "s1"), 1);
        assert_eq!(sync(&mut mac, &mut server, "s1"), 1);
        assert_eq!((texts(&mac), texts(&pc)), ("Anzeige:,Fußball,Lego".into(), "Fußball,Lego,anzeige:".into()));
        assert_eq!((sync(&mut mac, &mut server, "s1"), sync(&mut pc, &mut server, "s1")), (0, 0));
        // Gelöscht bleibt gelöscht, auch wenn das andere Gerät die Regel noch hat.
        remove(&mut pc, "anzeige:");
        sync(&mut pc, &mut server, "s1");
        assert_eq!((sync(&mut mac, &mut server, "s1"), texts(&mac)), (1, "Fußball,Lego".into()));
        // Während des Abgleichs geändert: geht nicht verloren.
        let sent = mac.rules_to_sync().unwrap();
        mac.add_rule("Neu", None, Effect::Mute).unwrap();
        remove(&mut mac, "Lego");
        let shared = server.merge_rules("s1", &sent).unwrap();
        mac.adopt_rules(&sent, &shared).unwrap();
        assert_eq!(texts(&mac), "Fußball,Neu");
        sync(&mut mac, &mut server, "s1");
        assert_eq!(texts(&server), "Fußball,Neu");
        // Neu eingerichteter Server: Die Geräte füllen ihn wieder auf.
        let mut fresh = Db::open_in_memory().unwrap();
        assert_eq!((sync(&mut mac, &mut fresh, "s2"), texts(&fresh)), (0, "Fußball,Neu".into()));
    }

    #[test]
    fn outdated_versions_are_hidden_and_read_together() {
        let mut db = Db::open_in_memory().unwrap();
        let f = Feed { id: "1".into(), title: "x".into(), folder: "".into(), site_url: "".into(), favicon: "".into() };
        db.replace_feeds(&[f]).unwrap();
        for (id, title, age) in [("old", "Xbox Ausfall gestört", 100), ("new", "Xbox Ausfall behoben (Update)", 0)] {
            let s = Story { url: "https://a.de/xbox".into(), ..story(id, title, now() - age) };
            db.insert_story(&s, false).unwrap();
        }
        db.update_relations().unwrap();
        let ids = |show_outdated| {
            let list = db.stories(&StoryFilter { show_outdated, ..Default::default() }).unwrap();
            list.into_iter().map(|s| s.id).collect::<Vec<_>>()
        };
        assert_eq!(ids(false), ["new"]);
        assert_eq!(ids(true), ["new", "old"]);
        assert_eq!(db.feeds_with_unread(false).unwrap()[0].1, 1);
        assert_eq!(db.feeds_with_unread(true).unwrap()[0].1, 2);
        assert_eq!(db.outdated_counts().unwrap()["new"], 1);
        db.set_read("new", true).unwrap();
        assert!(db.story("old").unwrap().unwrap().read);
        assert_eq!(db.outbox().unwrap().len(), 2);
    }

    #[test]
    fn read_toggle_cancels_outbox() {
        let db = Db::open_in_memory().unwrap();
        db.insert_story(&story("a", "x", now()), false).unwrap();
        db.set_read("a", true).unwrap();
        assert_eq!(db.outbox().unwrap().len(), 1);
        db.set_read("a", false).unwrap();
        assert!(db.outbox().unwrap().is_empty());
    }

    #[test]
    fn cleanup_keeps_recent_unread_and_starred() {
        let db = Db::open_in_memory().unwrap();
        let old = now() - 200 * 86_400;
        db.insert_story(&story("fresh", "x", now()), false).unwrap();
        db.insert_story(&story("old", "x", old), false).unwrap();
        let mut starred = story("star", "x", old);
        starred.starred = true;
        db.insert_story(&starred, false).unwrap();
        // fetched_at ist "jetzt" – alte Artikel, die gerade erst geholt wurden,
        // bleiben also erst einmal. Zum Testen fetched_at zurückdatieren:
        db.conn.execute("UPDATE stories SET fetched_at = ?1 WHERE id != 'fresh'", [old]).unwrap();
        let removed = db.cleanup(&Retention::default()).unwrap();
        assert_eq!(removed, 1);
        assert!(db.story("old").unwrap().is_none());
        assert!(db.story("star").unwrap().is_some());
    }
}
