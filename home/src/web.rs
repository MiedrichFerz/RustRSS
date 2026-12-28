//! Seite fürs Handy: eine schlanke Webseite, die der Homeserver gleich mitliefert.
//!
//! Die Seite selbst ist öffentlich, Daten gibt es nur mit Anmeldung. Angemeldet wird mit dem
//! Token oder einem kurzen Einmal-Code (`reader pair`), danach gilt ein Cookie.
//!
//!   GET  /                 Seite, dazu /app.js, /app.css, /icon.png, /manifest.webmanifest
//!   POST /web/login        {"code": "..."}
//!   POST /web/logout
//!   GET  /web/nav          Blogs mit Zahl der ungelesenen Artikel
//!   GET  /web/list         ?view=overview|all|starred|feed|search &period= &feed= &q= &unread=1
//!   GET  /web/story?id=    ein Artikel in Bausteinen
//!   GET  /web/full?id=     derselbe Artikel komplett, dafür lädt der Server die Seite des Blogs
//!   POST /web/preload      {"feed": "...", "on": true} neue Artikel des Blogs vorab laden
//!   POST /web/actions      wie /api/actions

use anyhow::{anyhow, Result};
use reader_core::digest::{self, short_name, teaser, Bundled, OVERVIEW_MARGIN};
use reader_core::fulltext::{self, Known};
use reader_core::text::decode_entities;
use reader_core::{article, now, Db, Story, StoryFilter};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use tiny_http::{Header, Method, Request, Response};

use crate::page::{self, Loaded, Reach};
use crate::preload;
use crate::server::{constant_time_eq, random_once};

pub type Reply = Response<std::io::Cursor<Vec<u8>>>;

const COOKIE: &str = "rustrss";
/// Inhalt des Cookies, bewusst nicht der Token: Der Cookie öffnet nur diese Seite.
const SESSION_KEY: &str = "web_session";
const CODE_KEY: &str = "web_code";
const CODE_MINUTES: i64 = 10;
const CODE_TRIES: u32 = 5;
const YEAR: i64 = 365 * 86_400;
const OVERVIEW_LIMIT: u32 = 5000;
const LIST_LIMIT: u32 = 300;

/// Skripte nur von hier, Bilder von überall. Eingebettete Skripte aus Artikeln liefen damit selbst
/// dann nicht, wenn sie es bis in die Seite schafften.
const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
                      img-src 'self' http: https: data:; manifest-src 'self'; base-uri 'none'; \
                      form-action 'none'; frame-ancestors 'none'";

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("gültiger Header")
}

fn file(kind: &str, body: &[u8]) -> Reply {
    Response::from_data(body)
        .with_header(header("Content-Type", kind))
        .with_header(header("Content-Security-Policy", POLICY))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Referrer-Policy", "no-referrer"))
        // Nach einem Update des Servers soll gleich die neue Seite erscheinen.
        .with_header(header("Cache-Control", "no-cache"))
}

/// Die festen Dateien der Seite.
pub fn asset(path: &str) -> Option<Reply> {
    Some(match path {
        "/" => file("text/html; charset=utf-8", include_bytes!("../web/index.html")),
        "/app.js" => file("text/javascript; charset=utf-8", include_bytes!("../web/app.js")),
        "/app.css" => file("text/css; charset=utf-8", include_bytes!("../web/app.css")),
        "/manifest.webmanifest" => file("application/manifest+json", include_bytes!("../web/manifest.webmanifest")),
        "/icon.png" => file("image/png", include_bytes!("../../gui/assets/icon.png")),
        _ => return None,
    })
}

fn find<'a>(req: &'a Request, name: &'static str) -> Option<&'a str> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str())
}

/// Ob die Anfrage von der Seite selbst kommt. Andere Dienste auf demselben Rechner teilen sich die
/// Cookies, diesen Header können fremde Seiten aber nicht ohne Erlaubnis mitschicken.
pub fn from_page(req: &Request) -> bool {
    find(req, "X-Reader").is_some()
}

pub fn logged_in(db: &Db, req: &Request) -> Result<bool> {
    let session = random_once(db, SESSION_KEY)?;
    let cookies = find(req, "Cookie").unwrap_or_default();
    Ok(cookies
        .split(';')
        .filter_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
        .any(|v| constant_time_eq(v.as_bytes(), session.as_bytes())))
}

fn cookie(req: &Request, value: &str, seconds: i64) -> Header {
    // Hinter Caddy oder Tailscale kommt die Seite per HTTPS, dann soll der Cookie nur dort gelten.
    let secure = if find(req, "X-Forwarded-Proto") == Some("https") { "; Secure" } else { "" };
    header("Set-Cookie", &format!("{COOKIE}={value}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}"))
}

