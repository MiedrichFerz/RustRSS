//! NewsBlur-Backend.
//!
//! Anmeldung per Benutzername/Passwort liefert ein Session-Cookie
//! (`newsblur_sessionid`). Nur dieses Cookie wird gespeichert, nie das Passwort.

use anyhow::{anyhow, bail, Context, Result};
use reader_core::text::decode_entities;
use reader_core::{Feed, FeedSource, StateChanges, Story, StoryState};
use reqwest::blocking::{Client, RequestBuilder, Response};
use reqwest::StatusCode;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

const BASE: &str = "https://www.newsblur.com";
const COOKIE: &str = "newsblur_sessionid";
/// Sicherheitsgrenze beim Rückwärtsblättern (je Seite ca. 6–12 Artikel pro Feed-Mix).
const MAX_PAGES: u32 = 100;

/// So viele Artikel nimmt NewsBlur je Abfrage nach Kennung an.
const HASHES_PER_REQUEST: usize = 100;
/// Höchstens so viele fragt ein Sync einzeln nach.
const MAX_CHECKS: usize = 500;

pub struct NewsBlur {
    http: Client,
    session: String,
    /// Pausierte Feeds, für sie meldet NewsBlur nichts Ungelesenes.
    inactive: HashSet<String>,
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("rss-reader/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(60))
        .build()?)
}

impl NewsBlur {
    /// Meldet sich an und gibt das Session-Cookie zurück.
    pub fn login(username: &str, password: &str) -> Result<String> {
        let resp = client()?
            .post(format!("{BASE}/api/login"))
            .form(&[("username", username), ("password", password)])
            .send()?;
        let session = resp
            .headers()
            .get_all(reqwest::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix(&format!("{COOKIE}=")))
            .map(|c| c.split(';').next().unwrap_or_default().to_string());
        let body: Value = resp.json().context("Antwort von NewsBlur nicht lesbar")?;
        if body["authenticated"].as_bool() != Some(true) {
            bail!("Anmeldung fehlgeschlagen: {}", body["errors"]);
        }
        session.filter(|s| !s.is_empty()).ok_or_else(|| anyhow!("NewsBlur hat kein Session-Cookie gesetzt"))
    }

    pub fn with_session(session: String) -> Result<Self> {
        Ok(Self { http: client()?, session, inactive: HashSet::new() })
    }

    fn auth(&self, rb: RequestBuilder) -> RequestBuilder {
        rb.header(reqwest::header::COOKIE, format!("{COOKIE}={}", self.session))
    }

    /// Sendet eine Anfrage, wartet bei Rate-Limits und wiederholt bis zu 4-mal.
    fn send(&self, make: impl Fn() -> RequestBuilder) -> Result<Value> {
        let mut wait = Duration::from_secs(2);
        for attempt in 0..5 {
            let resp: Response = self.auth(make()).send()?;
            match resp.status() {
                StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE | StatusCode::BAD_GATEWAY
                    if attempt < 4 =>
                {
                    let retry = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(Duration::from_secs)
                        .unwrap_or(wait);
                    std::thread::sleep(retry.min(Duration::from_secs(120)));
                    wait *= 2;
                }
                StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED => {
                    bail!("NewsBlur-Sitzung ungültig oder abgelaufen – bitte neu anmelden")
                }
                s if !s.is_success() => bail!("NewsBlur antwortet mit {s}"),
                _ => {
                    let body: Value = resp.json().context("Antwort von NewsBlur nicht lesbar")?;
                    if body["authenticated"].as_bool() == Some(false) {
                        bail!("NewsBlur-Sitzung ungültig oder abgelaufen – bitte neu anmelden");
                    }
                    return Ok(body);
                }
            }
        }
        unreachable!()
    }

    fn post_hashes(&self, path: &str, ids: &[String]) -> Result<()> {
        let form: Vec<(&str, &str)> = ids.iter().map(|h| ("story_hash", h.as_str())).collect();
        self.send(|| self.http.post(format!("{BASE}{path}")).form(&form))?;
        Ok(())
    }
}

