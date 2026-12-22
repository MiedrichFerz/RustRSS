//! iced-Oberfläche: Feeds links, Artikelliste in der Mitte, Lese-Ansicht rechts.
//! Komplett per Tastatur bedienbar (siehe `SHORTCUTS`).

mod slider;
mod style;

use base64::Engine;
use iced::keyboard::{self, key::Named, Key};
use iced::widget::operation::{self, AbsoluteOffset, RelativeOffset};
use iced::time::Instant;
use iced::widget::{
    button, column, container, image, mouse_area, opaque, row, scrollable, stack, text, text_input, Space,
};
use iced::{font, time, window, Element, Fill, Font, Subscription, Task, Theme};
use reader_core::text::decode_entities;
use reader_core::{now, sync::sync, Config, Db, Feed, Story, StoryFilter};
use std::collections::HashMap;
use reader_newsblur::NewsBlur;
use std::time::Duration;

use reader_home::SESSION_KEY;
use slider::Slider;

/// Merkt sich die Stellung des Schalters „Gelesenes ausblenden“.
const UNREAD_ONLY_KEY: &str = "gui_unread_only";
const ROW_HEIGHT: f32 = 58.0;
const SEARCH_ID: &str = "search";
const LIST_ID: &str = "list";
const READER_ID: &str = "reader";
const NO_FOCUS: &str = "none";

const SHORTCUTS: &[(&[&str], &str)] = &[
    (&["j", "k"], "nächster / vorheriger Artikel"),
    (&["J", "K"], "nächster / vorheriger Blog"),
    (&["Leertaste"], "im Artikel weiterblättern"),
    (&["o", "Enter"], "im Browser öffnen"),
    (&["m"], "gelesen / ungelesen"),
    (&["s"], "merken"),
    (&["z"], "aufschieben"),
    (&["A", "A"], "alles in der Ansicht als gelesen markieren"),
    (&["u"], "Gelesenes aus- / einblenden"),
    (&["h"], "negativ trainierte Artikel zeigen / verstecken"),
    (&["/"], "suchen"),
    (&["Esc"], "Suche leeren"),
    (&["r"], "synchronisieren"),
    (&["?"], "diese Übersicht"),
];

const LOGO: &[u8] = include_bytes!("../assets/icon.png");

