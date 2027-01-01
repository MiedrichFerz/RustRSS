//! Seiten, die vor dem Lesen eine Entscheidung zu Cookies verlangen (z. B. Golem.de).
//!
//! Dafür startet die App sich selbst ein zweites Mal als kleines Browserfenster. Die Abfrage
//! beantwortet nur der Mensch davor, hier klickt nichts von selbst. Danach lädt das Fenster
//! Artikel dieser Seite unsichtbar. Seine Cookies liegen getrennt von anderen Browsern.
//!
//! Aufträge kommen als JSON-Zeilen herein, Antworten gehen ebenso hinaus.

use anyhow::{Context, Result};
use reader_core::text::decode_entities;
use reader_core::{now, Config, Db, Story};
use reader_home::page::{Loaded, CONSENT};
use reader_home::HomeClient;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;

pub const SUPPORTED: bool = cfg!(any(target_os = "macos", windows));
const ARG: &str = "--browser";
/// Seiten, deren Abfrage schon beantwortet ist.
const HOSTS_KEY: &str = "browser_hosts";
/// Älteres wird nicht vorab geladen.
const PRELOAD_DAYS: i64 = 3;
const PRELOAD_LIMIT: u32 = 500;
/// So viele Artikel je Start, dazwischen kommt die Vorschau an die Reihe.
const BATCH: usize = 4;

/// Zwei Fenster gleichzeitig kämen sich bei den Cookies in die Quere.
static ONE: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    /// Sichtbar, wartet auf die Antwort des Menschen.
    Ask,
    Quiet,
    Clear,
}

