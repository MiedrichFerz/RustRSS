//! Homeserver und Client gegeneinander, ohne NewsBlur.

use reader_core::config::HomeServer;
use reader_core::rules::{Effect, RuleSync, SharedRules};
use reader_core::{now, sync::sync, Config, Db, Feed, Story};
use reader_home::server::{self, ServeOptions};
use std::time::Duration;

fn story(id: &str, age_days: i64) -> Story {
    Story {
        id: id.into(),
        feed_id: "1".into(),
        title: format!("Artikel {id}"),
        author: "Ada".into(),
        url: "https://example.org".into(),
        content: "<p>Inhalt</p>".into(),
        tags: vec![],
        published: now() - age_days * 86_400,
        score: 0,
        read: false,
        starred: false,
        snoozed_until: None,
    }
}

#[test]
fn desktop_syncs_through_homeserver_and_falls_back() {
    let dir = std::env::temp_dir().join(format!("reader-roundtrip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // --- Homeserver mit Daten aus "dem Urlaub" ---
    let server_cfg = Config { database: Some(dir.join("server.sqlite")), ..Default::default() };
    let mut server_db = Db::open(server_cfg.database.as_ref().unwrap()).unwrap();
    server_db
        .replace_feeds(&[Feed {
            id: "1".into(),
            title: "Blog".into(),
            folder: String::new(),
            site_url: String::new(),
            favicon: "iVBORw0KGgo=".into(),
        }])
        .unwrap();
    server_db.insert_story(&story("neu", 1), false).unwrap();
    // 20 Tage alt, auf dem Server noch ungelesen – NewsBlur hätte ihn längst "gelesen".
    server_db.insert_story(&story("alt", 20), false).unwrap();
    let token = server::token(&server_db).unwrap();

    let listen = "127.0.0.1:47391".to_string();
    let cfg2 = server_cfg.clone();
    let l2 = listen.clone();
    std::thread::spawn(move || server::serve(&cfg2, &ServeOptions { listen: l2, every_minutes: 60 }));
    std::thread::sleep(Duration::from_millis(500));

    // --- Desktop ---
    let mut desk_cfg = Config::default();
    desk_cfg.sync.initial_days = 30;
    desk_cfg.homeserver = Some(HomeServer { url: format!("http://{listen}"), token: token.clone() });
    let mut desk = Db::open_in_memory().unwrap();

    let mut src = reader_home::connect(&desk_cfg, &desk).unwrap();
    assert_eq!(src.name(), "Homeserver");
    let r = sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    assert_eq!(r.feeds, 1);
    assert_eq!(r.new_stories, 2);
    assert!(!desk.story("alt").unwrap().unwrap().read);
    assert_eq!(desk.feeds().unwrap()[0].favicon, "iVBORw0KGgo=", "Icon kommt über den Homeserver an");

    // Lesen auf dem Desktop → beim nächsten Sync an den Server.
    desk.set_read("neu", true).unwrap();
    desk.set_starred("alt", true).unwrap();
    let r = sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    assert_eq!(r.pushed, 2);
    assert!(server_db.story("neu").unwrap().unwrap().read);
    assert!(server_db.story("alt").unwrap().unwrap().starred);
    assert_eq!(server_db.outbox().unwrap().len(), 2, "Server leitet an NewsBlur weiter");

    // --- Zweites Gerät ---
    let mut laptop = Db::open_in_memory().unwrap();
    let mut src2 = reader_home::connect(&desk_cfg, &laptop).unwrap();
    sync(&mut laptop, src2.as_mut(), &desk_cfg).unwrap();
    let state = |db: &Db, id: &str| db.story(id).unwrap().map(|s| (s.read, s.starred)).unwrap();
    assert_eq!((state(&laptop, "neu"), state(&laptop, "alt")), ((true, false), (false, true)));

    // „alt“ ist 20 Tage alt, der normale Abruf liefert ihn nicht mehr. Der Status kommt trotzdem an,
    // auch „wieder ungelesen“ und „nicht mehr gemerkt“.
    laptop.set_read("alt", true).unwrap();
    sync(&mut laptop, src2.as_mut(), &desk_cfg).unwrap();
    let r = sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    assert_eq!((r.changed_states, state(&desk, "alt"), r.state_error), (1, (true, true), None));
    desk.set_read("alt", false).unwrap();
    desk.set_starred("alt", false).unwrap();
    sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    sync(&mut laptop, src2.as_mut(), &desk_cfg).unwrap();
    assert_eq!(state(&laptop, "alt"), (false, false));
    assert!(laptop.outbox().unwrap().is_empty() && desk.outbox().unwrap().is_empty());
    let r = sync(&mut laptop, src2.as_mut(), &desk_cfg).unwrap();
    assert_eq!(r.changed_states, 0, "Ruhe, wenn sich nichts ändert");

    // Der Server bekommt nachträglich ältere Artikel. Ungelesene holen sich die Geräte trotzdem.
    server_db.insert_story(&story("nachtrag", 12), false).unwrap();
    server_db.insert_story(&story("nachtrag-gelesen", 12), true).unwrap();
    server_db.insert_story(&story("uralt", 200), false).unwrap();
    let r = sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    assert_eq!((r.new_stories, r.state_error), (1, None));
    assert_eq!(state(&desk, "nachtrag"), (false, false));
    assert!(desk.story("uralt").unwrap().is_none(), "würde gleich wieder aufgeräumt");
    assert_eq!(sync(&mut desk, src.as_mut(), &desk_cfg).unwrap().new_stories, 0);

    // Stummgeschaltete Wörter gelten auf allen Geräten, gelöschte Regeln verschwinden überall.
    let words = |db: &Db| db.rules().unwrap().into_iter().map(|(r, _)| r.text).collect::<Vec<_>>();
    desk.add_rule("Artikel", Some("1"), Effect::Mute).unwrap();
    sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    let r = sync(&mut laptop, src2.as_mut(), &desk_cfg).unwrap();
    assert_eq!((r.changed_rules, r.state_error, words(&laptop)), (1, None, vec!["Artikel".to_string()]));
    assert_eq!(laptop.feeds_with_unread(true).unwrap()[0].1, 0, "gleich angewendet");
    let rule = laptop.rules().unwrap()[0].0.id;
    laptop.remove_rule(rule).unwrap();
    sync(&mut laptop, src2.as_mut(), &desk_cfg).unwrap();
    sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    assert!(words(&desk).is_empty() && words(&server_db).is_empty());

    // Ein Gerät mit älterer Version bekommt nur Stummschaltungen und löscht die übrigen Regeln nicht.
    desk.add_rule("Rust", None, Effect::Highlight).unwrap();
    desk.add_rule("Werbung", None, Effect::Mute).unwrap();
    sync(&mut desk, src.as_mut(), &desk_cfg).unwrap();
    let old_device = |device: &RuleSync| -> SharedRules {
        let http = reqwest::blocking::Client::new();
        let rb = http.post(format!("http://{listen}/api/mutes")).bearer_auth(&token).json(device);
        rb.send().unwrap().error_for_status().unwrap().json().unwrap()
    };
    let shared = old_device(&RuleSync::default());
    assert_eq!(shared.rules.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), ["Werbung"]);
    old_device(&RuleSync { base: shared, rules: vec![] });
    assert_eq!(words(&server_db), ["Rust"]);
    sync(&mut laptop, src2.as_mut(), &desk_cfg).unwrap();
    assert_eq!(laptop.rules().unwrap()[0].0.effect, Effect::Highlight);

    // Falscher Token wird abgelehnt.
    let mut bad = desk_cfg.clone();
    bad.homeserver.as_mut().unwrap().token = "falsch".into();
    assert!(reader_home::connect(&bad, &desk).is_err());

    // Server aus, kein NewsBlur-Login → verständlicher Fehler.
    let mut off = desk_cfg.clone();
    off.homeserver.as_mut().unwrap().url = "http://127.0.0.1:1".into();
    let err = reader_home::connect(&off, &desk).err().unwrap().to_string();
    assert!(err.contains("Homeserver nicht erreichbar"), "{err}");

    // Server aus, aber NewsBlur-Login vorhanden → Rückfall auf NewsBlur.
    desk.set_kv(reader_home::SESSION_KEY, "dummy").unwrap();
    assert_eq!(reader_home::connect(&off, &desk).unwrap().name(), "NewsBlur");

    // Ohne Homeserver-Eintrag läuft alles wie bisher über NewsBlur.
    assert_eq!(reader_home::connect(&Config::default(), &desk).unwrap().name(), "NewsBlur");

    let _ = std::fs::remove_dir_all(&dir);
}