fn main() -> iced::Result {
    iced::application(App::boot, App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(|app: &App| app.theme.clone())
        .window(window::Settings {
            size: iced::Size::new(1400.0, 860.0),
            icon: window::icon::from_file_data(LOGO, None).ok(),
            ..Default::default()
        })
        .run()
}

// ---------- Zustand ----------

#[derive(Debug, Clone, PartialEq)]
enum Nav {
    All,
    Focus,
    Starred,
    Folder(String),
    Feed(Feed, u32),
}

#[derive(Default)]
struct LoginForm {
    user: String,
    pass: String,
    busy: bool,
}

enum Screen {
    Login(LoginForm),
    Main,
}

struct App {
    cfg: Config,
    db: Db,
    screen: Screen,
    /// Alle Feeds mit Ungelesen-Zahl, auch die in der Seitenleiste ausgeblendeten.
    feeds: Vec<(Feed, u32)>,
    nav: Vec<Nav>,
    nav_idx: usize,
    stories: Vec<Story>,
    sel: Option<usize>,
    body: String,
    query: String,
    /// Gelesene Artikel und Blogs ohne neue Artikel ausblenden.
    unread_only: bool,
    show_hidden: bool,
    list_offset: f32,
    list_height: f32,
    syncing: bool,
    confirm_mark_all: bool,
    status: String,
    /// Dekodierte Feed-Icons, nach Feed-ID.
    icons: HashMap<String, image::Handle>,
    logo: image::Handle,
    theme: Theme,
    slider: Slider,
    /// Zeitpunkt des letzten Bildes, für die Animation des Schiebereglers.
    now: Instant,
    show_help: bool,
}

#[derive(Debug, Clone)]
enum Message {
    Key(keyboard::Event),
    NavSelect(usize),
    StorySelect(usize),
    Query(String),
    QuerySubmit,
    ListScrolled(scrollable::Viewport),
    OpenLink,
    SetUnreadOnly(bool),
    Slider(slider::Event),
    Frame(Instant),
    ToggleHelp,
    Sync,
    Synced(Result<String, String>),
    LoginUser(String),
    LoginPass(String),
    LoginSubmit,
    LoggedIn(Result<String, String>),
}

impl App {
    fn boot() -> (Self, Task<Message>) {
        let cfg = Config::load().expect("Config nicht lesbar");
        let db = Db::open(&cfg.database_path().expect("Kein Datenpfad")).expect("Datenbank nicht zu öffnen");
        let logged_in = !reader_home::needs_login(&cfg, &db);
        let unread_only = db.get_kv(UNREAD_ONLY_KEY).ok().flatten().as_deref() != Some("0");
        let mut app = App {
            cfg,
            db,
            screen: if logged_in {
                Screen::Main
            } else {
                Screen::Login(LoginForm::default())
            },
            feeds: Vec::new(),
            nav: Vec::new(),
            nav_idx: 0,
            stories: Vec::new(),
            sel: None,
            body: String::new(),
            query: String::new(),
            unread_only,
            show_hidden: false,
            list_offset: 0.0,
            list_height: 600.0,
            syncing: false,
            confirm_mark_all: false,
            status: String::new(),
            icons: HashMap::new(),
            logo: image::Handle::from_bytes(LOGO),
            theme: style::theme(),
            slider: Slider::new(unread_only),
            now: Instant::now(),
            show_help: false,
        };
        app.reload_nav();
        app.reload_stories();
        let task = if logged_in { Task::done(Message::Sync) } else { Task::none() };
        (app, task)
    }

    fn title(&self) -> String {
        let unread: u32 = self.feeds.iter().map(|(_, c)| c).sum();
        if unread > 0 { format!("RSS-Reader ({unread})") } else { "RSS-Reader".into() }
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![keyboard::listen().map(Message::Key)];
        let minutes = self.cfg.sync.interval_minutes;
        if minutes > 0 && matches!(self.screen, Screen::Main) {
            subs.push(time::every(Duration::from_secs(minutes * 60)).map(|_| Message::Sync));
        }
        if self.slider.is_animating(self.now) {
            subs.push(window::frames().map(Message::Frame));
        }
        Subscription::batch(subs)
    }

    // ---------- Daten laden ----------

    /// Dekodiert neue Feed-Icons einmalig (Base64 → Bild-Handle).
    fn load_icons(&mut self) {
        for (f, _) in &self.feeds {
            if !f.favicon.is_empty()
                && !self.icons.contains_key(&f.id)
                && let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(f.favicon.trim())
            {
                self.icons.insert(f.id.clone(), image::Handle::from_bytes(bytes));
            }
        }
    }

    fn reload_nav(&mut self) {
        let current = self.nav.get(self.nav_idx).map(nav_key);
        self.feeds = self.db.feeds_with_unread().unwrap_or_default();
        self.nav = build_nav(&self.feeds, self.unread_only, current.as_deref());
        self.load_icons();
        self.nav_idx = current
            .and_then(|k| self.nav.iter().position(|n| nav_key(n) == k))
            .unwrap_or(0);
    }

    fn filter(&self) -> StoryFilter {
        let searching = !self.query.trim().is_empty();
        let mut f = StoryFilter {
            unread_only: self.unread_only && !searching,
            show_hidden: self.show_hidden,
            query: self.query.clone(),
            ..Default::default()
        };
        match self.nav.get(self.nav_idx) {
            Some(Nav::Focus) => f.focus_only = true,
            Some(Nav::Starred) => {
                f.starred_only = true;
                f.unread_only = false;
            }
            Some(Nav::Folder(name)) => f.folder = Some(name.clone()),
            Some(Nav::Feed(feed, _)) => f.feed_id = Some(feed.id.clone()),
            _ => {}
        }
        f
    }

    fn reload_stories(&mut self) {
        let selected_id = self.sel.and_then(|i| self.stories.get(i)).map(|s| s.id.clone());
        match self.db.stories(&self.filter()) {
            Ok(list) => self.stories = list,
            Err(e) => self.status = format!("Fehler beim Laden: {e}"),
        }
        self.sel = selected_id.and_then(|id| self.stories.iter().position(|s| s.id == id));
        if self.sel.is_none() {
            self.body.clear();
        }
    }

    /// Wie `reload_stories`, aber der gerade offene Artikel bleibt offen, auch
    /// wenn er inzwischen als gelesen gilt (z. B. beim automatischen Sync).
    fn reload_keeping_open(&mut self) {
        let open = self.selected().cloned();
        let body = self.body.clone();
        self.reload_stories();
        if let (None, Some(s)) = (self.sel, open) {
            let pos = self.stories.iter().position(|o| o.published < s.published).unwrap_or(self.stories.len());
            self.stories.insert(pos, s);
            self.sel = Some(pos);
            self.body = body;
        }
    }

    fn selected(&self) -> Option<&Story> {
        self.sel.and_then(|i| self.stories.get(i))
    }

    // ---------- Aktionen ----------

    fn select_story(&mut self, idx: usize) -> Task<Message> {
        if idx >= self.stories.len() {
            return Task::none();
        }
        self.sel = Some(idx);
        let story = &mut self.stories[idx];
        self.body = html2text::from_read(story.content.as_bytes(), 400).unwrap_or_else(|_| story.content.clone());
        if !story.read {
            story.read = true;
            let _ = self.db.set_read(&story.id, true);
            self.reload_nav();
        }
        // Lese-Ansicht nach oben, Auswahl in der Liste sichtbar halten.
        let top = idx as f32 * ROW_HEIGHT;
        let mut y = self.list_offset;
        if top < y {
            y = top;
        } else if top + ROW_HEIGHT > y + self.list_height {
            y = top + ROW_HEIGHT - self.list_height;
        }
        Task::batch([
            operation::snap_to(READER_ID, RelativeOffset::START),
            operation::scroll_to(LIST_ID, AbsoluteOffset { x: 0.0, y }),
        ])
    }

    fn select_nav(&mut self, idx: usize) -> Task<Message> {
        self.nav_idx = idx.min(self.nav.len().saturating_sub(1));
        self.sel = None;
        // Ein eben leer gelesener Blog verschwindet erst jetzt, beim Verlassen.
        self.reload_nav();
        self.reload_stories();
        operation::snap_to(LIST_ID, RelativeOffset::START)
    }

    fn set_unread_only(&mut self, on: bool) -> Task<Message> {
        self.unread_only = on;
        self.now = Instant::now();
        self.slider.set(on, self.now);
        let _ = self.db.set_kv(UNREAD_ONLY_KEY, if on { "1" } else { "0" });
        self.status = if on { "Gelesenes ausgeblendet" } else { "Alle Artikel und Blogs" }.into();
        self.select_nav(self.nav_idx)
    }

    fn start_sync(&mut self) -> Task<Message> {
        if self.syncing || !matches!(self.screen, Screen::Main) {
            return Task::none();
        }
        self.syncing = true;
        self.status = "Synchronisiere …".into();
        let cfg = self.cfg.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || run_sync(&cfg))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::Synced,
        )
    }

    fn toggle_read(&mut self) {
        let Some(i) = self.sel else { return };
        let s = &mut self.stories[i];
        s.read = !s.read;
        let _ = self.db.set_read(&s.id, s.read);
        self.status = if s.read { "Als gelesen markiert" } else { "Als ungelesen markiert" }.into();
        self.reload_nav();
    }

    fn toggle_star(&mut self) {
        let Some(i) = self.sel else { return };
        let s = &mut self.stories[i];
        s.starred = !s.starred;
        let _ = self.db.set_starred(&s.id, s.starred);
        self.status = if s.starred { "Gemerkt" } else { "Nicht mehr gemerkt" }.into();
    }

    fn snooze(&mut self) {
        let Some(i) = self.sel else { return };
        let days = self.cfg.sync.snooze_days;
        let s = &mut self.stories[i];
        let until = now() + days * 86_400;
        s.read = false;
        s.snoozed_until = Some(until);
        let _ = self.db.set_read(&s.id, false);
        let _ = self.db.snooze(&s.id, Some(until));
        self.status = format!("Aufgeschoben bis {}", fmt_date(until));
        self.reload_nav();
    }

    fn mark_all_read(&mut self) {
        if !self.confirm_mark_all {
            self.confirm_mark_all = true;
            self.status = "Nochmal A drücken, um alles in dieser Ansicht als gelesen zu markieren".into();
            return;
        }
        self.confirm_mark_all = false;
        let feed = match self.nav.get(self.nav_idx) {
            Some(Nav::Feed(f, _)) => Some(f.id.clone()),
            _ => None,
        };
        // Ordner/Fokus: nur die sichtbaren Artikel; Feed/Alle: alles bis jetzt.
        let n = match self.nav.get(self.nav_idx) {
            Some(Nav::Folder(_)) | Some(Nav::Focus) | Some(Nav::Starred) => {
                let ids: Vec<String> = self.stories.iter().filter(|s| !s.read).map(|s| s.id.clone()).collect();
                ids.iter().filter(|id| self.db.set_read(id, true).is_ok()).count()
            }
            _ => self.db.mark_all_read(feed.as_deref(), now() + 1).unwrap_or(0),
        };
        self.status = format!("{n} Artikel als gelesen markiert");
        self.reload_nav();
        self.reload_stories();
    }

    fn open_link(&mut self) {
        if let Some(s) = self.selected()
            && let Err(e) = open::that_detached(&s.url)
        {
            self.status = format!("Link lässt sich nicht öffnen: {e}");
        }
    }

    fn on_key(&mut self, event: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyPressed { modified_key, modifiers, .. } = event else {
            return Task::none();
        };
        if modifiers.control() || modifiers.alt() || !matches!(self.screen, Screen::Main) {
            return Task::none();
        }
        if self.show_help {
            if matches!(modified_key.as_ref(), Key::Character("?") | Key::Named(Named::Escape | Named::F1)) {
                self.show_help = false;
            }
            return Task::none();
        }
        let is_mark_all = matches!(&modified_key, Key::Character(c) if c.as_str() == "A");
        if !is_mark_all {
            self.confirm_mark_all = false;
        }
        let next = self.sel.map_or(0, |i| (i + 1).min(self.stories.len().saturating_sub(1)));
        let prev = self.sel.map_or(0, |i| i.saturating_sub(1));
        match modified_key.as_ref() {
            Key::Character("j") | Key::Named(Named::ArrowDown) => return self.select_story(next),
            Key::Character("k") | Key::Named(Named::ArrowUp) => return self.select_story(prev),
            Key::Character("J") => return self.select_nav(self.nav_idx + 1),
            Key::Character("K") => return self.select_nav(self.nav_idx.saturating_sub(1)),
            Key::Character("o") | Key::Named(Named::Enter) => self.open_link(),
            Key::Character("m") => self.toggle_read(),
            Key::Character("s") => self.toggle_star(),
            Key::Character("z") => self.snooze(),
            Key::Character("A") => self.mark_all_read(),
            Key::Character("r") => return self.start_sync(),
            Key::Character("u") => return self.set_unread_only(!self.unread_only),
            Key::Character("h") => {
                self.show_hidden = !self.show_hidden;
                self.status =
                    if self.show_hidden { "Ausgeblendete werden angezeigt" } else { "Ausgeblendete versteckt" }.into();
                self.reload_stories();
            }
            Key::Character("?") | Key::Named(Named::F1) => self.show_help = true,
            Key::Character("/") => {
                return Task::batch([operation::focus(SEARCH_ID), operation::select_all(SEARCH_ID)]);
            }
            Key::Named(Named::Escape) if !self.query.is_empty() => {
                self.query.clear();
                self.reload_stories();
            }
            Key::Named(Named::Space) => {
                // Lese-Ansicht ein Stück weiterblättern.
                return operation::scroll_by(READER_ID, AbsoluteOffset { x: 0.0, y: 400.0 });
            }
            _ => {}
        }
        Task::none()
    }

    // ---------- Update ----------

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Key(e) => return self.on_key(e),
            Message::NavSelect(i) => return self.select_nav(i),
            Message::StorySelect(i) => return self.select_story(i),
            Message::Query(q) => {
                self.query = q;
                self.sel = None;
                self.reload_stories();
            }
            Message::QuerySubmit => {
                // Fokus aus dem Suchfeld nehmen, damit j/k wieder funktionieren.
                let first = self.select_story(0);
                return Task::batch([operation::focus(NO_FOCUS), first]);
            }
            Message::ListScrolled(v) => {
                self.list_offset = v.absolute_offset().y;
                self.list_height = v.bounds().height;
            }
            Message::OpenLink => self.open_link(),
            Message::Sync => return self.start_sync(),
            Message::Synced(res) => {
                self.syncing = false;
                match res {
                    Ok(report) => self.status = format!("Sync fertig: {report}"),
                    Err(e) if e.contains("Sitzung") => {
                        let _ = self.db.delete_kv(SESSION_KEY);
                        self.screen = Screen::Login(LoginForm::default());
                        self.status = e;
                    }
                    Err(e) => self.status = format!("Sync fehlgeschlagen: {e}"),
                }
                self.reload_nav();
                self.reload_keeping_open();
            }
            Message::SetUnreadOnly(on) => return self.set_unread_only(on),
            Message::Slider(e) => {
                self.now = Instant::now();
                if let Some(on) = self.slider.update(e, self.now) {
                    return self.set_unread_only(on);
                }
            }
            Message::Frame(at) => self.now = at,
            Message::ToggleHelp => self.show_help = !self.show_help,
            Message::LoginUser(u) => {
                if let Screen::Login(f) = &mut self.screen {
                    f.user = u;
                }
            }
            Message::LoginPass(p) => {
                if let Screen::Login(f) = &mut self.screen {
                    f.pass = p;
                }
            }
            Message::LoginSubmit => {
                if let Screen::Login(f) = &mut self.screen {
                    if f.busy || f.user.is_empty() {
                        return Task::none();
                    }
                    f.busy = true;
                    self.status = "Melde an …".into();
                    let (u, p) = (f.user.clone(), std::mem::take(&mut f.pass));
                    return login_task(move || NewsBlur::login(&u, &p));
                }
            }
            Message::LoggedIn(Ok(session)) => {
                if let Err(e) = self.db.set_kv(SESSION_KEY, &session) {
                    self.status = format!("Sitzung nicht speicherbar: {e}");
                    return Task::none();
                }
                self.screen = Screen::Main;
                return self.start_sync();
            }
            Message::LoggedIn(Err(e)) => {
                if let Screen::Login(f) = &mut self.screen {
                    f.busy = false;
                }
                self.status = e;
            }
        }
        Task::none()
    }

    // ---------- Ansicht ----------

    fn view(&self) -> Element<'_, Message> {
        match &self.screen {
            Screen::Login(form) => self.view_login(form),
            Screen::Main => self.view_main(),
        }
    }

    fn view_login<'a>(&'a self, f: &'a LoginForm) -> Element<'a, Message> {
        let form = column![
            row![image(self.logo.clone()).width(44).height(44), text("Bei NewsBlur anmelden").size(24).font(BOLD)]
                .spacing(14)
                .align_y(iced::Alignment::Center),
            text_input("Benutzername", &f.user)
                .on_input(Message::LoginUser)
                .on_submit(Message::LoginSubmit)
                .padding(10)
                .style(style::input),
            text_input("Passwort", &f.pass)
                .secure(true)
                .on_input(Message::LoginPass)
                .on_submit(Message::LoginSubmit)
                .padding(10)
                .style(style::input),
            button("Anmelden")
                .padding([9, 18])
                .style(style::accent)
                .on_press_maybe((!f.busy).then_some(Message::LoginSubmit)),
            text(&self.status).size(13).color(style::ACCENT),
            text("Gespeichert wird nur die Sitzung, nie das Passwort. Per Google registriert? Dann in den \
                  NewsBlur-Einstellungen ein Passwort setzen. Alternativ einen Homeserver in der \
                  config.toml eintragen (siehe README).")
            .size(12)
            .color(style::DIM),
        ]
        .spacing(14);
        let card = container(form).padding(28).max_width(460).style(style::dialog);
        container(scrollable(container(card).center_x(Fill).padding(20))).center(Fill).into()
    }

    fn view_main(&self) -> Element<'_, Message> {
        let top = row![
            text_input("Artikel durchsuchen …", &self.query)
                .id(SEARCH_ID)
                .on_input(Message::Query)
                .on_submit(Message::QuerySubmit)
                .padding([9, 14])
                .size(14)
                .style(style::input)
                .width(Fill),
            button(text(if self.syncing { "Synchronisiere …" } else { "Synchronisieren" }).size(13))
                .padding([9, 14])
                .on_press_maybe((!self.syncing).then_some(Message::Sync))
                .style(style::soft),
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center);

        let body = row![
            container(self.view_nav()).padding(8).width(270).height(Fill).style(style::panel),
            container(self.view_list()).padding(8).width(440).height(Fill).style(style::panel),
            container(self.view_reader()).padding(8).width(Fill).height(Fill).style(style::panel),
        ]
        .spacing(10)
        .height(Fill);

        let main = column![top, body, self.view_footer()].spacing(10).padding(12);
        if self.show_help { stack![main, self.view_help_dialog()].into() } else { main.into() }
    }

    /// Untere Zeile: Schieberegler, Statusmeldung, Tastenkürzel.
    fn view_footer(&self) -> Element<'_, Message> {
        let label = mouse_area(text("Gelesenes ausblenden").size(13).wrapping(text::Wrapping::None))
            .on_press(Message::SetUnreadOnly(!self.unread_only))
            .interaction(iced::mouse::Interaction::Pointer);
        let mut status = self.status.clone();
        if self.show_hidden {
            status.push_str(if status.is_empty() { "" } else { " · " });
            status.push_str("inkl. ausgeblendete");
        }
        let status = text(status).size(12).color(style::DIM).wrapping(text::Wrapping::None);
        let help = button(row![keycap("?"), text("Tastenkürzel").size(13)].spacing(8).align_y(iced::Alignment::Center))
            .padding([4, 10])
            .style(style::soft)
            .on_press(Message::ToggleHelp);
        row![
            self.slider.view(self.now, Message::Slider),
            label,
            container(status).width(Fill).padding([0, 14]).clip(true),
            help,
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .into()
    }

    fn view_help_dialog(&self) -> Element<'_, Message> {
        let head = row![
            text("Tastenkürzel").size(20).font(BOLD).width(Fill),
            button(text("Schließen (Esc)").size(12)).padding([6, 12]).style(style::soft).on_press(Message::ToggleHelp),
        ]
        .align_y(iced::Alignment::Center);
        let list = scrollable(container(shortcut_list()).padding(iced::padding::right(14))).style(style::scroll);
        let card = container(column![head, list].spacing(18)).padding(24).max_width(540).style(style::dialog);
        // Klick neben das Fenster schließt es, Klicks darin nicht.
        opaque(
            mouse_area(container(opaque(card)).center(Fill).padding(30).style(style::backdrop))
                .on_press(Message::ToggleHelp),
        )
    }

    fn view_nav(&self) -> Element<'_, Message> {
        let items = self.nav.iter().enumerate().map(|(i, n)| {
            let sum = |folder: Option<&String>| {
                self.feeds.iter().filter(|(f, _)| folder.is_none_or(|n| *n == f.folder)).map(|(_, c)| c).sum::<u32>()
            };
            let (label, count, indent, bold) = match n {
                Nav::All => ("Alle Artikel", sum(None), 0.0, true),
                Nav::Focus => ("Fokus", 0, 0.0, true),
                Nav::Starred => ("Gemerkt", 0, 0.0, true),
                Nav::Folder(f) => (f.as_str(), sum(Some(f)), 0.0, true),
                Nav::Feed(f, c) => (f.title.as_str(), *c, if f.folder.is_empty() { 0.0 } else { 12.0 }, false),
            };
            let label = text(label).size(14).wrapping(text::Wrapping::None).font(if bold { BOLD } else { Font::DEFAULT });
            // Titel wird abgeschnitten, der Zähler bleibt immer sichtbar.
            let label = container(label).width(Fill).clip(true);
            let count: Element<'_, Message> = if count > 0 {
                container(text(count).size(11).color(style::ACCENT)).padding([2, 7]).style(style::badge).into()
            } else {
                Space::new().into()
            };
            let mut line = row![Space::new().width(indent)].height(Fill).align_y(iced::Alignment::Center);
            if let Nav::Feed(f, _) = n {
                line = line.push(self.icon(&f.id)).push(Space::new().width(8));
            }
            button(line.push(label).push(count))
                .width(Fill)
                .height(32)
                .padding([0, 8])
                .style(style::list_row(i == self.nav_idx))
                .on_press(Message::NavSelect(i))
                .into()
        });
        // Rechter Rand, damit der Scrollbalken nichts verdeckt.
        slim_scroll(column(items).spacing(2).padding(iced::padding::right(12))).into()
    }

    /// Icon eines Feeds (16 × 16) oder ein gleich großer Platzhalter.
    fn icon(&self, feed_id: &str) -> Element<'_, Message> {
        match self.icons.get(feed_id) {
            Some(h) => image(h.clone()).width(16).height(16).into(),
            None => Space::new().width(16).height(16).into(),
        }
    }

    fn view_list(&self) -> Element<'_, Message> {
        let title = match self.nav.get(self.nav_idx) {
            _ if !self.query.trim().is_empty() => "Suchergebnisse",
            Some(Nav::Focus) => "Fokus",
            Some(Nav::Starred) => "Gemerkt",
            Some(Nav::Folder(f)) => f,
            Some(Nav::Feed(f, _)) => &f.title,
            _ => "Alle Artikel",
        };
        let head = row![
            container(text(title).size(17).font(BOLD).wrapping(text::Wrapping::None)).width(Fill).clip(true),
            text(format!("{} Artikel", self.stories.len())).size(12).color(style::DIM),
        ]
        .spacing(10)
        .padding([6, 12])
        .align_y(iced::Alignment::Center);

        if self.stories.is_empty() {
            let msg = if !self.query.is_empty() {
                "Keine Treffer"
            } else if self.unread_only {
                "Alles gelesen"
            } else {
                "Keine Artikel in dieser Ansicht"
            };
            return column![head, container(text(msg).size(14).color(style::DIM)).center(Fill)].into();
        }
        let items = self.stories.iter().enumerate().map(|(i, s)| {
            let marker = match (s.starred, s.score) {
                (true, _) => "★ ",
                (_, 1) => "▲ ",
                (_, -1) => "▼ ",
                _ => "",
            };
            let title = text(format!("{marker}{}", decode_entities(&s.title)))
                .size(14)
                .wrapping(text::Wrapping::None)
                .color(if s.read { style::DIM } else { style::TEXT })
                .font(if s.read { Font::DEFAULT } else { BOLD });
            let meta = text(format!("{} · {}", self.feed_title(&s.feed_id), fmt_date(s.published)))
                .size(12)
                .color(style::DIM)
                .wrapping(text::Wrapping::None);
            let dot = container(Space::new().width(8).height(8)).style(style::dot(!s.read));
            let content = row![dot, self.icon(&s.feed_id), column![title, meta].spacing(4).width(Fill).clip(true)]
                .spacing(10)
                .align_y(iced::Alignment::Center);
            button(content)
                .width(Fill)
                .height(ROW_HEIGHT)
                .padding([6, 8])
                .style(style::list_row(Some(i) == self.sel))
                .on_press(Message::StorySelect(i))
                .into()
        });
        let list = slim_scroll(column(items).padding(iced::padding::right(12)))
            .id(LIST_ID)
            .on_scroll(Message::ListScrolled);
        column![head, list].spacing(6).into()
    }

    fn view_reader(&self) -> Element<'_, Message> {
        let Some(s) = self.selected() else {
            // Ohne offenen Artikel ist hier Platz für die Tastenkürzel.
            let hint = column![
                text("Kein Artikel geöffnet").size(20).font(BOLD),
                text("Links einen anklicken oder mit der Tastatur loslegen:").size(14).color(style::DIM),
                Space::new().height(6),
                shortcut_list(),
            ]
            .spacing(8)
            .max_width(480);
            return slim_scroll(container(hint).center_x(Fill).padding(28)).into();
        };
        let mut meta = vec![fmt_date(s.published)];
        if !s.author.is_empty() {
            meta.push(s.author.clone());
        }
        if !s.tags.is_empty() {
            meta.push(s.tags.join(", "));
        }
        let source = row![self.icon(&s.feed_id), text(self.feed_title(&s.feed_id)).size(13).color(style::ACCENT)]
            .spacing(8)
            .align_y(iced::Alignment::Center);
        let content = column![
            source,
            text(decode_entities(&s.title)).size(26).font(BOLD).line_height(1.25),
            text(meta.join(" · ")).size(12).color(style::DIM),
            button(text("Im Browser öffnen").size(13)).padding([7, 14]).style(style::accent).on_press(Message::OpenLink),
            Space::new().height(4),
            text(&self.body).size(16).line_height(1.6),
        ]
        .spacing(12)
        .max_width(760);
        slim_scroll(container(content).center_x(Fill).padding([20, 28])).id(READER_ID).into()
    }

    fn feed_title(&self, id: &str) -> String {
        self.feeds
            .iter()
            .find(|(f, _)| f.id == id)
            .map(|(f, _)| f.title.clone())
            .unwrap_or_default()
    }
}

