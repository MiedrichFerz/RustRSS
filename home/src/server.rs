//! `reader serve`: Sync mit NewsBlur im Hintergrund plus kleine HTTP-API.
//!
//! Dazu kommt die Seite fürs Handy, siehe `web`.
//!
//! API (alle Aufrufe mit `Authorization: Bearer <token>`):
//!   GET  /api/health
//!   GET  /api/feeds
//!   GET  /api/stories?since=<unix>
//!   GET  /api/changes?after=<nr> gelesen/gemerkt seit dem Lesezeichen, ohne `after` alles
//!   GET  /api/unread?since=<unix> Kennungen aller ungelesenen Artikel
//!   POST /api/stories   ["id", ...] liefert genau diese Artikel
//!   POST /api/rules     Regeln eines Geräts einarbeiten, liefert den gemeinsamen Stand
//!   POST /api/mutes     dasselbe für ältere Geräte, die nur Stummschalten kennen
//!   POST /api/full_text {"id": "...", "html": "..."} Volltext, den nur das Gerät laden konnte
//!   POST /api/actions   [{"id": "...", "action": "read|unread|star|unstar"}]
//!
//! Aktionen der Clients landen in der Outbox des Servers und gehen beim
//! nächsten Sync an NewsBlur – ein Sync wird dafür sofort angestoßen.

use anyhow::{anyhow, Context, Result};
use reader_core::{rules::{Effect, RuleSync}, sync::sync, Config, Db};
use reader_newsblur::NewsBlur;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, Server};

use crate::{preload, web, SESSION_KEY};

const TOKEN_KEY: &str = "server_token";
/// Zufällige Kennung dieser Datenbank, siehe `SharedRules`.
const STORE_KEY: &str = "server_store";
const MAX_BODY: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActionItem {
    pub id: String,
    pub action: String,
}

pub struct ServeOptions {
    pub listen: String,
    pub every_minutes: u64,
}

/// Gibt den Zugangsschlüssel zurück und legt ihn beim ersten Mal an.
pub fn token(db: &Db) -> Result<String> {
    random_once(db, TOKEN_KEY)
}

/// Zufallswert, der beim ersten Mal angelegt wird und dann gleich bleibt.
pub(crate) fn random_once(db: &Db, key: &str) -> Result<String> {
    if let Some(t) = db.get_kv(key)? {
        return Ok(t);
    }
    let mut buf = [0u8; 24];
    getrandom::fill(&mut buf).map_err(|e| anyhow!("Zufallszahlen nicht verfügbar: {e}"))?;
    let t: String = buf.iter().map(|b| format!("{b:02x}")).collect();
    db.set_kv(key, &t)?;
    Ok(t)
}

pub fn serve(cfg: &Config, opts: &ServeOptions) -> Result<()> {
    let path = cfg.database_path()?;
    let path_preload = path.clone();
    let mut db = Db::open(&path)?;
    let token = token(&db)?;
    let server = Server::http(&opts.listen).map_err(|e| anyhow!("Kann {} nicht öffnen: {e}", opts.listen))?;

    println!("Homeserver lauscht auf http://{}", opts.listen);
    println!("Für die Desktop-Config:\n\n[homeserver]\nurl = \"http://<IP-dieses-Servers>:{}\"\ntoken = \"{token}\"\n",
        opts.listen.rsplit(':').next().unwrap_or("7070"));

    // Sync-Thread: läuft alle `every_minutes` oder sofort, wenn angestoßen.
    let (kick, kicked) = mpsc::channel::<()>();
    let sync_cfg = cfg.clone();
    let (synced, wait_synced) = mpsc::channel::<()>();
    let every = Duration::from_secs(opts.every_minutes.max(1) * 60);
    std::thread::spawn(move || loop {
        if let Err(e) = sync_once(&sync_cfg) {
            eprintln!("Sync fehlgeschlagen: {e:#}");
        } else {
            let _ = synced.send(());
        }
        // Warten; mehrere Anstöße kurz hintereinander zu einem zusammenfassen.
        if kicked.recv_timeout(every).is_ok() {
            std::thread::sleep(Duration::from_secs(5));
            while kicked.try_recv().is_ok() {}
        }
    });

    // Eigener Thread, damit langsame Webseiten weder Sync noch Anfragen aufhalten.
    std::thread::spawn(move || {
        while wait_synced.recv().is_ok() {
            while wait_synced.try_recv().is_ok() {}
            match Db::open(&path_preload).and_then(|db| preload::run(&db)) {
                Ok((0, 0)) => {}
                Ok((loaded, failed)) => println!("Vorab geladen: {loaded} Artikel, {failed} nur als Anriss"),
                Err(e) => eprintln!("Vorabladen fehlgeschlagen: {e:#}"),
            }
        }
    });

    for req in server.incoming_requests() {
        let res = handle(&mut db, &path, &token, req, &kick);
        if let Err(e) = res {
            eprintln!("Anfrage fehlgeschlagen: {e:#}");
        }
    }
    Ok(())
}

