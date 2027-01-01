//! iced-Oberfläche: Feeds links, Artikelliste in der Mitte, Lese-Ansicht rechts.
//! Komplett per Tastatur bedienbar (siehe `SHORTCUTS`).

mod article_view;
mod browser;
mod bundles;
mod rules;
mod overview;
mod pictures;
mod preview;
mod settings;
mod share;
mod slider;
mod style;

use base64::Engine;
use iced::keyboard::{self, key::Named, Key};
use iced::widget::operation::{self, AbsoluteOffset, RelativeOffset};
use iced::time::Instant;
use iced::widget::{
    button, column, container, image, mouse_area, opaque, row, scrollable, stack, svg, text, text_input, tooltip, Space,
};
use iced::{event, font, time, window, Element, Event, Fill, Font, Subscription, Task, Theme};
use pictures::{Picture, Pictures};
use preview::{Preview, State, PREVIEW_ID};
use reader_home::page::Loaded;
use reader_core::article::{self, Block};
use reader_core::digest::{self, short_name, teaser, OVERVIEW_MARGIN};
use reader_core::text::decode_entities;
use reader_core::{now, sync::sync, Config, Db, Feed, Sort, Story, StoryFilter, DEFAULT_LIMIT};
use bundles::Bundles;
use overview::Period;
use std::collections::{BTreeSet, HashMap, HashSet};
use reader_newsblur::NewsBlur;
use std::time::Duration;

use reader_home::SESSION_KEY;
use settings::{Number, Toggle};
use slider::Slider;

const SORT_KEY: &str = "gui_sort";
const FONT_SIZE_KEY: &str = "gui_font_size";
const FONT_SIZES: std::ops::RangeInclusive<u32> = 12..=28;
const SCALE_KEY: &str = "gui_scale";
const ROW_HEIGHT: f32 = 58.0;
/// Im Überblick stehen zusätzlich die Quellen in der Zeile.
const OVERVIEW_ROW_HEIGHT: f32 = 78.0;
/// Weitere Berichte zu einem Thema im Überblick, nur mit Überschrift.
const REPORT_ROW_HEIGHT: f32 = 26.0;
/// So viele Artikel eines Zeitraums durchsucht der Überblick nach Themen.
const OVERVIEW_LIMIT: u32 = 5000;
const SEARCH_ID: &str = "search";
const LIST_ID: &str = "list";
const READER_ID: &str = "reader";
/// So weit blättern Bild auf und Bild ab.
const PAGE_STEP: f32 = 400.0;
/// Abstand zwischen den Flächen und zum Fensterrand.
const GAP: f32 = 6.0;
const NAV_WIDTH: f32 = 235.0;
const LIST_WIDTH: f32 = 540.0;
/// Spalte mit Icon und Kurzname des Blogs in der Artikelliste.
const BLOG_WIDTH: f32 = 74.0;
const NO_FOCUS: &str = "none";

const SHORTCUTS: &[(&[&str], &str)] = &[
    (&["→", "←"], "nächster / vorheriger Artikel (auch j / k)"),
    (&["J", "K"], "nächster / vorheriger Blog"),
    (&["Leertaste"], "Vorschau mit dem kompletten Artikel"),
    (&["Bild ↓", "Bild ↑"], "im Artikel blättern"),
    (&["o", "Enter"], "im Browser öffnen"),
    (&["m"], "gelesen / ungelesen"),
    (&["M"], "ganzes Thema als gelesen markieren"),
    (&["g"], "gebündeltes Thema auf- / zuklappen"),
    (&["G"], "im Überblick alle Berichte auf- / zuklappen"),
    (&["s"], "merken"),
    (&["z"], "aufschieben"),
    (&["x"], "Regeln für Wörter: ausblenden, hervorheben, merken"),
    (&["c"], "Link kopieren"),
    (&["+", "-"], "Schrift größer / kleiner"),
    (if cfg!(target_os = "macos") { &["Cmd +", "Cmd -"] } else { &["Strg +", "Strg -"] }, "Oberfläche größer / kleiner"),
    (&["b"], "Bilder ein- / ausschalten"),
    (&["t"], "Sortierung wechseln, im Überblick den Zeitraum"),
    (&["A", "A"], "alles in der Ansicht als gelesen markieren"),
    (&["u"], "Gelesenes aus- / einblenden"),
    (&["h"], "ausgeblendete Artikel zeigen / verstecken"),
    (&["/"], "suchen"),
    (&["Esc"], "Suche leeren"),
    (&["r"], "synchronisieren"),
    (&["e"], "ähnliche Artikel auf- / zuklappen"),
    (&[","], "Einstellungen"),
    (&["?"], "diese Übersicht"),
];

const LOGO: &[u8] = include_bytes!("../assets/icon.png");
const SETTINGS_ICON: &[u8] = include_bytes!("../assets/settings.svg");
const READ_ICON: &[u8] = include_bytes!("../assets/read.svg");
const UNREAD_ICON: &[u8] = include_bytes!("../assets/unread.svg");
const SYNC_ICON: &str = include_str!("../assets/sync.svg");
/// Dauer einer Umdrehung des Sync-Icons.
const SYNC_TURN: Duration = Duration::from_millis(1100);
/// Einzelbilder pro Umdrehung. Jedes wird eigens gezeichnet, ein gedrehtes Bild wäre ausgefranst.
const SYNC_FRAMES: usize = 36;