const BOLD: Font = Font { weight: font::Weight::Bold, ..Font::DEFAULT };

/// Senkrechter Scrollbereich mit schmalem Balken.
fn slim_scroll<'a>(content: impl Into<Element<'a, Message>>) -> scrollable::Scrollable<'a, Message> {
    let bar = scrollable::Scrollbar::new().width(6).scroller_width(6);
    scrollable(content)
        .direction(scrollable::Direction::Vertical(bar))
        .style(style::scroll)
        .width(Fill)
        .height(Fill)
}

fn keycap(key: &str) -> Element<'_, Message> {
    container(text(key).size(12).font(BOLD)).padding([3, 8]).style(style::keycap).into()
}

fn shortcut_list() -> Element<'static, Message> {
    let lines = SHORTCUTS.iter().map(|(keys, action)| {
        let keys = row(keys.iter().map(|k| keycap(k))).spacing(5);
        row![container(keys).width(150), text(*action).size(14).width(Fill)]
            .align_y(iced::Alignment::Center)
            .into()
    });
    column(lines).spacing(9).into()
}

/// Baut die Seitenleiste. Mit `hide_empty` fehlen Blogs ohne neue Artikel (und
/// Ordner, die dadurch leer wären), außer dem gerade geöffneten Eintrag.
fn build_nav(feeds: &[(Feed, u32)], hide_empty: bool, current: Option<&str>) -> Vec<Nav> {
    let mut nav = vec![Nav::All, Nav::Focus, Nav::Starred];
    let mut last_folder = "";
    for (feed, unread) in feeds {
        let entry = Nav::Feed(feed.clone(), *unread);
        let folder = Nav::Folder(feed.folder.clone());
        let show = !hide_empty || *unread > 0 || current == Some(nav_key(&entry).as_str());
        let show_folder = show || current == Some(nav_key(&folder).as_str());
        if show_folder && !feed.folder.is_empty() && last_folder != feed.folder {
            nav.push(folder);
            last_folder = &feed.folder;
        }
        if show {
            nav.push(entry);
        }
    }
    nav
}