impl FeedSource for NewsBlur {
    fn name(&self) -> &'static str {
        "NewsBlur"
    }

    fn fetch_feeds(&mut self) -> Result<Vec<Feed>> {
        let body = self.send(|| {
            self.http
                .get(format!("{BASE}/reader/feeds"))
                .query(&[("flat", "true"), ("update_counts", "false"), ("include_favicons", "true")])
        })?;
        self.inactive = parse_inactive(&body);
        Ok(parse_feeds(&body))
    }

    fn fetch_stories_since(&mut self, feed_ids: &[String], since: i64) -> Result<Vec<Story>> {
        let mut out = Vec::new();
        for page in 1..=MAX_PAGES {
            let mut q: Vec<(&str, String)> = feed_ids.iter().map(|f| ("feeds", f.clone())).collect();
            q.push(("page", page.to_string()));
            q.push(("read_filter", "all".into()));
            q.push(("order", "newest".into()));
            q.push(("include_hidden", "true".into()));
            let body = self.send(|| self.http.get(format!("{BASE}/reader/river_stories")).query(&q))?;
            let stories = parse_stories(&body);
            if stories.is_empty() {
                break;
            }
            let reached_end = stories.iter().any(|s| s.published < since);
            out.extend(stories.into_iter().filter(|s| s.published >= since));
            if reached_end {
                break;
            }
            // Höflich bleiben, NewsBlur drosselt sonst.
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(out)
    }

    fn fetch_missing(&mut self, known: &HashSet<String>, _since: i64) -> Result<Vec<Story>> {
        let body = self.send(|| self.http.get(format!("{BASE}/reader/unread_story_hashes")))?;
        let missing: Vec<String> = parse_unread(&body)?.into_iter().filter(|h| !known.contains(h)).collect();
        let mut out = Vec::new();
        for chunk in missing.chunks(HASHES_PER_REQUEST) {
            let mut q: Vec<(&str, &str)> = chunk.iter().map(|h| ("h", h.as_str())).collect();
            q.push(("include_hidden", "true"));
            let body = self.send(|| self.http.get(format!("{BASE}/reader/river_stories")).query(&q))?;
            // Bei dieser Abfrage stimmt `read_status` nicht, laut Liste sind alle ungelesen.
            out.extend(parse_stories(&body).into_iter().map(|s| Story { read: false, ..s }));
            std::thread::sleep(Duration::from_millis(300));
        }
        Ok(out)
    }

    fn fetch_state_changes(&mut self, _cursor: Option<i64>, unread: &[String]) -> Result<StateChanges> {
        let mut changes = Vec::new();
        if !unread.is_empty() {
            let body = self.send(|| self.http.get(format!("{BASE}/reader/unread_story_hashes")))?;
            let missing = missing_hashes(unread, &parse_unread(&body)?, &self.inactive);
            // Bei vollen Feeds löscht NewsBlur alte Artikel. Auch die fehlen in der Liste, gelesen hat
            // sie aber niemand. Deshalb zählt nur, was NewsBlur noch kennt.
            for chunk in missing[..missing.len().min(MAX_CHECKS)].chunks(HASHES_PER_REQUEST) {
                let mut q: Vec<(&str, &str)> = chunk.iter().map(|h| ("h", h.as_str())).collect();
                q.extend([("include_hidden", "true"), ("include_story_content", "false")]);
                let body = self.send(|| self.http.get(format!("{BASE}/reader/river_stories")).query(&q))?;
                let known: HashSet<String> = parse_stories(&body).into_iter().map(|s| s.id).collect();
                let read = chunk.iter().filter(|h| known.contains(*h));
                changes.extend(read.map(|h| StoryState { id: h.clone(), read: Some(true), starred: None }));
            }
        }
        let body = self.send(|| self.http.get(format!("{BASE}/reader/starred_story_hashes")))?;
        let starred = body["starred_story_hashes"].as_array().into_iter().flatten().filter_map(Value::as_str);
        changes.extend(starred.map(|h| StoryState { id: h.into(), read: None, starred: Some(true) }));
        Ok(StateChanges { cursor: None, changes })
    }

    fn mark_read(&mut self, story_ids: &[String]) -> Result<()> {
        self.post_hashes("/reader/mark_story_hashes_as_read", story_ids)
    }

    fn mark_unread(&mut self, story_id: &str) -> Result<()> {
        self.post_hashes("/reader/mark_story_hash_as_unread", &[story_id.to_string()])
    }

    fn set_starred(&mut self, story_id: &str, starred: bool) -> Result<()> {
        let path = if starred { "/reader/mark_story_hash_as_starred" } else { "/reader/mark_story_hash_as_unstarred" };
        self.post_hashes(path, &[story_id.to_string()])
    }
}

// ---------- Antworten auswerten ----------