fn main() -> iced::Result {
    if browser::is_window() {
        return Ok(());
    }
    iced::application(App::boot, App::update, App::view)
        .title(App::title)
        .subscription(App::subscription)
        .theme(|app: &App| app.theme.clone())
        .default_font(FONT)
        .scale_factor(|app: &App| app.scale as f32 / 100.0)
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
    Overview,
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

#[derive(Debug, Clone, Copy, PartialEq)]
enum Dialog {
    Help,
    Settings,
    Rules,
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
    bundles: Bundles,
    /// Mini-Zusammenfassungen nach Artikel-ID.
    teasers: HashMap<String, String>,
    sel: Option<usize>,
    /// Der offene Artikel, zerlegt in Bausteine.
    article: Vec<Block>,
    pictures: Pictures,
    query: String,
    show_hidden: bool,
    list_offset: f32,
    list_height: f32,
    syncing: bool,
    confirm_mark_all: bool,
    status: String,
    /// Dekodierte Feed-Icons, nach Feed-ID.
    icons: HashMap<String, image::Handle>,
    logo: image::Handle,
    sync_icons: Vec<svg::Handle>,
    sync_started: Instant,
    theme: Theme,
    settings_icon: svg::Handle,
    read_icon: svg::Handle,
    unread_icon: svg::Handle,
    /// Ein Schieberegler je `Toggle`, er hält auch dessen Stellung.
    sliders: [Slider; Toggle::ALL.len()],
    /// Zeitpunkt des letzten Bildes, für die Animation des Schiebereglers.
    now: Instant,
    dialog: Option<Dialog>,
    rules: rules::Form,
    /// Schnellvorschau mit dem kompletten Artikel.
    preview: Option<Preview>,
    /// Artikel anderer Blogs zum Thema des offenen Artikels.
    similar: Vec<Story>,
    show_similar: bool,
    similar_counts: HashMap<String, u32>,
    outdated_counts: HashMap<String, u32>,
    /// Artikel, die eine Regel hervorhebt.
    highlighted: HashSet<String>,
    sort: Sort,
    /// Suchtreffer nach Relevanz, bis eine andere Sortierung gewählt wird.
    by_relevance: bool,
    show_share: bool,
    font_size: u32,
    /// Zeitraum des Überblicks.
    period: Period,
    /// Im Überblick stehen alle Berichte ausgeklappt unter ihrem Thema.
    expanded: bool,
    /// Ab wann „seit zuletzt“ zählt.
    last_visit: i64,
    /// Skalierung der ganzen Oberfläche in Prozent, zusätzlich zu der des Systems.
    scale: u32,
    /// Seiten, deren Cookie-Abfrage im Browserfenster beantwortet ist.
    browser_hosts: BTreeSet<String>,
    /// Das Browserfenster lädt gerade Artikel vorab.
    preloading: bool,
}

#[derive(Debug, Clone)]
enum Message {
    Key(keyboard::Event),
    NavSelect(usize),
    StorySelect(usize),
    Query(String),
    QuerySubmit,
    ClearSearch,
    ListScrolled(scrollable::Viewport),
    OpenLink,
    SetToggle(Toggle, bool),
    Slider(Toggle, slider::Event),
    SetNumber(Number, bool),
    Frame(Instant),
    Dialog(Option<Dialog>),
    Rules(rules::Event),
    OpenPreview,
    ClosePreview,
    PreviewLoaded(String, Result<Loaded, String>),
    AskConsent,
    BrowserPreloaded(Result<usize, String>),
    ClearBrowser,
    BrowserCleared(Result<(), String>),
    ToggleBundle(String),
    ToggleSimilar,
    OpenSimilar(usize),
    MarkSimilarRead,
    SetSort(Sort),
    SetPeriod(Period),
    ToggleExpanded,
    ToggleRead,
    ToggleStar,
    Snooze,
    ToggleShare,
    Share(share::Target),
    FontSize(i32),
    Scale(u32),
    PictureLoaded(String, Picture),
    OpenUrl(String),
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
        let sliders = Toggle::ALL.map(|t| {
            Slider::new(match t.key() {
                Some(key) => db.get_kv(key).ok().flatten().map_or(t.default_on(), |v| v != "0"),
                None => cfg.retention.keep_starred,
            })
        });
        let sort = db.get_kv(SORT_KEY).ok().flatten().map_or(Sort::Newest, |s| sort_from_key(&s));
        let font_size = db.get_kv(FONT_SIZE_KEY).ok().flatten().and_then(|s| s.parse().ok()).unwrap_or(16);
        let scale = db.get_kv(SCALE_KEY).ok().flatten().and_then(|s| s.parse().ok()).unwrap_or(settings::SCALE_DEFAULT);
        let (period, last_visit) = (Period::load(&db), overview::start_visit(&db, now()));
        let expanded = overview::load_expanded(&db);
        let browser_hosts = browser::hosts(&db);
        let mut app = App {
            browser_hosts,
            preloading: false,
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
            bundles: Bundles::default(),
            teasers: HashMap::new(),
            sel: None,
            article: Vec::new(),
            pictures: Pictures::new(),
            query: String::new(),
            show_hidden: false,
            list_offset: 0.0,
            list_height: 600.0,
            syncing: false,
            confirm_mark_all: false,
            status: String::new(),
            icons: HashMap::new(),
            logo: image::Handle::from_bytes(LOGO),
            sync_icons: sync_icons(),
            sync_started: Instant::now(),
            theme: style::theme(),
            settings_icon: svg::Handle::from_memory(SETTINGS_ICON),
            read_icon: svg::Handle::from_memory(READ_ICON),
            unread_icon: svg::Handle::from_memory(UNREAD_ICON),
            sliders,
            now: Instant::now(),
            dialog: None,
            rules: rules::Form::default(),
            preview: None,
            similar: Vec::new(),
            show_similar: false,
            similar_counts: HashMap::new(),
            outdated_counts: HashMap::new(),
            highlighted: HashSet::new(),
            sort,
            by_relevance: true,
            show_share: false,
            font_size: font_size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end()),
            scale: settings::clamp_scale(scale),
            period,
            expanded,
            last_visit,
        };
        app.reload_nav();
        app.reload_stories();
        app.load_relations();
        let task = if logged_in { Task::done(Message::Sync) } else { Task::none() };
        (app, task)
    }

    fn title(&self) -> String {
        let unread: u32 = self.feeds.iter().map(|(_, c)| c).sum();
        if unread > 0 { format!("RSS-Reader ({unread})") } else { "RSS-Reader".into() }
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![keyboard::listen().map(Message::Key)];
        if self.dialog == Some(Dialog::Rules) {
            // Im Eingabefeld nähme Esc sonst nur den Fokus weg.
            subs.push(event::listen_with(|e, status, _| match e {
                Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Escape), .. })
                    if status == event::Status::Captured => Some(Message::Dialog(None)),
                _ => None,
            }));
        }
        let minutes = self.cfg.sync.interval_minutes;
        if minutes > 0 && matches!(self.screen, Screen::Main) {
            subs.push(time::every(Duration::from_secs(minutes * 60)).map(|_| Message::Sync));
        }
        if self.sliders.iter().any(|s| s.is_animating(self.now)) {
            subs.push(window::frames().map(Message::Frame));
        } else if self.syncing {
            subs.push(time::every(Duration::from_millis(33)).map(Message::Frame));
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
        self.feeds = self.db.feeds_with_unread(!self.is_on(Toggle::HideOutdated)).unwrap_or_default();
        self.nav = build_nav(&self.feeds, self.is_on(Toggle::UnreadOnly), current.as_deref());
        self.load_icons();
        self.nav_idx = current
            .and_then(|k| self.nav.iter().position(|n| nav_key(n) == k))
            // Beim Start und wenn ein Eintrag wegfällt: alle Artikel.
            .or_else(|| self.nav.iter().position(|n| *n == Nav::All))
            .unwrap_or(0);
    }

    fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn in_overview(&self) -> bool {
        self.nav.get(self.nav_idx) == Some(&Nav::Overview) && !self.searching()
    }

    fn row_height(&self, s: &Story) -> f32 {
        match (self.in_overview(), self.bundles.is_member(&s.id)) {
            (true, true) => REPORT_ROW_HEIGHT,
            (true, false) => OVERVIEW_ROW_HEIGHT,
            _ => ROW_HEIGHT,
        }
    }

    /// Beginn und Ende des Überblicks. Ohne Zeitraum lieber nichts zeigen als alles.
    fn overview_range(&self) -> (i64, Option<i64>) {
        self.period.range(&self.db, self.last_visit).unwrap_or((i64::MAX, None))
    }

    fn active_sort(&self) -> Sort {
        if self.searching() && self.by_relevance { Sort::Relevance } else { self.sort }
    }

    fn filter(&self) -> StoryFilter {
        let searching = self.searching();
        let mut f = StoryFilter {
            unread_only: self.is_on(Toggle::UnreadOnly) && !searching,
            show_outdated: !self.is_on(Toggle::HideOutdated),
            show_hidden: self.show_hidden,
            query: self.query.clone(),
            sort: self.active_sort(),
            ..Default::default()
        };
        match self.nav.get(self.nav_idx) {
            Some(Nav::Overview) if !searching => {
                // Auch Gelesenes laden, sonst stimmt die Zahl der Blogs je Thema nicht.
                f.unread_only = false;
                f.sort = Sort::Newest;
                f.limit = OVERVIEW_LIMIT;
                let (since, until) = self.overview_range();
                (f.since, f.until) = (Some(since - OVERVIEW_MARGIN), until);
            }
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
            Ok(list) => self.arrange(list, selected_id.as_deref()),
            Err(e) => self.status = format!("Fehler beim Laden: {e}"),
        }
        self.sel = selected_id.and_then(|id| self.stories.iter().position(|s| s.id == id));
        if self.sel.is_none() {
            self.article.clear();
        }
    }

    /// Übernimmt eine geladene Liste: Mini-Zusammenfassungen und gebündelte Themen.
    fn arrange(&mut self, list: Vec<Story>, selected: Option<&str>) {
        for s in &list {
            if !self.teasers.contains_key(&s.id) {
                self.teasers.insert(s.id.clone(), teaser(&s.title, &s.content));
            }
        }
        if self.in_overview() {
            let (unread_only, now) = (self.is_on(Toggle::UnreadOnly), now());
            let open = |s: &Story| !s.read && s.snoozed_until.is_none_or(|t| t <= now);
            let similar = self.db.similar_ids().unwrap_or_default();
            let keep = |s: &Story| !unread_only || open(s) || selected == Some(s.id.as_str());
            let topics = digest::overview(list, &similar, self.overview_range().0, keep);
            self.stories = self.bundles.arrange(topics, selected);
            if self.expanded {
                for head in self.bundles.heads(false) {
                    self.bundles.toggle(&head, &mut self.stories);
                }
            }
            return;
        }
        // Beim Suchen und bei „Nach Blog“ zählt die Reihenfolge, nicht das Thema.
        let bundle = self.is_on(Toggle::Bundle) && !self.searching() && self.sort != Sort::Feed;
        if !bundle || self.nav.get(self.nav_idx) == Some(&Nav::Starred) {
            self.bundles.clear();
            self.stories = list;
            return;
        }
        let similar = self.db.similar_ids().unwrap_or_default();
        self.stories = self.bundles.arrange(digest::bundle(list, &similar), selected);
    }

    /// Klappt das Bündel des gewählten oder angeklickten Artikels auf oder zu.
    fn toggle_bundle(&mut self, id: &str) {
        let selected = self.selected().map(|s| s.id.clone());
        let head = self.bundles.head(id).map(String::from);
        if !self.bundles.toggle(id, &mut self.stories) {
            return;
        }
        let find = |id: &str| self.stories.iter().position(|s| s.id == id);
        let had_selection = selected.is_some();
        self.sel = selected.and_then(|id| find(&id));
        if had_selection && self.sel.is_none() && let Some(pos) = head.and_then(|h| find(&h)) {
            // Der offene Artikel ist mit zugeklappt: weiter mit dem ersten des Bündels.
            self.show_story(pos);
        }
    }

    /// Klappt im Überblick alle Berichte auf oder zu und merkt sich das.
    fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
        overview::save_expanded(&self.db, self.expanded);
        for head in self.bundles.heads(!self.expanded) {
            self.toggle_bundle(&head);
        }
    }

    /// Markiert alle Artikel zum Thema des gewählten Artikels als gelesen.
    fn mark_bundle_read(&mut self) {
        let Some(id) = self.selected().map(|s| s.id.clone()) else { return };
        let Some(head) = self.bundles.head(&id).map(String::from) else {
            self.status = "Dieser Artikel gehört zu keinem Bündel".into();
            return;
        };
        let ids = self.bundles.ids(&head);
        let mut n = 0;
        for s in self.stories.iter_mut().chain(self.bundles.hidden()).filter(|s| !s.read && ids.contains(&s.id)) {
            if self.db.set_read(&s.id, true).is_ok() {
                s.read = true;
                n += 1;
            }
        }
        self.status = format!("Thema gelesen, {n} weitere Artikel markiert");
        self.reload_nav();
        self.load_similar();
    }

    /// Wie `reload_stories`, aber der gerade offene Artikel bleibt offen, auch
    /// wenn er inzwischen als gelesen gilt (z. B. beim automatischen Sync).
    fn reload_keeping_open(&mut self) {
        let open = self.selected().cloned();
        let old_pos = self.sel;
        let article = self.article.clone();
        self.reload_stories();
        if let (None, Some(s)) = (self.sel, open) {
            let title = |id: &str| self.feed_title(id).to_lowercase();
            let member = |o: &Story| self.bundles.is_member(&o.id);
            let pos = match self.active_sort() {
                _ if self.in_overview() => old_pos,
                Sort::Relevance => old_pos,
                Sort::Newest => self.stories.iter().position(|o| !member(o) && o.published < s.published),
                Sort::Oldest => self.stories.iter().position(|o| !member(o) && o.published > s.published),
                Sort::Feed => {
                    let key = |s: &Story| (title(&s.feed_id), std::cmp::Reverse(s.published));
                    let own = key(&s);
                    self.stories.iter().position(|o| key(o) > own)
                }
            };
            let pos = pos.unwrap_or(self.stories.len()).min(self.stories.len());
            self.stories.insert(pos, s);
            self.sel = Some(pos);
            self.article = article;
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
        self.show_story(idx);
        // Lese-Ansicht nach oben, Auswahl in der Liste sichtbar halten.
        let height = self.row_height(&self.stories[idx]);
        let top: f32 = self.stories[..idx].iter().map(|s| self.row_height(s)).sum();
        let mut y = self.list_offset;
        if top < y {
            y = top;
        } else if top + height > y + self.list_height {
            y = top + height - self.list_height;
        }
        let pictures = self.load_pictures();
        Task::batch([
            pictures,
            operation::snap_to(READER_ID, RelativeOffset::START),
            operation::scroll_to(LIST_ID, AbsoluteOffset { x: 0.0, y }),
        ])
    }

    fn open_rules(&mut self) -> Task<Message> {
        self.rules = rules::Form::open(&self.db, self.selected());
        self.dialog = Some(Dialog::Rules);
        operation::focus(rules::INPUT_ID)
    }

    fn update_rules(&mut self, event: rules::Event) -> Task<Message> {
        // Nach einem Klick geht es im Feld weiter, Enter legt die Regel an.
        let refocus = matches!(event, rules::Event::Pick(_) | rules::Event::OnlyFeed(_) | rules::Event::Effect(_));
        match self.rules.update(&mut self.db, event) {
            Ok(false) => {}
            Ok(true) => {
                self.reload_nav();
                // Der offene Artikel bleibt stehen, außer die Regel gilt für ihn.
                if self.selected().is_some_and(|s| self.rules.hides(s)) {
                    self.reload_stories();
                } else {
                    self.reload_keeping_open();
                }
                self.load_relations();
            }
            Err(e) => self.status = format!("Regel nicht gespeichert: {e}"),
        }
        if refocus { operation::focus(rules::INPUT_ID) } else { Task::none() }
    }

    /// Zeigt einen Artikel aus der Liste rechts an und markiert ihn als gelesen.
    fn show_story(&mut self, idx: usize) {
        self.sel = Some(idx);
        self.show_share = false;
        let story = &mut self.stories[idx];
        self.article = article::parse(&story.content, &story.url);
        self.similar = self.db.similar(&story.id).unwrap_or_default();
        if !story.read {
            story.read = true;
            let _ = self.db.set_read(&story.id, true);
            self.reload_nav();
        }
    }

    fn load_pictures(&mut self) -> Task<Message> {
        if !self.is_on(Toggle::Pictures) {
            self.pictures.stop();
            return Task::none();
        }
        let blocks = self.preview.as_ref().map_or(&self.article, |p| &p.blocks);
        self.pictures.load(blocks).map(|(url, picture)| Message::PictureLoaded(url, picture))
    }

    /// Öffnet einen Link im Browser. Feeds sind fremde Daten, daher nur Weblinks.
    fn open_url(&mut self, url: &str) {
        if !share::is_web_link(url) {
            self.status = "Das ist kein gültiger Weblink".into();
        } else if let Err(e) = open::that_detached(url) {
            self.status = format!("Link lässt sich nicht öffnen: {e}");
        }
    }

    fn select_nav(&mut self, idx: usize) -> Task<Message> {
        let was_overview = self.in_overview();
        self.nav_idx = idx.min(self.nav.len().saturating_sub(1));
        if was_overview != self.in_overview() {
            // Im Überblick Ausgeklapptes soll nicht in anderen Listen offen stehen und umgekehrt.
            self.bundles.clear();
        }
        self.sel = None;
        // Ein eben leer gelesener Blog verschwindet erst jetzt, beim Verlassen.
        self.reload_nav();
        self.reload_stories();
        operation::snap_to(LIST_ID, RelativeOffset::START)
    }

    fn set_sort(&mut self, sort: Sort) -> Task<Message> {
        self.by_relevance = sort == Sort::Relevance;
        if sort != Sort::Relevance {
            self.sort = sort;
            let _ = self.db.set_kv(SORT_KEY, sort_key(sort));
        }
        self.reload_keeping_open();
        operation::snap_to(LIST_ID, RelativeOffset::START)
    }

    fn set_period(&mut self, period: Period) -> Task<Message> {
        self.period = period;
        period.save(&self.db);
        self.select_nav(self.nav_idx)
    }

    fn set_scale(&mut self, percent: u32) {
        self.scale = settings::clamp_scale(percent);
        let _ = self.db.set_kv(SCALE_KEY, &self.scale.to_string());
        self.status = format!("Skalierung {} %", self.scale);
    }

    fn change_font_size(&mut self, by: i32) {
        let size = self.font_size.saturating_add_signed(by);
        self.font_size = size.clamp(*FONT_SIZES.start(), *FONT_SIZES.end());
        let _ = self.db.set_kv(FONT_SIZE_KEY, &self.font_size.to_string());
    }

    fn share(&mut self, target: share::Target) -> Task<Message> {
        let Some(s) = self.selected() else { return Task::none() };
        let action = share::action(target, &decode_entities(&s.title), &s.url);
        self.show_share = false;
        match action {
            share::Action::Copy(content) => {
                self.status = "In die Zwischenablage kopiert".into();
                iced::clipboard::write(content)
            }
            share::Action::Open(url) => {
                if let Err(e) = open::that_detached(&url) {
                    self.status = format!("Teilen fehlgeschlagen: {e}");
                }
                Task::none()
            }
        }
    }

    fn start_sync(&mut self) -> Task<Message> {
        if self.syncing || !matches!(self.screen, Screen::Main) {
            return Task::none();
        }
        self.syncing = true;
        self.sync_started = Instant::now();
        self.now = self.sync_started;
        self.status = "Synchronisiere …".into();
        let cfg = self.cfg.clone();
        in_background(move || run_sync(&cfg), Message::Synced)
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
        // Überblick/Ordner/Fokus: nur die sichtbaren Artikel; Feed/Alle: alles bis jetzt.
        let n = match self.nav.get(self.nav_idx) {
            Some(Nav::Overview | Nav::Folder(_) | Nav::Focus | Nav::Starred) => {
                let ids: Vec<String> = {
                    let hidden = self.bundles.hidden().map(|s| &*s);
                    self.stories.iter().chain(hidden).filter(|s| !s.read).map(|s| s.id.clone()).collect()
                };
                ids.iter().filter(|id| self.db.set_read(id, true).is_ok()).count()
            }
            _ => self.db.mark_all_read(feed.as_deref(), now() + 1).unwrap_or(0),
        };
        self.status = format!("{n} Artikel als gelesen markiert");
        self.reload_nav();
        self.reload_stories();
    }

    fn open_link(&mut self) {
        if let Some(url) = self.selected().map(|s| s.url.clone()) {
            self.open_url(&url);
        }
    }

    fn on_key(&mut self, event: keyboard::Event) -> Task<Message> {
        let keyboard::Event::KeyPressed { modified_key, modifiers, .. } = event else {
            return Task::none();
        };
        // Cmd auf dem Mac, sonst Strg. „=“ liegt auf US-Tastaturen auf der Plus-Taste.
        if modifiers.command() && !modifiers.alt() {
            match modified_key.as_ref() {
                Key::Character("+" | "=") => self.set_scale(settings::next_scale(self.scale, true).unwrap_or(self.scale)),
                Key::Character("-") => self.set_scale(settings::next_scale(self.scale, false).unwrap_or(self.scale)),
                Key::Character("0") => self.set_scale(settings::SCALE_DEFAULT),
                _ => {}
            }
            return Task::none();
        }
        if modifiers.control() || modifiers.alt() || !matches!(self.screen, Screen::Main) {
            return Task::none();
        }
        if let Some(dialog) = self.dialog {
            let close = match modified_key.as_ref() {
                Key::Named(Named::Escape) => true,
                Key::Character("?") | Key::Named(Named::F1) => dialog == Dialog::Help,
                Key::Character(",") => dialog == Dialog::Settings,
                _ => false,
            };
            if close {
                self.dialog = None;
            }
            return Task::none();
        }
        if self.preview.is_some() {
            let scroll = |y| operation::scroll_by(PREVIEW_ID, AbsoluteOffset { x: 0.0, y });
            match modified_key.as_ref() {
                Key::Named(Named::Space | Named::Escape) => return self.close_preview(),
                Key::Named(Named::ArrowDown) => return scroll(80.0),
                Key::Named(Named::ArrowUp) => return scroll(-80.0),
                Key::Named(Named::PageDown) => return scroll(PAGE_STEP),
                Key::Named(Named::PageUp) => return scroll(-PAGE_STEP),
                Key::Character("j") | Key::Named(Named::ArrowRight) => return self.step_preview(1),
                Key::Character("k") | Key::Named(Named::ArrowLeft) => return self.step_preview(-1),
                // Diese wirken wie sonst auch auf den offenen Artikel.
                Key::Character("o" | "m" | "s" | "c" | "b" | "+" | "-") | Key::Named(Named::Enter) => {}
                _ => return Task::none(),
            }
        }
        let is_mark_all = matches!(&modified_key, Key::Character(c) if c.as_str() == "A");
        if !is_mark_all {
            self.confirm_mark_all = false;
        }
        let next = self.sel.map_or(0, |i| (i + 1).min(self.stories.len().saturating_sub(1)));
        let prev = self.sel.map_or(0, |i| i.saturating_sub(1));
        match modified_key.as_ref() {
            Key::Character("j") | Key::Named(Named::ArrowDown | Named::ArrowRight) => return self.select_story(next),
            Key::Character("k") | Key::Named(Named::ArrowUp | Named::ArrowLeft) => return self.select_story(prev),
            Key::Character("J") => return self.select_nav(self.nav_idx + 1),
            Key::Character("K") => return self.select_nav(self.nav_idx.saturating_sub(1)),
            Key::Character("o") | Key::Named(Named::Enter) => self.open_link(),
            Key::Character("m") => self.toggle_read(),
            Key::Character("M") => self.mark_bundle_read(),
            Key::Character("g") => {
                if let Some(id) = self.selected().map(|s| s.id.clone()) {
                    self.toggle_bundle(&id);
                }
            }
            Key::Character("G") if self.in_overview() => self.toggle_expanded(),
            Key::Character("s") => self.toggle_star(),
            Key::Character("z") => self.snooze(),
            Key::Character("x") => return self.open_rules(),
            Key::Character("c") => return self.share(share::Target::Link),
            Key::Character("b") => return self.flip(Toggle::Pictures),
            Key::Character("e") => self.show_similar = !self.show_similar,
            Key::Character(",") => self.dialog = Some(Dialog::Settings),
            Key::Character("+") => self.change_font_size(1),
            Key::Character("-") => self.change_font_size(-1),
            Key::Character("t") if self.in_overview() => return self.set_period(self.period.next()),
            Key::Character("t") => return self.set_sort(next_sort(self.active_sort())),
            Key::Character("A") => self.mark_all_read(),
            Key::Character("r") => return self.start_sync(),
            Key::Character("u") => return self.flip(Toggle::UnreadOnly),
            Key::Character("h") => {
                self.show_hidden = !self.show_hidden;
                self.status =
                    if self.show_hidden { "Ausgeblendete werden angezeigt" } else { "Ausgeblendete versteckt" }.into();
                self.reload_stories();
            }
            Key::Character("?") | Key::Named(Named::F1) => self.dialog = Some(Dialog::Help),
            Key::Character("/") => {
                return Task::batch([operation::focus(SEARCH_ID), operation::select_all(SEARCH_ID)]);
            }
            Key::Named(Named::Escape) if self.show_share => self.show_share = false,
            Key::Named(Named::Escape) if !self.query.is_empty() => self.clear_search(),
            Key::Named(Named::Space) => return self.open_preview(),
            Key::Named(Named::PageDown) => {
                return operation::scroll_by(READER_ID, AbsoluteOffset { x: 0.0, y: PAGE_STEP });
            }
            Key::Named(Named::PageUp) => {
                return operation::scroll_by(READER_ID, AbsoluteOffset { x: 0.0, y: -PAGE_STEP });
            }
            _ => {}
        }
        Task::none()
    }

    // ---------- Schalter und Einstellungen ----------

    fn is_on(&self, t: Toggle) -> bool {
        self.sliders[t as usize].is_on()
    }

    pub fn view_toggle(&self, t: Toggle) -> Element<'_, Message> {
        self.sliders[t as usize].view(self.now, move |e| Message::Slider(t, e))
    }

    /// Schaltet um, speichert die Stellung und wendet sie sofort an.
    fn set_toggle(&mut self, t: Toggle, on: bool) -> Task<Message> {
        self.now = Instant::now();
        self.sliders[t as usize].set(on, self.now);
        match t.key() {
            Some(key) => {
                let _ = self.db.set_kv(key, if on { "1" } else { "0" });
            }
            None => {
                self.cfg.retention.keep_starred = on;
                self.save_config();
            }
        }
        match t {
            Toggle::UnreadOnly => {
                self.status = if on { "Gelesenes ausgeblendet" } else { "Alle Artikel und Blogs" }.into();
                self.select_nav(self.nav_idx)
            }
            Toggle::Pictures => {
                self.status = if on { "Bilder an" } else { "Bilder aus" }.into();
                self.load_pictures()
            }
            Toggle::HideOutdated | Toggle::Bundle => {
                self.reload_nav();
                self.reload_keeping_open();
                Task::none()
            }
            Toggle::BrowserPreload => self.preload_browser(),
            Toggle::Similar | Toggle::KeepStarred => Task::none(),
        }
    }

    fn flip(&mut self, t: Toggle) -> Task<Message> {
        self.set_toggle(t, !self.is_on(t))
    }

    fn save_config(&mut self) {
        if let Err(e) = self.cfg.save() {
            self.status = format!("Einstellung nicht gespeichert: {e:#}");
        }
    }

    pub fn font_step(&self, by: i32) -> Option<Message> {
        FONT_SIZES.contains(&self.font_size.saturating_add_signed(by)).then_some(Message::FontSize(by))
    }

    fn clear_search(&mut self) {
        self.query.clear();
        self.by_relevance = true;
        self.reload_stories();
    }

    // ---------- Schnellvorschau ----------

    fn open_preview(&mut self) -> Task<Message> {
        let select = match self.sel {
            Some(_) => Task::none(),
            None => self.select_story(0),
        };
        let Some(story) = self.selected() else { return select };
        let saved = self.db.full_text(&story.id).ok().flatten();
        let answered = browser::host(&story.url).is_some_and(|h| self.browser_hosts.contains(&h));
        let browser = (browser::SUPPORTED && answered).then(|| self.cfg.clone());
        let (preview, load) = Preview::open(story, saved, &self.article, browser);
        self.preview = Some(preview);
        let top = operation::snap_to(PREVIEW_ID, RelativeOffset::START);
        Task::batch([select, load, top, self.load_pictures()])
    }

    /// Zeigt die Cookie-Abfrage der Seite in einem eigenen Fenster.
    fn ask_consent(&mut self) -> Task<Message> {
        let Some(story) = self.selected().cloned() else { return Task::none() };
        let Some(preview) = self.preview.take_if(|p| p.story_id == story.id) else { return Task::none() };
        let (preview, load) = preview.ask(self.cfg.clone(), &story);
        self.preview = Some(preview);
        load
    }

    /// Lädt neue Artikel der freigegebenen Seiten, wenn das eingeschaltet ist.
    fn preload_browser(&mut self) -> Task<Message> {
        let wanted = browser::SUPPORTED && self.is_on(Toggle::BrowserPreload) && !self.browser_hosts.is_empty();
        if !wanted || self.preloading {
            return Task::none();
        }
        self.preloading = true;
        let cfg = self.cfg.clone();
        in_background(move || browser::preload(&cfg), Message::BrowserPreloaded)
    }

    fn close_preview(&mut self) -> Task<Message> {
        self.preview = None;
        self.load_pictures()
    }

    /// Nächster oder vorheriger Artikel, ohne die Vorschau zu schließen.
    fn step_preview(&mut self, by: isize) -> Task<Message> {
        let Some(idx) = self.sel.and_then(|i| i.checked_add_signed(by)).filter(|i| *i < self.stories.len()) else {
            return Task::none();
        };
        self.preview = None;
        let select = self.select_story(idx);
        Task::batch([select, self.open_preview()])
    }

    fn preview_loaded(&mut self, id: &str, result: Result<Loaded, String>) -> Task<Message> {
        self.browser_hosts = browser::hosts(&self.db);
        // Nur Vollständiges speichern, alles andere beim nächsten Mal neu versuchen.
        if let Ok(Loaded { html, note: None }) = &result {
            let _ = self.db.set_full_text(id, html);
        }
        let Some(story) = self.selected().filter(|s| s.id == id).cloned() else { return Task::none() };
        let Some(preview) = self.preview.as_mut().filter(|p| p.story_id == id && matches!(p.state, State::Loading | State::Asking)) else {
            return Task::none();
        };
        preview.loaded(&story, result);
        self.load_pictures()
    }

    /// Datum, Autor und Schlagwörter.
    pub fn story_meta(&self, s: &Story) -> String {
        let mut meta = vec![fmt_date(s.published)];
        match self.outdated_counts.get(&s.id) {
            Some(1) => meta.push("aktualisierte Fassung".into()),
            Some(n) => meta.push(format!("aktualisierte Fassung, ersetzt {n} frühere")),
            None => {}
        }
        if !s.author.is_empty() {
            meta.push(s.author.clone());
        }
        if !s.tags.is_empty() {
            meta.push(s.tags.join(", "));
        }
        meta.join(" · ")
    }

    // ---------- Doppelte und ähnliche Artikel ----------

    fn load_relations(&mut self) {
        self.similar_counts = self.db.similar_counts().unwrap_or_default();
        self.outdated_counts = self.db.outdated_counts().unwrap_or_default();
        self.highlighted = self.db.highlighted().unwrap_or_default();
        self.load_similar();
    }

    fn load_similar(&mut self) {
        self.similar = self.selected().and_then(|s| self.db.similar(&s.id).ok()).unwrap_or_default();
    }

    /// Öffnet einen Artikel, der nicht in der Liste stehen muss.
    fn open_similar(&mut self, idx: usize) -> Task<Message> {
        let Some(story) = self.similar.get(idx).cloned() else { return Task::none() };
        if self.bundles.is_member(&story.id) && !self.stories.iter().any(|s| s.id == story.id) {
            self.toggle_bundle(&story.id);
        }
        let pos = self.stories.iter().position(|s| s.id == story.id).unwrap_or_else(|| {
            let pos = self.sel.map_or(0, |i| i + 1).min(self.stories.len());
            self.stories.insert(pos, story);
            pos
        });
        self.select_story(pos)
    }

    fn mark_similar_read(&mut self) {
        let mut n = 0;
        for s in self.similar.iter_mut().filter(|s| !s.read) {
            if self.db.set_read(&s.id, true).is_ok() {
                s.read = true;
                n += 1;
            }
        }
        let read: Vec<&str> = self.similar.iter().filter(|s| s.read).map(|s| s.id.as_str()).collect();
        self.stories.iter_mut().chain(self.bundles.hidden()).filter(|s| read.contains(&s.id.as_str())).for_each(|s| s.read = true);
        self.status = format!("{n} ähnliche Artikel als gelesen markiert");
        self.reload_nav();
    }

    fn view_similar(&self) -> Element<'_, Message> {
        let items = self.similar.iter().enumerate().map(|(i, s)| {
            let color = if s.read { style::DIM } else { style::TEXT };
            let title = text(decode_entities(&s.title)).size(13).color(color).wrapping(text::Wrapping::None);
            let feed = text(self.feed_title(&s.feed_id)).size(12).color(style::DIM).wrapping(text::Wrapping::None);
            let line = row![
                container(Space::new().width(8).height(8)).style(style::dot(!s.read)),
                self.icon(&s.feed_id),
                container(title).width(Fill).clip(true),
                container(feed).max_width(150).clip(true),
            ]
            .spacing(9)
            .align_y(iced::Alignment::Center);
            button(line).width(Fill).padding([6, 8]).style(style::list_row(false)).on_press(Message::OpenSimilar(i)).into()
        });
        let unread = self.similar.iter().any(|s| !s.read);
        let head = row![
            text("Zum selben Thema").size(13).font(BOLD).width(Fill),
            tool("Alle als gelesen", false, unread.then_some(Message::MarkSimilarRead)),
        ]
        .padding(iced::padding::left(8))
        .align_y(iced::Alignment::Center);
        container(column![head, column(items)].spacing(4)).padding(8).style(style::keycap).into()
    }

    /// Fenster über der Oberfläche, Klick daneben oder Esc schließt es.
    fn view_dialog(&self, dialog: Dialog) -> Element<'_, Message> {
        let (title, content): (_, Element<'_, Message>) = match dialog {
            Dialog::Help => {
                let list = container(shortcut_list()).padding(iced::padding::right(16));
                ("Tastenkürzel", scrollable(list).direction(slim()).style(style::scroll).into())
            }
            Dialog::Settings => ("Einstellungen", settings::view(self)),
            Dialog::Rules => ("Regeln für Wörter", rules::view(self, &self.rules)),
        };
        let close = Message::Dialog(None);
        let head = row![
            text(title).size(20).font(BOLD).width(Fill),
            button(text("Schließen (Esc)").size(12)).padding([6, 12]).style(style::soft).on_press(close.clone()),
        ]
        .align_y(iced::Alignment::Center);
        let card = container(column![head, content].spacing(18)).padding(24).max_width(560).style(style::dialog);
        // Klicks im Fenster selbst schließen es nicht.
        opaque(mouse_area(container(opaque(card)).center(Fill).padding(30).style(style::backdrop)).on_press(close))
    }

    // ---------- Update ----------

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Key(e) => return self.on_key(e),
            Message::NavSelect(i) => return self.select_nav(i),
            Message::StorySelect(i) => return self.select_story(i),
            Message::Query(q) => {
                self.query = q;
                self.by_relevance |= !self.searching();
                self.sel = None;
                self.reload_stories();
            }
            Message::ClearSearch => {
                self.clear_search();
                return operation::focus(SEARCH_ID);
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
                self.teasers.clear();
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
                self.load_relations();
                return self.preload_browser();
            }
            Message::SetToggle(t, on) => return self.set_toggle(t, on),
            Message::SetNumber(n, up) => {
                n.step(&mut self.cfg, up);
                self.save_config();
            }
            Message::Slider(t, e) => {
                self.now = Instant::now();
                if let Some(on) = self.sliders[t as usize].update(e, self.now) {
                    return self.set_toggle(t, on);
                }
            }
            Message::Frame(at) => self.now = at,
            Message::Dialog(Some(Dialog::Rules)) => return self.open_rules(),
            Message::Dialog(d) => self.dialog = d,
            Message::Rules(e) => return self.update_rules(e),
            Message::OpenPreview => return self.open_preview(),
            Message::ClosePreview => return self.close_preview(),
            Message::AskConsent => return self.ask_consent(),
            Message::BrowserPreloaded(result) => {
                self.preloading = false;
                match result {
                    Ok(0) => {}
                    Ok(n) => self.status = format!("{n} Artikel vorab geladen"),
                    Err(e) => self.status = format!("Vorabladen fehlgeschlagen: {e}"),
                }
            }
            Message::ClearBrowser => {
                let cfg = self.cfg.clone();
                return in_background(move || browser::clear(&cfg), Message::BrowserCleared);
            }
            Message::BrowserCleared(result) => {
                self.browser_hosts = browser::hosts(&self.db);
                self.status = result.map_or_else(|e| format!("Cookies nicht gelöscht: {e}"), |_| "Cookies gelöscht".into());
            }
            Message::PreviewLoaded(id, result) => return self.preview_loaded(&id, result),
            Message::ToggleBundle(id) => self.toggle_bundle(&id),
            Message::ToggleSimilar => self.show_similar = !self.show_similar,
            Message::OpenSimilar(i) => return self.open_similar(i),
            Message::MarkSimilarRead => self.mark_similar_read(),
            Message::SetSort(s) => return self.set_sort(s),
            Message::SetPeriod(p) => return self.set_period(p),
            Message::ToggleExpanded => self.toggle_expanded(),
            Message::ToggleRead => self.toggle_read(),
            Message::ToggleStar => self.toggle_star(),
            Message::Snooze => self.snooze(),
            Message::ToggleShare => self.show_share = !self.show_share,
            Message::Share(t) => return self.share(t),
            Message::FontSize(by) => self.change_font_size(by),
            Message::Scale(percent) => self.set_scale(percent),
            Message::PictureLoaded(url, picture) => self.pictures.insert(url, picture),
            Message::OpenUrl(url) => self.open_url(&url),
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
        // Suche und Listen teilen sich die linke Seite, der Artikel nutzt die volle Höhe.
        let lists = row![
            container(self.view_nav()).padding(8).width(NAV_WIDTH).height(Fill).style(style::panel),
            container(self.view_list()).padding(8).width(LIST_WIDTH).height(Fill).style(style::panel),
        ]
        .spacing(GAP)
        .height(Fill);
        let search = row![self.view_search(), self.view_sync_button()].spacing(GAP).align_y(iced::Alignment::Center);
        let body = row![
            column![search, lists].spacing(GAP).width(NAV_WIDTH + LIST_WIDTH + GAP),
            container(self.view_reader()).padding(8).width(Fill).height(Fill).style(style::panel),
        ]
        .spacing(GAP)
        .height(Fill);

        let main = column![body, self.view_footer()].spacing(GAP).padding(GAP);
        if let (Some(p), Some(s)) = (&self.preview, self.selected()) {
            return stack![main, preview::view(self, p, s)].into();
        }
        match self.dialog {
            Some(d) => stack![main, self.view_dialog(d)].into(),
            None => main.into(),
        }
    }

    /// Suchfeld, mit Text darin samt x zum Leeren.
    fn view_search(&self) -> Element<'_, Message> {
        let input = text_input("Artikel durchsuchen …", &self.query)
            .id(SEARCH_ID)
            .on_input(Message::Query)
            .on_submit(Message::QuerySubmit)
            // Rechts bleibt Platz für das x.
            .padding(iced::Padding { top: 9.0, right: 40.0, bottom: 9.0, left: 14.0 })
            .size(14)
            .style(style::input)
            .width(Fill);
        if self.query.is_empty() {
            return input.into();
        }
        let clear = button(text("×").size(20).line_height(1.0))
            .padding([3, 9])
            .style(style::clear)
            .on_press(Message::ClearSearch);
        let clear = tooltip(clear, hint("Suche leeren"), tooltip::Position::Bottom).gap(6);
        stack![input, container(clear).align_right(Fill).center_y(Fill).padding(iced::padding::right(5))].into()
    }

    /// Runder Pfeil, der sich während der Synchronisierung dreht.
    fn view_sync_button(&self) -> Element<'_, Message> {
        let frame = if self.syncing {
            let turns = self.now.duration_since(self.sync_started).as_secs_f32() / SYNC_TURN.as_secs_f32();
            (turns * SYNC_FRAMES as f32) as usize % SYNC_FRAMES
        } else {
            0
        };
        let icon = svg(self.sync_icons[frame].clone())
            .width(20)
            .height(20)
            .style(|_, _| svg::Style { color: Some(style::ACCENT) });
        let button = button(icon)
            .padding(8)
            .on_press_maybe((!self.syncing).then_some(Message::Sync))
            .style(style::soft);
        let label = if self.syncing { "Synchronisiere …" } else { "Synchronisieren (r)" };
        tooltip(button, hint(label), tooltip::Position::Left).gap(6).into()
    }

    /// Untere Zeile: Schieberegler, Statusmeldung, Tastenkürzel.
    fn view_footer(&self) -> Element<'_, Message> {
        let label = mouse_area(text("Gelesenes ausblenden").size(12).wrapping(text::Wrapping::None))
            .on_press(Message::SetToggle(Toggle::UnreadOnly, !self.is_on(Toggle::UnreadOnly)))
            .interaction(iced::mouse::Interaction::Pointer);
        let mut status = self.status.clone();
        if self.show_hidden {
            status.push_str(if status.is_empty() { "" } else { " · " });
            status.push_str("inkl. ausgeblendete");
        }
        let status = text(status).size(12).color(style::DIM).wrapping(text::Wrapping::None);
        let help = button(text("Tastenkürzel").size(12))
            .padding([3, 9])
            .style(style::soft)
            .on_press(Message::Dialog(Some(Dialog::Help)));
        let gear = svg(self.settings_icon.clone())
            .width(16)
            .height(16)
            .style(|_, _| svg::Style { color: Some(style::ACCENT) });
        let gear = button(gear).padding([3, 5]).style(style::soft).on_press(Message::Dialog(Some(Dialog::Settings)));
        let gear = tooltip(gear, hint("Einstellungen (,)"), tooltip::Position::Top).gap(6);
        row![
            self.view_toggle(Toggle::UnreadOnly),
            label,
            container(status).width(Fill).padding([0, 14]).clip(true),
            help,
            gear,
        ]
        .spacing(8)
        .padding([0, 4])
        .align_y(iced::Alignment::Center)
        .into()
    }

    fn view_nav(&self) -> Element<'_, Message> {
        let items = self.nav.iter().enumerate().map(|(i, n)| {
            let sum = |folder: Option<&String>| {
                self.feeds.iter().filter(|(f, _)| folder.is_none_or(|n| *n == f.folder)).map(|(_, c)| c).sum::<u32>()
            };
            let (label, count, indent, bold) = match n {
                Nav::Overview => ("Überblick", 0, 0.0, true),
                Nav::All => ("Alle Artikel", sum(None), 0.0, true),
                Nav::Focus => ("Fokus", 0, 0.0, true),
                Nav::Starred => ("Gemerkt", 0, 0.0, true),
                Nav::Folder(f) => (f.as_str(), sum(Some(f)), 0.0, true),
                Nav::Feed(f, c) => (f.title.as_str(), *c, if f.folder.is_empty() { 0.0 } else { 12.0 }, false),
            };
            let label = text(label).size(14).wrapping(text::Wrapping::None).font(if bold { BOLD } else { FONT });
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
            _ if self.searching() => {
                let more = if self.stories.len() >= DEFAULT_LIMIT as usize { "+" } else { "" };
                format!("{}{more} Treffer", self.stories.len())
            }
            Some(Nav::Overview) => "Überblick".into(),
            Some(Nav::Focus) => "Fokus".into(),
            Some(Nav::Starred) => "Gemerkt".into(),
            Some(Nav::Folder(f)) => f.clone(),
            Some(Nav::Feed(f, _)) => f.title.clone(),
            _ => "Alle Artikel".into(),
        };
        let head = self.view_list_head(title);

        if self.stories.is_empty() {
            let msg = if !self.query.is_empty() {
                "Keine Treffer"
            } else if self.in_overview() && self.is_on(Toggle::UnreadOnly) {
                "Keine ungelesenen Themen in diesem Zeitraum"
            } else if self.in_overview() {
                "Kein Thema, über das mehrere Blogs berichten"
            } else if self.is_on(Toggle::UnreadOnly) {
                "Alles gelesen"
            } else {
                "Keine Artikel in dieser Ansicht"
            };
            return column![head, container(text(msg).size(14).color(style::DIM)).center(Fill)].into();
        }
        let now = now();
        let items = self.stories.iter().enumerate().map(|(i, s)| {
            if self.in_overview() && self.bundles.is_member(&s.id) { self.view_report(i, s) } else { self.view_row(i, s, now) }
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
        let source = row![self.icon(&s.feed_id), text(self.feed_title(&s.feed_id)).size(13).color(style::ACCENT)]
            .spacing(8)
            .align_y(iced::Alignment::Center);
        let content = column![
            source,
            button(text(decode_entities(&s.title)).size(26).font(BOLD).line_height(1.25))
                .padding(0)
                .style(style::title_link)
                .on_press(Message::OpenLink),
            text(self.story_meta(s)).size(12).color(style::DIM),
            Space::new().height(4),
            article_view::view(&self.article, self.font_size as f32, self.is_on(Toggle::Pictures).then_some(&self.pictures)),
        ]
        .spacing(12)
        .max_width(760);
        let article = slim_scroll(container(content).center_x(Fill).padding([20, 28])).id(READER_ID);
        column![self.view_reader_tools(s), article].spacing(8).into()
    }

    /// Leiste über dem Artikel; „Teilen“ klappt eine zweite Zeile auf.
    fn view_reader_tools(&self, s: &Story) -> Element<'_, Message> {
        let main = row![
            tool(if s.starred { "★ Gemerkt" } else { "☆ Merken" }, s.starred, Some(Message::ToggleStar)),
            tool("Aufschieben", false, Some(Message::Snooze)),
            tool("Regeln", false, Some(Message::Dialog(Some(Dialog::Rules)))),
            tool("Vorschau", false, Some(Message::OpenPreview)),
            tool("Teilen", self.show_share, Some(Message::ToggleShare)),
            tool("A−", false, self.font_step(-1)),
            tool("A+", false, self.font_step(1)),
        ]
        .spacing(6);
        let similar = !self.similar.is_empty() && self.is_on(Toggle::Similar);
        let main = if similar {
            let label = format!("≈ Ähnliche ({})", self.similar.len());
            main.push(tool(&label, self.show_similar, Some(Message::ToggleSimilar)))
        } else {
            main
        };
        let mut tools = column![main.wrap()].spacing(6).padding([4, 6]);
        if self.show_share {
            let targets = share::TARGETS.iter().map(|(t, label)| tool(label, false, Some(Message::Share(*t))));
            tools = tools.push(row(targets).spacing(6).wrap());
        }
        if similar && self.show_similar {
            tools = tools.push(self.view_similar());
        }
        tools.into()
    }

    /// Weiterer Bericht im Überblick: nur Blog und Überschrift, klein und grau. Die Überschrift steht
    /// genau unter der des Themas, so lassen sie sich vergleichen.
    fn view_report<'a>(&'a self, i: usize, s: &'a Story) -> Element<'a, Message> {
        let color = match (Some(i) == self.sel, s.read) {
            _ if self.highlighted.contains(&s.id) => style::GOLD.scale_alpha(if s.read { 0.75 } else { 1.0 }),
            (true, _) => style::TEXT,
            (_, true) => style::DIM.scale_alpha(0.7),
            _ => style::DIM,
        };
        let small = |t: String, size: f32| text(t).size(size).color(color).wrapping(text::Wrapping::None);
        let dot = container(Space::new().width(5).height(5)).style(style::dot(!s.read));
        let blog = container(small(short_name(&self.feed_title(&s.feed_id)), 10.0)).center_x(BLOG_WIDTH).clip(true);
        let marker = if s.starred { "★ " } else { "" };
        let title = small(format!("{marker}{}", decode_entities(&s.title)), 12.0);
        let content = row![container(dot).center_x(8), blog, container(title).width(Fill).clip(true)]
            .spacing(8)
            .height(Fill)
            .align_y(iced::Alignment::Center);
        button(content)
            .width(Fill)
            .height(REPORT_ROW_HEIGHT)
            .padding(iced::Padding { top: 0.0, right: 8.0, bottom: 0.0, left: 6.0 })
            .style(style::list_row(Some(i) == self.sel))
            .on_press(Message::StorySelect(i))
            .into()
    }

    /// Eine Zeile der Liste: Blog, Titel mit Mini-Zusammenfassung, Alter und Marken.
    fn view_row<'a>(&'a self, i: usize, s: &'a Story, now: i64) -> Element<'a, Message> {
        let marker = match (s.starred, s.score) {
            (true, _) => "★ ",
            (_, 1) => "▲ ",
            (_, -1) => "▼ ",
            _ => "",
        };
        // Zugeklappt zeigt der erste Artikel an, dass darunter etwas Hervorgehobenes steckt.
        let gold = std::iter::once(s).chain(self.bundles.folded(&s.id)).any(|s| self.highlighted.contains(&s.id));
        let small = |t: String| text(t).size(12).color(style::DIM).wrapping(text::Wrapping::None);
        let title = text(format!("{marker}{}", decode_entities(&s.title)))
            .size(14)
            .wrapping(text::Wrapping::None)
            .color(match (gold, s.read) {
                (true, false) => style::GOLD,
                (true, true) => style::GOLD.scale_alpha(0.75),
                (false, true) => style::DIM,
                (false, false) => style::TEXT,
            })
            .font(if s.read { FONT } else { BOLD });
        let bundle = self.bundles.info(&s.id);
        let mut digest = row![].spacing(8);
        if let Some((topic, _)) = bundle.filter(|(topic, _)| !topic.is_empty()) {
            digest = digest.push(small(topic.into()).color(style::ACCENT));
        }
        digest = digest.push(small(self.teasers.get(&s.id).cloned().unwrap_or_default()));

        let mut lines = column![title, digest].spacing(4).width(Fill).clip(true);
        let feeds = self.bundles.feeds(&s.id);
        if self.in_overview() && !feeds.is_empty() {
            let names: Vec<String> = feeds.iter().map(|f| short_name(&self.feed_title(f))).collect();
            lines = lines.push(small(format!("{} Blogs: {}", feeds.len(), names.join(", "))));
        }

        let dot = container(Space::new().width(8).height(8)).style(style::dot(!s.read));
        let blog = text(short_name(&self.feed_title(&s.feed_id))).size(10).color(style::DIM).wrapping(text::Wrapping::None);
        let blog = column![self.icon(&s.feed_id), blog].spacing(5).width(BLOG_WIDTH).align_x(iced::Alignment::Center).clip(true);

        let mut side = column![text(fmt_age(now - s.published, s.published)).size(11).color(style::DIM)]
            .spacing(4)
            .align_x(iced::Alignment::End);
        if let Some((_, n)) = bundle {
            let label = format!("{}{n}", if self.bundles.is_open(&s.id) { "−" } else { "+" });
            let more = button(text(label).size(11).wrapping(text::Wrapping::None))
                .padding([1, 7])
                .style(style::tool(false))
                .on_press(Message::ToggleBundle(s.id.clone()));
            side = side.push(more);
        } else if self.outdated_counts.contains_key(&s.id) {
            side = side.push(badge("Update".into()));
        } else if !self.bundles.is_member(&s.id)
            && let Some(n) = self.similar_counts.get(&s.id).filter(|_| self.is_on(Toggle::Similar))
        {
            side = side.push(badge(format!("≈ {n}")));
        }
        // Im Überblick mehr Abstand nach oben, damit die Berichte darunter zu ihrem Thema gehören.
        let top = if self.in_overview() { 14.0 } else { 6.0 };
        let indent = if self.bundles.is_member(&s.id) { 18.0 } else { 0.0 };
        let content = row![dot, blog, lines, side]
            .spacing(8)
            .align_y(iced::Alignment::Center);
        button(content)
            .width(Fill)
            .height(self.row_height(s))
            .padding(iced::Padding { top, right: 8.0, bottom: 0.0, left: 6.0 + indent })
            .style(style::list_row(Some(i) == self.sel))
            .on_press(Message::StorySelect(i))
            .into()
    }

    /// Titel der Ansicht, Sortierung (im Überblick der Zeitraum) und Gelesen-Schalter in einer Zeile.
    fn view_list_head(&self, title: String) -> Element<'_, Message> {
        let title = text(title).size(15).font(BOLD).wrapping(text::Wrapping::None);
        let active = self.active_sort();
        let sorts = SORTS.iter().filter(|(s, _)| *s != Sort::Relevance || self.searching());
        let sorts = if self.in_overview() {
            row(Period::ALL.map(|p| {
                let button = tool(p.label(), p == self.period, Some(Message::SetPeriod(p)));
                match p {
                    Period::SinceLast => tooltip(button, hint("Seit dem vorigen Programmstart"), tooltip::Position::Bottom).gap(6).into(),
                    _ => button,
                }
            }))
        } else {
            row(sorts.map(|(s, label)| tool(label, *s == active, Some(Message::SetSort(*s)))))
        };
        let sorts = sorts.spacing(4);

        let selected = self.selected();
        // Der Haken macht gelesen, der Punkt wieder ungelesen – wie der Punkt in der Liste.
        let (icon, label) = if selected.is_some_and(|s| s.read) {
            (&self.unread_icon, "Als ungelesen markieren (m)")
        } else {
            (&self.read_icon, "Als gelesen markieren (m)")
        };
        let color = if selected.is_some() { style::ACCENT } else { style::DIM.scale_alpha(0.5) };
        let icon = svg(icon.clone()).width(17).height(17).style(move |_, _| svg::Style { color: Some(color) });
        let toggle = button(icon)
            .padding([5, 6])
            .style(style::tool(false))
            .on_press_maybe(selected.map(|_| Message::ToggleRead));
        let toggle = tooltip(toggle, hint(label), tooltip::Position::Bottom).gap(6);

        let mut head = row![title].spacing(10).align_y(iced::Alignment::Center);
        if self.in_overview() {
            let hint = hint(if self.expanded { "Berichte zuklappen (G)" } else { "Alle Berichte ausklappen (G)" });
            let label = if self.expanded { "− Berichte" } else { "+ Berichte" };
            let button = tool(label, self.expanded, Some(Message::ToggleExpanded));
            head = head.push(tooltip(button, hint, tooltip::Position::Bottom).gap(6));
        }
        row![container(head).width(Fill).clip(true), sorts, toggle]
            .spacing(6)
            .padding(iced::Padding { top: 2.0, right: 6.0, bottom: 2.0, left: 12.0 })
            .align_y(iced::Alignment::Center)
            .into()
    }

    fn feed_title(&self, id: &str) -> String {
        self.feeds
            .iter()
            .find(|(f, _)| f.id == id)
            .map(|(f, _)| f.title.clone())
            .unwrap_or_default()
    }
}