impl Mode {
    const ALL: [(Mode, &str); 3] = [(Mode::Ask, "ask"), (Mode::Quiet, "quiet"), (Mode::Clear, "clear")];
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Job {
    id: String,
    url: String,
    title: String,
    teaser: String,
}

impl Job {
    fn new(s: &Story) -> Self {
        Self { id: s.id.clone(), url: s.url.clone(), title: decode_entities(&s.title).to_string(), teaser: s.content.clone() }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Answer {
    id: String,
    result: Result<Loaded, String>,
}

pub fn host(url: &str) -> Option<String> {
    let host = url::Url::parse(url).ok().filter(|u| matches!(u.scheme(), "http" | "https"))?.host_str()?.to_lowercase();
    Some(host.strip_prefix("www.").unwrap_or(&host).to_string())
}

pub fn hosts(db: &Db) -> BTreeSet<String> {
    db.get_kv(HOSTS_KEY).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

fn set_hosts(db: &Db, hosts: &BTreeSet<String>) -> Result<()> {
    db.set_kv(HOSTS_KEY, &serde_json::to_string(hosts)?)
}

fn open_db(cfg: &Config) -> Result<Db> {
    Db::open(&cfg.database_path()?)
}

/// Startet das Fenster und reicht die Antworten nach und nach weiter.
fn run(mode: Mode, jobs: &[Job], mut on_answer: impl FnMut(Answer) -> Result<()>) -> Result<()> {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let name = Mode::ALL.iter().find(|(m, _)| *m == mode).map_or("", |(_, n)| n);
    let mut child = Command::new(std::env::current_exe()?)
        .args([ARG, name])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("Browserfenster startet nicht")?;
    let mut input = child.stdin.take().context("keine Eingabe")?;
    for job in jobs {
        writeln!(input, "{}", serde_json::to_string(job)?)?;
    }
    drop(input);
    for line in BufReader::new(child.stdout.take().context("keine Ausgabe")?).lines() {
        if let Ok(answer) = serde_json::from_str(&line?) {
            on_answer(answer)?;
        }
    }
    child.wait()?;
    Ok(())
}

/// Merkt sich den Artikel, hier und auf dem Homeserver. Ohne Server bleibt er nur auf diesem Gerät.
fn keep(cfg: &Config, db: &Db, answer: &Answer) -> Result<()> {
    if let Ok(Loaded { html, note: None }) = &answer.result {
        db.set_full_text(&answer.id, html)?;
        if let Some(home) = &cfg.homeserver {
            let _ = HomeClient::new(home).and_then(|c| c.push_full_text(&answer.id, html));
        }
    }
    Ok(())
}

/// Lädt einen Artikel. Mit `ask` erscheint das Fenster, damit sich die Abfrage beantworten lässt.
pub fn fetch(cfg: &Config, story: &Story, ask: bool) -> Result<Loaded, String> {
    let inner = || -> Result<Result<Loaded, String>> {
        let db = open_db(cfg)?;
        let mut result = Err("Das Browserfenster hat nicht geantwortet.".to_string());
        run(if ask { Mode::Ask } else { Mode::Quiet }, &[Job::new(story)], |answer| {
            keep(cfg, &db, &answer)?;
            result = answer.result;
            Ok(())
        })?;
        if let Some(host) = host(&story.url) {
            let mut hosts = hosts(&db);
            let changed = match &result {
                Ok(_) => hosts.insert(host),
                // Die Zustimmung ist abgelaufen oder widerrufen.
                Err(e) if e == CONSENT => hosts.remove(&host),
                Err(_) => false,
            };
            if changed {
                set_hosts(&db, &hosts)?;
            }
        }
        Ok(result)
    };
    inner().unwrap_or_else(|e| Err(format!("{e:#}")))
}

/// Neue ungelesene Artikel der Seiten, deren Abfrage beantwortet ist.
fn waiting(db: &Db) -> Result<Vec<Story>> {
    let hosts = hosts(db);
    if hosts.is_empty() {
        return Ok(Vec::new());
    }
    let mut list = db.without_full_text(now() - PRELOAD_DAYS * 86_400, PRELOAD_LIMIT)?;
    list.retain(|s| host(&s.url).is_some_and(|h| hosts.contains(&h)));
    Ok(list)
}

/// Gibt zurück, wie viele Artikel vorab geladen wurden.
pub fn preload(cfg: &Config) -> Result<usize, String> {
    let inner = || -> Result<usize> {
        let db = open_db(cfg)?;
        let mut loaded = 0;
        for stories in waiting(&db)?.chunks(BATCH) {
            for s in stories {
                db.count_full_text_try(&s.id)?;
            }
            let jobs: Vec<Job> = stories.iter().map(Job::new).collect();
            let mut asked = false;
            run(Mode::Quiet, &jobs, |answer| {
                loaded += usize::from(matches!(&answer.result, Ok(Loaded { note: None, .. })));
                asked |= matches!(&answer.result, Err(e) if e == CONSENT);
                keep(cfg, &db, &answer)
            })?;
            // Die Seite fragt wieder, das klärt erst die nächste Vorschau.
            if asked {
                break;
            }
        }
        Ok(loaded)
    };
    inner().map_err(|e| format!("{e:#}"))
}

/// Löscht die Cookies aller Seiten, sie fragen danach wieder.
pub fn clear(cfg: &Config) -> Result<(), String> {
    run(Mode::Clear, &[], |_| Ok(()))
        .and_then(|_| set_hosts(&open_db(cfg)?, &BTreeSet::new()))
        .map_err(|e| format!("{e:#}"))
}

/// Ist dies der Start als Browserfenster? Dann läuft nur das, bis alle Aufträge erledigt sind.
pub fn is_window() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(ARG) {
        return false;
    }
    let name = args.next().unwrap_or_default();
    #[cfg(any(target_os = "macos", windows))]
    if let Some((mode, _)) = Mode::ALL.iter().find(|(_, n)| *n == name) {
        window::run(*mode);
    }
    let _ = name;
    true
}

#[cfg(any(target_os = "macos", windows))]
mod window {
    use super::{host, Answer, Job, Mode};
    use reader_core::fulltext::{self, Known, Page, Problem};
    use reader_core::Config;
    use reader_home::page::{join, CONSENT};
    use std::io::BufRead;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc};
    use std::time::{Duration, Instant};
    use tao::dpi::LogicalSize;
    use tao::event::{Event, WindowEvent};
    use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
    use tao::window::WindowBuilder;
    use wry::{NewWindowResponse, WebContext, WebViewBuilder};

    const LOOK_EVERY: Duration = Duration::from_millis(600);
    const QUIET_LIMIT: Duration = Duration::from_secs(25);
    const ASK_LIMIT: Duration = Duration::from_secs(15 * 60);
    /// Manche Seiten leiten mit vorhandenen Cookies erst nach einem Moment weiter.
    const CONSENT_LIMIT: Duration = Duration::from_secs(5);
    const READ: &str = "[location.href, document.readyState, document.documentElement.outerHTML]";
    /// Eigener Cookie-Speicher auf dem Mac, unter Windows liegt er neben der Datenbank.
    #[cfg(target_os = "macos")]
    const STORE: [u8; 16] = *b"rustrss-browser1";

    enum Ui {
        Load(String),
        Read(mpsc::Sender<String>),
        Clear,
        Quit,
    }

    /// Steuert das Fenster aus dem Arbeits-Thread, denn es selbst darf nie warten.
    #[derive(Clone)]
    struct Remote {
        ui: EventLoopProxy<Ui>,
        closed: Arc<AtomicBool>,
        ask: bool,
    }

    impl Remote {
        /// Adresse und Inhalt der Seite, sobald sie fertig geladen ist.
        fn read(&self) -> Option<(String, String)> {
            let (tx, rx) = mpsc::channel();
            self.ui.send_event(Ui::Read(tx)).ok()?;
            let raw = rx.recv_timeout(Duration::from_secs(3)).ok()?;
            let [href, state, html] = serde_json::from_str::<[String; 3]>(&raw).ok()?;
            (state == "complete").then_some((href, html))
        }

        fn fetch(&self, url: &str, known: Option<&Known>) -> Result<Page, String> {
            let before = self.read().map(|(href, _)| href);
            let _ = self.ui.send_event(Ui::Load(url.into()));
            let start = Instant::now();
            let mut asked: Option<Instant> = None;
            let mut last: Option<Page> = None;
            loop {
                std::thread::sleep(LOOK_EVERY);
                if self.closed.load(Ordering::Relaxed) {
                    return Err(CONSENT.into());
                }
                // Anfangs antwortet noch die vorige Seite.
                if let Some((href, html)) = self.read().filter(|(href, _)| Some(href) != before.as_ref()) {
                    match fulltext::extract(&html, &href, known) {
                        // Skripte bauen noch um, deshalb muss der Text zweimal gleich sein.
                        Ok(page) if last.as_ref() == Some(&page) => return Ok(page),
                        Ok(page) => (last, asked) = (Some(page), None),
                        Err(Problem::Consent) => {
                            asked.get_or_insert_with(Instant::now);
                        }
                        Err(Problem::NotFound) => {}
                    }
                }
                if !self.ask && asked.is_some_and(|t| t.elapsed() > CONSENT_LIMIT) {
                    return Err(CONSENT.into());
                }
                if start.elapsed() > if self.ask { ASK_LIMIT } else { QUIET_LIMIT } {
                    let note = if asked.is_some() { CONSENT } else { "Auf der Seite ließ sich kein Artikeltext finden." };
                    return last.ok_or_else(|| note.into());
                }
            }
        }

        fn work(&self, job: &Job) -> Answer {
            let known = Known { title: job.title.clone(), teaser: job.teaser.clone() };
            let remote = self.clone();
            let load = join(job.url.clone(), known, move |url, known| {
                std::future::ready(remote.fetch(&url, known.as_ref()))
            });
            let result = tokio::runtime::Builder::new_current_thread()
                .build()
                .map_err(|e| e.to_string())
                .and_then(|rt| rt.block_on(load));
            Answer { id: job.id.clone(), result }
        }
    }

    pub fn run(mode: Mode) {
        #[cfg_attr(windows, allow(unused_mut))]
        let mut events = EventLoopBuilder::<Ui>::with_user_event().build();
        #[cfg(target_os = "macos")]
        if mode != Mode::Ask {
            // Unsichtbar heißt auch: kein zweites Symbol im Dock.
            use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
            events.set_activation_policy(ActivationPolicy::Accessory);
        }
        let title = "Bitte die Abfrage selbst beantworten – danach geht es in der App weiter";
        let Ok(window) = WindowBuilder::new()
            .with_title(title)
            .with_inner_size(LogicalSize::new(1000.0, 800.0))
            .with_visible(mode == Mode::Ask)
            .build(&events)
        else {
            return;
        };
        let folder = Config::load().and_then(|c| c.database_path()).ok().and_then(|p| Some(p.parent()?.join("browser")));
        let mut context = WebContext::new(folder);
        let builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_autoplay(false)
            .with_new_window_req_handler(move |_, _| {
                if mode == Mode::Ask { NewWindowResponse::Allow } else { NewWindowResponse::Deny }
            })
            .with_url("about:blank");
        #[cfg(target_os = "macos")]
        let builder = {
            use wry::WebViewBuilderExtDarwin;
            builder.with_data_store_identifier(STORE)
        };
        let Ok(view) = builder.build(&window) else { return };

        let closed = Arc::new(AtomicBool::new(false));
        let remote = Remote { ui: events.create_proxy(), closed: closed.clone(), ask: mode == Mode::Ask };
        std::thread::spawn(move || {
            if mode == Mode::Clear {
                let _ = remote.ui.send_event(Ui::Clear);
                // Das Löschen läuft im Hintergrund weiter und meldet sich nicht.
                std::thread::sleep(Duration::from_secs(2));
            }
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                let Ok(job) = serde_json::from_str::<Job>(&line) else { continue };
                if host(&job.url).is_none() {
                    continue;
                }
                if let Ok(answer) = serde_json::to_string(&remote.work(&job)) {
                    println!("{answer}");
                }
            }
            let _ = remote.ui.send_event(Ui::Quit);
        });

        events.run(move |event, _, flow| {
            *flow = ControlFlow::Wait;
            let _ = (&window, &context);
            match event {
                Event::UserEvent(Ui::Load(url)) => {
                    let _ = view.load_url(&url);
                }
                Event::UserEvent(Ui::Read(tx)) => {
                    let _ = view.evaluate_script_with_callback(READ, move |r| {
                        let _ = tx.send(r);
                    });
                }
                Event::UserEvent(Ui::Clear) => {
                    let _ = view.clear_all_browsing_data();
                }
                Event::UserEvent(Ui::Quit) => *flow = ControlFlow::Exit,
                Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                    closed.store(true, Ordering::Relaxed);
                    window.set_visible(false);
                }
                _ => {}
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_preloads_sites_that_were_answered() {
        assert_eq!(host("https://www.Golem.de/news/a.html").as_deref(), Some("golem.de"));
        assert_eq!(host("file:///etc/passwd"), None);
        let db = Db::open_in_memory().unwrap();
        for (id, url) in [("a", "https://www.golem.de/a"), ("b", "https://heise.de/b"), ("c", "https://golem.de.example.org/c")] {
            let s = Story {
                id: id.into(),
                feed_id: "1".into(),
                title: format!("Titel {id}"),
                author: String::new(),
                url: url.into(),
                content: String::new(),
                tags: vec![],
                published: now() - 60,
                score: 0,
                read: false,
                starred: false,
                snoozed_until: None,
            };
            db.insert_story(&s, false).unwrap();
        }
        assert!(waiting(&db).unwrap().is_empty());
        set_hosts(&db, &BTreeSet::from(["golem.de".to_string()])).unwrap();
        let ids: Vec<String> = waiting(&db).unwrap().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["a"]);
    }
}
