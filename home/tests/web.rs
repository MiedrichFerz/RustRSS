//! Die Handy-Seite über echte HTTP-Anfragen.

use reader_core::{now, Config, Db, Feed, Story};
use reader_home::server::{self, ServeOptions};
use reader_home::web;
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::{json, Value};
use std::time::Duration;

const BASE: &str = "http://127.0.0.1:47392";

fn json_of(req: RequestBuilder) -> (u16, Value) {
    let res = req.send().unwrap();
    (res.status().as_u16(), serde_json::from_str(&res.text().unwrap()).unwrap())
}

#[test]
fn phone_page_needs_login_and_shows_articles() {
    let dir = std::env::temp_dir().join(format!("reader-web-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = Config { database: Some(dir.join("web.sqlite")), ..Default::default() };
    let mut db = Db::open(cfg.database.as_ref().unwrap()).unwrap();
    db.replace_feeds(&[Feed {
        id: "1".into(),
        title: "Blog".into(),
        folder: String::new(),
        site_url: String::new(),
        favicon: String::new(),
    }])
    .unwrap();
    let story = Story {
        id: "1:a".into(),
        feed_id: "1".into(),
        title: "Titel &amp; mehr".into(),
        author: "Ada".into(),
        url: "https://example.org/a".into(),
        content: "<p>Hallo <b>Welt</b><script>alert(1)</script></p>".into(),
        tags: vec![],
        published: now() - 60,
        score: 0,
        read: false,
        starred: false,
        snoozed_until: None,
    };
    db.insert_story(&story, false).unwrap();
    let token = server::token(&db).unwrap();
    let code = web::new_code(&db).unwrap();
    std::thread::spawn(move || {
        server::serve(&cfg, &ServeOptions { listen: "127.0.0.1:47392".into(), every_minutes: 60 })
    });
    std::thread::sleep(Duration::from_millis(500));

    let http = Client::new();
    let page = http.get(BASE).send().unwrap();
    assert_eq!(page.status(), 200);
    assert!(page.headers()["content-security-policy"].to_str().unwrap().contains("script-src 'self'"));

    let get = |path: &str| http.get(format!("{BASE}{path}")).header("X-Reader", "1");
    let post = |path: &str, body: Value| http.post(format!("{BASE}{path}")).header("X-Reader", "1").body(body.to_string());
    // Ohne Anmeldung keine Daten, auch nicht mit dem Token als Cookie.
    assert_eq!(json_of(get("/web/list?view=all")).0, 401);
    assert_eq!(json_of(get("/web/list?view=all").header("Cookie", format!("rustrss={token}"))).0, 401);
    assert_eq!(json_of(post("/web/actions", json!([{ "id": "1:a", "action": "read" }]))).0, 401);
    assert_eq!(json_of(post("/web/login", json!({ "code": "" }))).0, 403);

    let res = post("/web/login", json!({ "code": code })).send().unwrap();
    assert_eq!(res.status(), 200);
    let set = res.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict"));
    assert!(!set.contains(&token), "der Token gehört nicht in den Cookie");
    let cookie = set.split(';').next().unwrap().to_string();
    assert_eq!(json_of(post("/web/login", json!({ "code": code }))).0, 403, "Code gilt nur einmal");
    assert_eq!(json_of(post("/web/login", json!({ "code": token }))).0, 200, "der Token geht auch");

    // Der Cookie allein reicht nicht: Fremde Seiten können den Header nicht mitschicken.
    let foreign = http.get(format!("{BASE}/web/list?view=all")).header("Cookie", &cookie);
    assert_eq!(json_of(foreign).0, 403);
    // Und er öffnet nur die Seite, nicht die Schnittstelle der Geräte.
    assert_eq!(get("/api/feeds").header("Cookie", &cookie).send().unwrap().status(), 401);

    let (_, list) = json_of(get("/web/list?view=all&unread=1").header("Cookie", &cookie));
    assert_eq!(list["items"][0]["title"], "Titel & mehr");
    let (_, one) = json_of(get("/web/story?id=1%3Aa").header("Cookie", &cookie));
    assert_eq!(one["blocks"][0]["kind"]["Paragraph"][1]["text"], "Welt");
    assert!(!one.to_string().contains("alert"));
    assert_eq!(json_of(get("/web/story?id=fehlt").header("Cookie", &cookie)).0, 404);

    assert_eq!(one["full"], false);
    // Komplette Artikel gibt es nur nach der Anmeldung, und nie von Adressen im Heimnetz.
    assert_eq!(json_of(get("/web/full?id=1%3Aa")).0, 401);
    assert_eq!(json_of(get("/web/full?id=fehlt").header("Cookie", &cookie)).0, 404);
    let mut inside = story.clone();
    (inside.id, inside.url) = ("1:b".into(), format!("{BASE}/"));
    db.insert_story(&inside, false).unwrap();
    db.set_read("1:b", true).unwrap();
    let (_, full) = json_of(get("/web/full?id=1%3Ab").header("Cookie", &cookie));
    assert!(full["blocks"].is_null() && full["note"].is_string(), "{full}");
    db.set_full_text("1:a", "<p>Der ganze Text</p>").unwrap();
    for path in ["/web/full?id=1%3Aa", "/web/story?id=1%3Aa"] {
        let (_, full) = json_of(get(path).header("Cookie", &cookie));
        assert_eq!(full["blocks"][0]["kind"]["Paragraph"][0]["text"], "Der ganze Text", "{path}");
    }

    // Was nur ein Gerät laden konnte, kommt mit dem Token herein und erscheint am Handy.
    let home = reader_home::HomeClient::new(&reader_core::config::HomeServer { url: BASE.into(), token: token.clone() }).unwrap();
    home.push_full_text("1:b", "<p>Vom Rechner</p>").unwrap();
    let (_, pushed) = json_of(get("/web/story?id=1%3Ab").header("Cookie", &cookie));
    assert_eq!((&pushed["full"], &pushed["blocks"][0]["kind"]["Paragraph"][0]["text"]), (&json!(true), &json!("Vom Rechner")));
    assert_eq!(post("/api/full_text", json!({ "id": "1:b", "html": "x" })).header("Cookie", &cookie).send().unwrap().status(), 401);

    // Vorabladen gilt für jeden Blog, bis man es abschaltet.
    let feed = || json_of(get("/web/list?view=feed&feed=1").header("Cookie", &cookie)).1["preload"].clone();
    assert_eq!(feed(), true);
    assert_eq!(json_of(post("/web/preload", json!({ "feed": "1", "on": false }))).0, 401);
    assert_eq!(json_of(post("/web/preload", json!({ "feed": "1", "on": false })).header("Cookie", &cookie)).0, 200);
    assert_eq!(feed(), false);

    let actions = json!([{ "id": "1:a", "action": "read" }, { "id": "1:a", "action": "star" }]);
    assert_eq!(json_of(post("/web/actions", actions).header("Cookie", &cookie)).1["applied"], 2);
    let saved = db.story("1:a").unwrap().unwrap();
    assert!(saved.read && saved.starred);
    let (_, list) = json_of(get("/web/list?view=all&unread=1").header("Cookie", &cookie));
    assert_eq!(list["items"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}