/// Schrift der Oberfläche. Auf dem Mac findet iced zur Standardschrift keinen fetten Schnitt und nähme
/// dafür die Programmierschrift Menlo. Helvetica Neue ist dort immer da, auch fett und kursiv.
const FONT: Font = if cfg!(target_os = "macos") { Font::with_name("Helvetica Neue") } else { Font::DEFAULT };
const BOLD: Font = Font { weight: font::Weight::Bold, ..FONT };

/// Das Sync-Icon in allen Drehstellungen, gegen den Uhrzeigersinn.
fn sync_icons() -> Vec<svg::Handle> {
    let frame = |i: usize| {
        let angle = 360.0 * i as f32 / SYNC_FRAMES as f32;
        let svg = SYNC_ICON
            .replacen("<path", &format!("<g transform=\"rotate(-{angle} 12 12)\"><path"), 1)
            .replace("</svg>", "</g></svg>");
        svg::Handle::from_memory(svg.into_bytes())
    };
    (0..SYNC_FRAMES).map(frame).collect()
}

fn slim() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(6).scroller_width(6))
}

/// Beschriftung, die beim Darüberfahren erscheint.
fn hint(label: &str) -> Element<'_, Message> {
    container(text(label).size(12)).padding([5, 9]).style(style::keycap).into()
}

