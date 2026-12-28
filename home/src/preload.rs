//! Lädt neue Artikel nach dem Sync vorab komplett, einen nach dem anderen und mit Pausen.

use anyhow::Result;
use reader_core::{now, Db, Story};
use std::collections::BTreeSet;
use std::time::Duration;

use crate::page::Reach;
use crate::web;

/// Blogs, bei denen das Vorabladen abgeschaltet ist.
const OFF_KEY: &str = "preload_off";
/// Älteres lädt der Server erst beim Öffnen.
const DAYS: i64 = 3;
const LIMIT: u32 = 200;
const PAUSE: Duration = Duration::from_secs(2);

fn off(db: &Db) -> Result<BTreeSet<String>> {
    Ok(db.get_kv(OFF_KEY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
}

pub fn is_on(db: &Db, feed: &str) -> Result<bool> {
    Ok(!off(db)?.contains(feed))
}

pub fn set(db: &Db, feed: &str, on: bool) -> Result<()> {
    let mut off = off(db)?;
    if on { off.remove(feed) } else { off.insert(feed.into()) };
    db.set_kv(OFF_KEY, &serde_json::to_string(&off)?)
}

fn waiting(db: &Db) -> Result<Vec<Story>> {
    let off = off(db)?;
    let mut list = db.without_full_text(now() - DAYS * 86_400, LIMIT)?;
    list.retain(|s| !off.contains(&s.feed_id));
    Ok(list)
}

/// Gibt zurück, wie viele Artikel geladen wurden und bei wie vielen es nicht ging.
pub fn run(db: &Db) -> Result<(usize, usize)> {
    let (mut loaded, mut failed) = (0, 0);
    for story in waiting(db)? {
        // Zählt vor dem Laden, damit eine Seite, an der die Auswertung scheitert, nicht ewig drankommt.
        db.count_full_text_try(&story.id)?;
        match web::fetch_full(db, &story, Reach::Public)? {
            Ok(page) if page.note.is_none() => loaded += 1,
            _ => failed += 1,
        }
        std::thread::sleep(PAUSE);
    }
    Ok((loaded, failed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_new_unread_articles_of_enabled_blogs() {
        let db = Db::open_in_memory().unwrap();
        let add = |id: &str, feed: &str, age: i64, url: &str| {
            let s = Story {
                id: id.into(),
                feed_id: feed.into(),
                title: format!("Titel {id}"),
                author: String::new(),
                url: url.into(),
                content: String::new(),
                tags: vec![],
                published: now() - age,
                score: 0,
                read: false,
                starred: false,
                snoozed_until: None,
            };
            db.insert_story(&s, false).unwrap();
        };
        let web = "https://a.de/x";
        add("neu", "1", 60, web);
        add("aus", "2", 60, web);
        add("alt", "1", 10 * 86_400, web);
        add("gelesen", "1", 60, web);
        add("fertig", "1", 60, web);
        add("ohne", "1", 60, "");
        db.set_read("gelesen", true).unwrap();
        db.set_full_text("fertig", "<p>Text</p>").unwrap();
        set(&db, "2", false).unwrap();
        assert!(is_on(&db, "1").unwrap() && !is_on(&db, "2").unwrap());
        let ids = || waiting(&db).unwrap().into_iter().map(|s| s.id).collect::<Vec<_>>();
        assert_eq!(ids(), ["neu"]);
        set(&db, "2", true).unwrap();
        assert_eq!(ids().len(), 2);
        // Nach zwei Fehlversuchen ist Schluss.
        for id in ["neu", "neu", "aus"] {
            db.count_full_text_try(id).unwrap();
        }
        assert_eq!(ids(), ["aus"]);
    }
}