/// Legt einen Einmal-Code für die Anmeldung am Handy an.
pub fn new_code(db: &Db) -> Result<String> {
    let mut buf = [0u8; 8];
    getrandom::fill(&mut buf).map_err(|e| anyhow!("Zufallszahlen nicht verfügbar: {e}"))?;
    let code = format!("{:08}", u64::from_le_bytes(buf) % 100_000_000);
    db.set_kv(CODE_KEY, &format!("{code}:{}:{CODE_TRIES}", now() + CODE_MINUTES * 60))?;
    Ok(code)
}

/// Prüft den Einmal-Code. Er gilt einmal und verfällt nach zu vielen falschen Versuchen.
fn use_code(db: &Db, given: &str) -> Result<bool> {
    let Some(stored) = db.get_kv(CODE_KEY)? else { return Ok(false) };
    let mut parts = stored.split(':');
    let code = parts.next().unwrap_or_default();
    let until: i64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let tries: u32 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let ok = until > now() && tries > 0 && constant_time_eq(code.as_bytes(), given.as_bytes());
    if ok || until <= now() || tries <= 1 {
        db.delete_kv(CODE_KEY)?;
    } else {
        db.set_kv(CODE_KEY, &format!("{code}:{until}:{}", tries - 1))?;
    }
    Ok(ok)
}

pub fn login(db: &Db, token: &str, req: &Request, body: &str) -> Result<Reply> {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    let given: String = body["code"].as_str().unwrap_or_default().split_whitespace().collect();
    if constant_time_eq(given.as_bytes(), token.as_bytes()) || use_code(db, &given)? {
        let session = random_once(db, SESSION_KEY)?;
        return Ok(json_reply(200, &json!({ "ok": true })).with_header(cookie(req, &session, YEAR)));
    }
    Ok(json_reply(403, &json!({ "error": "Code falsch oder abgelaufen" })))
}

pub fn logout(req: &Request) -> Reply {
    json_reply(200, &json!({ "ok": true })).with_header(cookie(req, "", 0))
}

pub fn json_reply(status: u16, body: &Value) -> Reply {
    Response::from_string(body.to_string())
        .with_status_code(status)
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("X-Content-Type-Options", "nosniff"))
        .with_header(header("Cache-Control", "no-store"))
}

pub fn arg(query: &str, name: &str) -> String {
    url::form_urlencoded::parse(query.as_bytes()).find(|(n, _)| n == name).map(|(_, v)| v.into_owned()).unwrap_or_default()
}

/// Abfragen nach der Anmeldung. `None` = gibt es nicht.
pub fn data(db: &Db, method: &Method, path: &str, query: &str) -> Result<Option<Value>> {
    let args: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes()).into_owned().collect();
    Ok(match (method, path) {
        (Method::Get, "/web/nav") => Some(nav(db)?),
        (Method::Get, "/web/list") => Some(list(db, &args)?),
        (Method::Get, "/web/story") => story(db, args.get("id").map_or("", String::as_str))?,
        _ => None,
    })
}

fn nav(db: &Db) -> Result<Value> {
    let feeds: Vec<Value> = db
        .feeds_with_unread(false)?
        .into_iter()
        .map(|(f, unread)| json!({ "id": f.id, "title": f.title, "icon": f.favicon.trim(), "unread": unread }))
        .collect();
    Ok(json!({ "feeds": feeds }))
}

fn list(db: &Db, args: &HashMap<String, String>) -> Result<Value> {
    let arg = |name: &str| args.get(name).map_or("", String::as_str);
    let unread = arg("unread") == "1";
    let mut f = StoryFilter { unread_only: unread, limit: LIST_LIMIT, ..Default::default() };
    let (stories, bundles) = match arg("view") {
        "overview" => {
            let (since, until) = match arg("period") {
                "yesterday" => (db.day_start(1)?, Some(db.day_start(0)?)),
                "3days" => (db.day_start(2)?, None),
                "week" => (db.day_start(6)?, None),
                _ => (db.day_start(0)?, None),
            };
            // Auch Gelesenes laden, sonst stimmt die Zahl der Blogs je Thema nicht.
            (f.unread_only, f.limit) = (false, OVERVIEW_LIMIT);
            (f.since, f.until) = (Some(since - OVERVIEW_MARGIN), until);
            let now = now();
            let open = |s: &Story| !unread || (!s.read && s.snoozed_until.is_none_or(|t| t <= now));
            digest::overview(db.stories(&f)?, &db.similar_ids()?, since, open)
        }
        "starred" => {
            (f.starred_only, f.unread_only) = (true, false);
            (db.stories(&f)?, HashMap::new())
        }
        "search" => {
            (f.query, f.unread_only) = (arg("q").into(), false);
            // Ohne Suchwort kämen sonst einfach alle Artikel.
            let hits = if f.query.trim().is_empty() { Vec::new() } else { db.stories(&f)? };
            (hits, HashMap::new())
        }
        "feed" => {
            f.feed_id = Some(arg("feed").into());
            let mut reply = items(db, (db.stories(&f)?, HashMap::new()))?;
            reply["preload"] = json!(preload::is_on(db, arg("feed"))?);
            return Ok(reply);
        }
        _ => digest::bundle(db.stories(&f)?, &db.similar_ids()?),
    };
    items(db, (stories, bundles))
}