/// Kleine Marke rechts in einer Artikelzeile.
fn badge<'a>(label: String) -> Element<'a, Message> {
    container(text(label).size(11).color(style::ACCENT).wrapping(text::Wrapping::None))
        .padding([2, 7])
        .style(style::badge)
        .into()
}

fn keycap_button(label: &str, on_press: Option<Message>) -> Element<'_, Message> {
    button(text(label).size(14)).padding([3, 10]).style(style::tool(false)).on_press_maybe(on_press).into()
}

/// Senkrechter Scrollbereich mit schmalem Balken.
fn slim_scroll<'a>(content: impl Into<Element<'a, Message>>) -> scrollable::Scrollable<'a, Message> {
    scrollable(content)
        .direction(slim())
        .style(style::scroll)
        .width(Fill)
        .height(Fill)
}

/// Kleiner Knopf in den Leisten über Liste und Artikel.
fn tool<'a>(label: &str, active: bool, on_press: Option<Message>) -> Element<'a, Message> {
    button(text(label.to_string()).size(12).wrapping(text::Wrapping::None))
        .padding([5, 9])
        .style(style::tool(active))
        .on_press_maybe(on_press)
        .into()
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
    let mut nav = vec![Nav::Overview, Nav::Focus, Nav::Starred, Nav::All];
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

const SORTS: &[(Sort, &str)] =
    &[(Sort::Relevance, "Relevanz"), (Sort::Newest, "Neueste"), (Sort::Oldest, "Älteste"), (Sort::Feed, "Nach Blog")];

fn next_sort(s: Sort) -> Sort {
    match s {
        Sort::Newest => Sort::Oldest,
        Sort::Oldest => Sort::Feed,
        Sort::Feed | Sort::Relevance => Sort::Newest,
    }
}

fn sort_key(s: Sort) -> &'static str {
    match s {
        Sort::Relevance | Sort::Newest => "newest",
        Sort::Oldest => "oldest",
        Sort::Feed => "feed",
    }
}