fn sync_once(cfg: &Config) -> Result<()> {
    let mut db = Db::open(&cfg.database_path()?)?;
    let session = db.get_kv(SESSION_KEY)?.context("Nicht bei NewsBlur angemeldet – zuerst `reader login`")?;
    let mut src = NewsBlur::with_session(session)?;
    let report = sync(&mut db, &mut src, cfg)?;
    println!("Sync fertig: {report}");
    Ok(())
}

fn json_response(status: u16, body: String) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(body)
        .with_status_code(status)
        .with_header(Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap())
}

fn authorized(req: &Request, token: &str) -> bool {
    let expected = format!("Bearer {token}");
    req.headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))
        .map(|h| constant_time_eq(h.value.as_str().as_bytes(), expected.as_bytes()))
        .unwrap_or(false)
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn handle(db: &mut Db, file: &Path, token: &str, mut req: Request, kick: &mpsc::Sender<()>) -> Result<()> {
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    if let Some(page) = web::asset(path).filter(|_| *req.method() == Method::Get) {
        return Ok(req.respond(page)?);
    }
    if path == "/web/full" && web::from_page(&req) && web::logged_in(db, &req)? {
        // Fremde Seiten antworten mal langsam, das soll andere Anfragen nicht aufhalten.
        let (file, id) = (file.to_path_buf(), web::arg(query, "id"));
        std::thread::spawn(move || {
            let reply = match Db::open(&file).and_then(|db| web::full(&db, &id)) {
                Ok(Some(v)) => web::json_reply(200, &v),
                Ok(None) => web::json_reply(404, &serde_json::json!({ "error": "Nicht gefunden" })),
                Err(e) => web::json_reply(500, &serde_json::json!({ "error": format!("{e:#}") })),
            };
            let _ = req.respond(reply);
        });
        return Ok(());
    }
    if path.starts_with("/web/") {
        let reply = handle_web(db, token, &mut req, path, query, kick)
            .unwrap_or_else(|e| web::json_reply(500, &serde_json::json!({ "error": format!("{e:#}") })));
        return Ok(req.respond(reply)?);
    }
    if !authorized(&req, token) {
        return Ok(req.respond(json_response(401, r#"{"error":"unauthorized"}"#.into()))?);
    }

    let number = |name: &str| query.split('&').find_map(|kv| kv.strip_prefix(name)).and_then(|v| v.parse::<i64>().ok());

    let result: Result<(u16, String)> = match (req.method(), path) {
        (Method::Get, "/api/health") => Ok((200, r#"{"ok":true}"#.into())),
        (Method::Get, "/api/feeds") => db.feeds().and_then(|f| Ok((200, serde_json::to_string(&f)?))),
        (Method::Get, "/api/stories") => {
            let since = number("since=").unwrap_or(0);
            db.stories_published_since(since).and_then(|s| Ok((200, serde_json::to_string(&s)?)))
        }
        (Method::Get, "/api/changes") => {
            db.state_changes(number("after=")).and_then(|c| Ok((200, serde_json::to_string(&c)?)))
        }
        (Method::Get, "/api/unread") => db
            .unread_between(number("since=").unwrap_or(0), i64::MAX)
            .and_then(|ids| Ok((200, serde_json::to_string(&ids)?))),
        (Method::Post, "/api/stories") => {
            let mut body = String::new();
            req.as_reader().take(MAX_BODY).read_to_string(&mut body)?;
            match serde_json::from_str::<Vec<String>>(&body) {
                Ok(ids) => ids
                    .iter()
                    .filter_map(|id| db.story(id).transpose())
                    .collect::<Result<Vec<_>>>()
                    .and_then(|s| Ok((200, serde_json::to_string(&s)?))),
                Err(e) => Ok((400, serde_json::json!({ "error": e.to_string() }).to_string())),
            }
        }
        (Method::Post, "/api/rules" | "/api/mutes") => {
            let mut body = String::new();
            req.as_reader().take(MAX_BODY).read_to_string(&mut body)?;
            match serde_json::from_str::<RuleSync>(&body) {
                Ok(device) => random_once(db, STORE_KEY)
                    .and_then(|store| db.merge_rules(&store, &device))
                    .and_then(|mut shared| {
                        // Ältere Geräte hielten jede Regel für eine zum Stummschalten.
                        if path == "/api/mutes" {
                            shared.rules.retain(|r| r.effect == Effect::Mute);
                        }
                        Ok((200, serde_json::to_string(&shared)?))
                    }),
                Err(e) => Ok((400, serde_json::json!({ "error": e.to_string() }).to_string())),
            }
        }
        (Method::Post, "/api/full_text") => {
            let mut body = String::new();
            req.as_reader().take(MAX_BODY).read_to_string(&mut body)?;
            let body: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            match (body["id"].as_str(), body["html"].as_str()) {
                (Some(id), Some(html)) => db.set_full_text(id, html).map(|_| (200, r#"{"ok":true}"#.into())),
                _ => Ok((400, r#"{"error":"id oder html fehlt"}"#.into())),
            }
        }
        (Method::Post, "/api/actions") => {
            let mut body = String::new();
            req.as_reader().take(MAX_BODY).read_to_string(&mut body)?;
            match serde_json::from_str::<Vec<ActionItem>>(&body) {
                Ok(items) => apply_actions(db, &items).map(|n| {
                    let _ = kick.send(());
                    (200, format!(r#"{{"applied":{n}}}"#))
                }),
                Err(e) => Ok((400, serde_json::json!({ "error": e.to_string() }).to_string())),
            }
        }
        _ => Ok((404, r#"{"error":"not found"}"#.into())),
    };

    let (status, body) = result.unwrap_or_else(|e| (500, serde_json::json!({ "error": format!("{e:#}") }).to_string()));
    req.respond(json_response(status, body))?;
    Ok(())
}

/// Anfragen der Handy-Seite. Anders als bei `/api` zählt hier der Cookie, nicht der Token.
fn handle_web(
    db: &Db,
    token: &str,
    req: &mut Request,
    path: &str,
    query: &str,
    kick: &mpsc::Sender<()>,
) -> Result<web::Reply> {
    let error = |status, text: &str| Ok(web::json_reply(status, &serde_json::json!({ "error": text })));
    if !web::from_page(req) {
        return error(403, "Anfrage kommt nicht von der Seite");
    }
    let post = *req.method() == Method::Post;
    let mut body = String::new();
    if post {
        req.as_reader().take(MAX_BODY).read_to_string(&mut body)?;
    }
    match path {
        "/web/login" if post => return web::login(db, token, req, &body),
        "/web/logout" if post => return Ok(web::logout(req)),
        _ if !web::logged_in(db, req)? => return error(401, "Nicht angemeldet"),
        "/web/actions" if post => {
            let Ok(items) = serde_json::from_str::<Vec<ActionItem>>(&body) else { return error(400, "Ungültige Anfrage") };
            let n = apply_actions(db, &items)?;
            let _ = kick.send(());
            return Ok(web::json_reply(200, &serde_json::json!({ "applied": n })));
        }
        "/web/preload" if post => {
            let body: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let (Some(feed), Some(on)) = (body["feed"].as_str(), body["on"].as_bool()) else { return error(400, "Ungültige Anfrage") };
            preload::set(db, feed, on)?;
            return Ok(web::json_reply(200, &serde_json::json!({ "preload": on })));
        }
        _ => {}
    }
    match web::data(db, req.method(), path, query)? {
        Some(v) => Ok(web::json_reply(200, &v)),
        None => error(404, "Nicht gefunden"),
    }
}

fn apply_actions(db: &Db, items: &[ActionItem]) -> Result<usize> {
    let mut n = 0;
    for it in items {
        match it.action.as_str() {
            "read" => db.set_read(&it.id, true)?,
            "unread" => db.set_read(&it.id, false)?,
            "star" => db.set_starred(&it.id, true)?,
            "unstar" => db.set_starred(&it.id, false)?,
            _ => continue,
        }
        n += 1;
    }
    Ok(n)
}