fn as_id(v: &Value) -> Option<String> {
    match v {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn as_i64(v: &Value) -> i64 {
    match v {
        Value::Number(n) => n.as_i64().unwrap_or(0),
        Value::String(s) => s.parse().unwrap_or(0),
        Value::Bool(b) => *b as i64,
        _ => 0,
    }
}

fn as_str(v: &Value) -> String {
    v.as_str().unwrap_or_default().trim().to_string()
}

fn parse_feeds(body: &Value) -> Vec<Feed> {
    // Ordnerzuordnung aus "flat_folders": {"Ordner": [feed_id, …]}
    let mut folder_of = std::collections::HashMap::new();
    if let Some(folders) = body["flat_folders"].as_object() {
        for (name, ids) in folders {
            for id in ids.as_array().into_iter().flatten().filter_map(as_id) {
                folder_of.entry(id).or_insert_with(|| name.trim().to_string());
            }
        }
    }
    let mut feeds: Vec<Feed> = body["feeds"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.iter())
        .map(|(key, f)| {
            let id = as_id(&f["id"]).unwrap_or_else(|| key.clone());
            Feed {
                title: decode_entities(&as_str(&f["feed_title"])),
                favicon: as_str(&f["favicon"]),
                site_url: as_str(&f["feed_link"]),
                folder: folder_of.get(&id).cloned().unwrap_or_default(),
                id,
            }
        })
        .collect();
    feeds.sort_by_key(|f| f.title.to_lowercase());
    feeds
}

fn parse_inactive(body: &Value) -> HashSet<String> {
    let feeds = body["feeds"].as_object().into_iter().flatten();
    feeds
        .filter(|(_, f)| f["active"].as_bool() == Some(false))
        .map(|(key, f)| as_id(&f["id"]).unwrap_or_else(|| key.clone()))
        .collect()
}

/// Kennungen aller ungelesenen Artikel. Fehlt die Liste, ist das ein Fehler und nicht „alles gelesen“.
fn parse_unread(body: &Value) -> Result<HashSet<String>> {
    let feeds = body["unread_feed_story_hashes"].as_object().context("NewsBlur liefert keine Ungelesen-Liste")?;
    Ok(feeds.values().filter_map(Value::as_array).flatten().filter_map(Value::as_str).map(String::from).collect())
}

/// Lokal ungelesene Artikel, die NewsBlur nicht als ungelesen führt. Die Kennung beginnt mit der Feed-ID.
fn missing_hashes(local: &[String], unread: &HashSet<String>, inactive: &HashSet<String>) -> Vec<String> {
    let active = |h: &str| h.split_once(':').is_some_and(|(feed, _)| !inactive.contains(feed));
    local.iter().filter(|h| !unread.contains(*h) && active(h)).cloned().collect()
}

/// NewsBlur-Logik: positive Treffer bei Titel/Autor/Tags gewinnen,
/// dann negative; sonst entscheidet die Bewertung des Feeds.
fn score(intel: &Value) -> i32 {
    let parts = [as_i64(&intel["title"]), as_i64(&intel["author"]), as_i64(&intel["tags"])];
    if parts.iter().any(|&p| p > 0) {
        1
    } else if parts.iter().any(|&p| p < 0) {
        -1
    } else {
        as_i64(&intel["feed"]).signum() as i32
    }
}

fn parse_stories(body: &Value) -> Vec<Story> {
    body["stories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            Some(Story {
                id: as_id(&s["story_hash"])?,
                feed_id: as_id(&s["story_feed_id"])?,
                title: decode_entities(&as_str(&s["story_title"])),
                author: decode_entities(&as_str(&s["story_authors"])),
                url: as_str(&s["story_permalink"]),
                content: as_str(&s["story_content"]),
                tags: s["story_tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str().map(String::from))
                    .collect(),
                published: as_i64(&s["story_timestamp"]),
                score: score(&s["intelligence"]),
                read: as_i64(&s["read_status"]) == 1,
                starred: s["starred"].as_bool().unwrap_or(false),
                snoozed_until: None,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_feeds_with_folders() {
        let body = json!({
            "feeds": {
                "1": {"id": 1, "feed_title": "Rust Blog", "feed_link": "https://blog.rust-lang.org"},
                "2": {"id": 2, "feed_title": "Heise", "feed_link": "https://heise.de"}
            },
            "flat_folders": {" ": [2], "Tech": [1]}
        });
        let feeds = parse_feeds(&body);
        assert_eq!(feeds.len(), 2);
        assert_eq!(feeds[0].title, "Heise");
        assert_eq!(feeds[0].folder, "");
        assert_eq!(feeds[1].folder, "Tech");
    }

    #[test]
    fn finds_stories_read_elsewhere() {
        let body = json!({"feeds": {"1": {"id": 1, "active": true}, "2": {"id": 2, "active": false}, "3": {"id": 3}}});
        let inactive = parse_inactive(&body);
        assert_eq!(inactive, HashSet::from(["2".to_string()]));
        let unread = parse_unread(&json!({"unread_feed_story_hashes": {"1": ["1:a", "1:b"]}})).unwrap();
        let local = ["1:a", "1:gelesen", "2:pausiert", "3:auch"].map(String::from);
        assert_eq!(missing_hashes(&local, &unread, &inactive), ["1:gelesen", "3:auch"]);
        // Alles gelesen ist erlaubt, eine fehlende Liste nicht.
        assert!(parse_unread(&json!({"unread_feed_story_hashes": {}})).unwrap().is_empty());
        assert!(parse_unread(&json!({"code": -1})).is_err());
    }

    #[test]
    fn parses_stories_and_scores() {
        let body = json!({"stories": [{
            "story_hash": "1:abc", "story_feed_id": 1, "story_title": "Hallo",
            "story_authors": "Ada", "story_permalink": "https://x", "story_content": "<p>x</p>",
            "story_tags": ["rust"], "story_timestamp": "1700000000", "read_status": 1,
            "intelligence": {"feed": 0, "author": -1, "tags": 1, "title": 0}
        }]});
        let s = &parse_stories(&body)[0];
        assert_eq!(s.id, "1:abc");
        assert_eq!(s.feed_id, "1");
        assert_eq!(s.published, 1_700_000_000);
        assert!(s.read);
        assert_eq!(s.score, 1, "positive Tags gewinnen gegen negativen Autor");
    }
}
