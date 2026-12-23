//! Kommandozeile – für den Desktop und für den Homeserver.
//!
//!   reader login                 bei NewsBlur anmelden (speichert nur das Session-Cookie)
//!   reader logout                Session-Cookie löschen
//!   reader sync                  einmal synchronisieren (Homeserver, sonst NewsBlur)
//!   reader sync --every 60       dauerhaft alle 60 Minuten synchronisieren
//!   reader serve                 als Homeserver laufen (Standard 0.0.0.0:7070, alle 30 Min.)
//!   reader serve --listen 0.0.0.0:7070 --every 30
//!   reader token                 Zugangsschlüssel des Homeservers anzeigen
//!   reader pair                  Einmal-Code für die Anmeldung am Handy anzeigen
//!   reader status                Überblick über den Cache
//!   reader search <Begriff>      im Cache suchen
//!
//! Andere Config-Datei: Umgebungsvariable READER_CONFIG.

use anyhow::{bail, Context, Result};
use reader_core::{sync::sync, Config, Db, StoryFilter};
use reader_home::server::{self, ServeOptions};
use reader_home::SESSION_KEY;
use reader_newsblur::NewsBlur;
use std::io::Write;

fn main() {
    if let Err(e) = run() {
        eprintln!("Fehler: {e:#}");
        std::process::exit(1);
    }
}

/// Liest `--name WERT` aus den Argumenten.
fn opt<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn minutes(args: &[String]) -> Result<Option<u64>> {
    match opt(args, "--every") {
        Some(m) => Ok(Some(m.parse::<u64>().ok().filter(|m| *m > 0).context("--every braucht eine Minutenzahl")?)),
        None if args.iter().any(|a| a == "--every") => bail!("--every braucht eine Minutenzahl"),
        None => Ok(None),
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = Config::load()?;
    let mut db = Db::open(&cfg.database_path()?)?;

    match args.first().map(String::as_str) {
        Some("login") => login(&db),
        Some("logout") => {
            db.delete_kv(SESSION_KEY)?;
            println!("Abgemeldet.");
            Ok(())
        }
        Some("sync") => {
            let every = minutes(&args)?;
            loop {
                match sync_once(&mut db, &cfg) {
                    Ok(()) => {}
                    Err(e) if every.is_some() => eprintln!("Sync fehlgeschlagen: {e:#}"),
                    Err(e) => return Err(e),
                }
                match every {
                    Some(min) => std::thread::sleep(std::time::Duration::from_secs(min * 60)),
                    None => return Ok(()),
                }
            }
        }
        Some("serve") => {
            let opts = ServeOptions {
                listen: opt(&args, "--listen").unwrap_or("0.0.0.0:7070").to_string(),
                every_minutes: minutes(&args)?.unwrap_or(30),
            };
            drop(db);
            server::serve(&cfg, &opts)
        }
        Some("pair") => {
            println!("Code fürs Handy: {} (10 Minuten gültig)", reader_home::web::new_code(&db)?);
            Ok(())
        }
        Some("token") => {
            println!("{}", server::token(&db)?);
            Ok(())
        }
        Some("status") => status(&db, &cfg),
        Some("doctor") => {
            for line in db.check()? {
                println!("{line}");
            }
            if args.iter().any(|a| a == "--repair") {
                db.rebuild_search_index()?;
                println!("Suchindex neu aufgebaut.");
                for line in db.check()? {
                    println!("{line}");
                }
            }
            Ok(())
        }
        Some("search") if args.len() > 1 => {
            let f = StoryFilter { query: args[1..].join(" "), show_hidden: true, limit: 30, ..Default::default() };
            for s in db.stories(&f)? {
                println!("{} {}  {}", if s.read { " " } else { "●" }, s.title, s.url);
            }
            Ok(())
        }
        _ => {
            println!(
                "Befehle: login | logout | sync [--every MIN] | serve [--listen ADRESSE] [--every MIN]\n\
                 \x20        | token | pair | status | search BEGRIFF\n\
                 Config: {}",
                Config::path()?.display()
            );
            Ok(())
        }
    }
}

fn login(db: &Db) -> Result<()> {
    print!("NewsBlur-Benutzername: ");
    std::io::stdout().flush()?;
    let mut user = String::new();
    std::io::stdin().read_line(&mut user)?;
    let password = rpassword::prompt_password("Passwort: ")?;
    let session = NewsBlur::login(user.trim(), &password)?;
    db.set_kv(SESSION_KEY, &session)?;
    println!("Angemeldet. Das Passwort wurde nicht gespeichert.");
    Ok(())
}

fn sync_once(db: &mut Db, cfg: &Config) -> Result<()> {
    let mut src = reader_home::connect(cfg, db)?;
    let report = sync(db, src.as_mut(), cfg)?;
    println!("Sync fertig: {report}");
    Ok(())
}

fn status(db: &Db, cfg: &Config) -> Result<()> {
    let feeds = db.feeds_with_unread(false)?;
    let unread: u32 = feeds.iter().map(|(_, n)| n).sum();
    println!("Config:     {}", Config::path()?.display());
    println!("Datenbank:  {}", cfg.database_path()?.display());
    println!("NewsBlur:   {}", if db.get_kv(SESSION_KEY)?.is_some() { "angemeldet" } else { "nicht angemeldet" });
    match &cfg.homeserver {
        Some(h) => {
            let state = match reader_home::HomeClient::new(h).and_then(|c| c.ping()) {
                Ok(()) => "erreichbar".to_string(),
                Err(e) => format!("nicht erreichbar ({e:#})"),
            };
            println!("Homeserver: {} – {state}", h.url);
        }
        None => println!("Homeserver: nicht eingerichtet"),
    }
    println!("Letzter Sync: {}", db.get_kv("last_sync")?.unwrap_or_else(|| "nie".into()));
    let icons = feeds.iter().filter(|(f, _)| !f.favicon.is_empty()).count();
    println!("{} Feeds ({icons} mit Icon), {} ungelesen", feeds.len(), unread);
    Ok(())
}