fn nav_key(n: &Nav) -> String {
    match n {
        Nav::All => "all".into(),
        Nav::Focus => "focus".into(),
        Nav::Starred => "starred".into(),
        Nav::Folder(f) => format!("folder:{f}"),
        Nav::Feed(f, _) => format!("feed:{}", f.id),
    }
}

/// Führt eine blockierende Anmeldung im Hintergrund aus.
fn login_task(f: impl FnOnce() -> anyhow::Result<String> + Send + 'static) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || f().map_err(|e| format!("{e:#}")))
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::LoggedIn,
    )
}

/// Läuft im Hintergrund-Thread mit eigener DB-Verbindung.
fn run_sync(cfg: &Config) -> Result<String, String> {
    let inner = || -> anyhow::Result<String> {
        let mut db = Db::open(&cfg.database_path()?)?;
        // Homeserver, wenn eingerichtet und erreichbar – sonst direkt NewsBlur.
        let mut src = reader_home::connect(cfg, &db)?;
        Ok(sync(&mut db, src.as_mut(), cfg)?.to_string())
    };
    inner().map_err(|e| format!("{e:#}"))
}

/// Unix-Zeit → "TT.MM.JJJJ" (UTC, ohne zusätzliche Abhängigkeit).
fn fmt_date(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    // Algorithmus von Howard Hinnant (civil_from_days)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{d:02}.{m:02}.{y}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(id: &str, folder: &str, unread: u32) -> (Feed, u32) {
        let f = Feed {
            id: id.into(),
            title: id.into(),
            folder: folder.into(),
            site_url: String::new(),
            favicon: String::new(),
        };
        (f, unread)
    }

    #[test]
    fn nav_hides_blogs_without_new_articles() {
        let feeds = [feed("a", "", 0), feed("b", "", 2), feed("c", "Leer", 0), feed("d", "Tech", 0), feed("e", "Tech", 1)];
        let keys = |hide, cur| build_nav(&feeds, hide, cur).iter().skip(3).map(nav_key).collect::<Vec<_>>();
        assert_eq!(keys(true, None), ["feed:b", "folder:Tech", "feed:e"]);
        assert_eq!(keys(false, None).len(), 7);
        // Der offene Eintrag bleibt stehen, auch wenn er leer gelesen ist.
        assert_eq!(keys(true, Some("feed:a"))[0], "feed:a");
        assert!(keys(true, Some("folder:Leer")).contains(&"folder:Leer".to_string()));
    }

    #[test]
    fn date_format() {
        assert_eq!(super::fmt_date(1_700_000_000), "14.11.2023");
        assert_eq!(super::fmt_date(0), "01.01.1970");
    }
}