fn items(db: &Db, (stories, bundles): Bundled) -> Result<Value> {
    let blogs: HashMap<String, String> = db.feeds()?.into_iter().map(|f| (f.id, short_name(&f.title))).collect();
    let gold = db.highlighted()?;
    let blog = |id: &str| blogs.get(id).cloned().unwrap_or_default();
    let list: Vec<Value> = stories
        .iter()
        .map(|s| {
            let mut item = item(s, &blog(&s.feed_id), &gold);
            if let Some(b) = bundles.get(&s.id) {
                item["topic"] = json!(b.topic);
                item["blogs"] = json!(b.feeds.iter().map(|f| blog(f)).collect::<Vec<_>>());
                item["members"] = b.members.iter().map(|m| self::item(m, &blog(&m.feed_id), &gold)).collect();
            }
            item
        })
        .collect();
    Ok(json!({ "items": list }))
}

fn item(s: &Story, blog: &str, gold: &HashSet<String>) -> Value {
    json!({
        "id": s.id,
        "feed": s.feed_id,
        "blog": blog,
        "title": decode_entities(&s.title),
        "teaser": teaser(&s.title, &s.content),
        "published": s.published,
        "read": s.read,
        "starred": s.starred,
        "gold": gold.contains(&s.id),
    })
}

fn story(db: &Db, id: &str) -> Result<Option<Value>> {
    let Some(s) = db.story(id)? else { return Ok(None) };
    let blog = db.feeds()?.into_iter().find(|f| f.id == s.feed_id).map(|f| f.title).unwrap_or_default();
    let title = decode_entities(&s.title);
    let full = db.full_text(id)?;
    let blocks = match &full {
        Some(html) => fulltext::blocks(html, &s.url, &title),
        None => article::parse(&s.content, &s.url),
    };
    let similar: Vec<Value> = db
        .similar(id)?
        .iter()
        .map(|o| json!({ "id": o.id, "title": decode_entities(&o.title), "read": o.read }))
        .collect();
    Ok(Some(json!({
        "id": s.id,
        "blog": decode_entities(&blog),
        "title": title,
        "author": decode_entities(&s.author),
        "url": s.url,
        "published": s.published,
        "read": s.read,
        "starred": s.starred,
        "full": full.is_some(),
        "blocks": blocks,
        "similar": similar,
    })))
}

/// Lädt den kompletten Artikel. Das kann dauern, deshalb gehört der Aufruf in einen eigenen Thread.
pub fn full(db: &Db, id: &str) -> Result<Option<Value>> {
    let Some(s) = db.story(id)? else { return Ok(None) };
    if let Some(html) = db.full_text(id)? {
        return Ok(Some(full_reply(&s, Ok(Loaded { html, note: None }))));
    }
    let loaded = fetch_full(db, &s, Reach::Public)?;
    Ok(Some(full_reply(&s, loaded)))
}

/// Lädt einen Artikel von der Seite des Blogs und speichert ihn, wenn er vollständig ist.
pub(crate) fn fetch_full(db: &Db, s: &Story, reach: Reach) -> Result<Result<Loaded, String>> {
    let known = Known { title: decode_entities(&s.title).to_string(), teaser: s.content.clone() };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let loaded = runtime.block_on(page::load(s.url.clone(), known, reach));
    if let Ok(Loaded { html, note: None }) = &loaded {
        db.set_full_text(&s.id, html)?;
    }
    Ok(loaded)
}

/// Ohne `blocks` bleibt es auf der Seite beim Anriss, `note` nennt den Grund.
fn full_reply(s: &Story, loaded: Result<Loaded, String>) -> Value {
    match loaded {
        Ok(page) => json!({
            "blocks": fulltext::blocks(&page.html, &s.url, &decode_entities(&s.title)),
            "note": page.note,
        }),
        Err(note) => json!({ "blocks": null, "note": note }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_work_once_and_not_forever() {
        let db = Db::open_in_memory().unwrap();
        assert!(!use_code(&db, "").unwrap());
        let code = new_code(&db).unwrap();
        assert_eq!(code.len(), 8);
        assert!(!use_code(&db, "falsch").unwrap());
        assert!(use_code(&db, &code).unwrap());
        assert!(!use_code(&db, &code).unwrap(), "nur einmal gültig");
        let code = new_code(&db).unwrap();
        for _ in 0..CODE_TRIES {
            assert!(!use_code(&db, "falsch").unwrap());
        }
        assert!(!use_code(&db, &code).unwrap(), "zu viele Versuche");
        db.set_kv(CODE_KEY, &format!("12345678:{}:5", now() - 1)).unwrap();
        assert!(!use_code(&db, "12345678").unwrap(), "abgelaufen");
    }
}