fn sort_from_key(key: &str) -> Sort {
    match key {
        "oldest" => Sort::Oldest,
        "feed" => Sort::Feed,
        _ => Sort::Newest,
    }
}

fn nav_key(n: &Nav) -> String {
    match n {
        Nav::Overview => "overview".into(),
        Nav::All => "all".into(),
        Nav::Focus => "focus".into(),
        Nav::Starred => "starred".into(),
        Nav::Folder(f) => format!("folder:{f}"),
        Nav::Feed(f, _) => format!("feed:{}", f.id),
    }
}

/// Führt eine blockierende Anmeldung im Hintergrund aus.
fn login_task(f: impl FnOnce() -> anyhow::Result<String> + Send + 'static) -> Task<Message> {
    in_background(move || f().map_err(|e| format!("{e:#}")), Message::LoggedIn)
}

/// Führt Blockierendes in einem eigenen Thread aus.
fn in_background<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
    done: impl Fn(Result<T, String>) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(async move { tokio::task::spawn_blocking(f).await.unwrap_or_else(|e| Err(e.to_string())) }, done)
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
/// Alter für die Liste: „12 Min“, „5 Std“, danach das Datum ohne Jahr.
fn fmt_age(seconds: i64, published: i64) -> String {
    match seconds {
        s if s < 3600 => format!("{} Min", (s / 60).max(0)),
        s if s < 86_400 => format!("{} Std", s / 3600),
        _ => fmt_date(published)[..6].into(),
    }
}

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
        let keys = |hide, cur| build_nav(&feeds, hide, cur).iter().skip(4).map(nav_key).collect::<Vec<_>>();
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
