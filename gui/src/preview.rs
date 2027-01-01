//! Schnellvorschau: lädt den kompletten Artikel von der Webseite und zeigt ihn
//! in einem Fenster über der Oberfläche.

use crate::{article_view, browser, slim_scroll, style, tool, App, Message, Toggle, BOLD};
use iced::widget::{button, column, container, mouse_area, opaque, row, text, Space};
use iced::{task, Alignment, Element, Fill, Task};
use reader_core::article::Block;
use reader_core::fulltext::{self, Known};
use reader_core::text::decode_entities;
use reader_core::{Config, Story};
use reader_home::page::{self, Loaded, Reach, CONSENT};
use std::time::Duration;

pub const PREVIEW_ID: &str = "preview";
/// Kurze Pause vor dem Laden, damit schnelles Weiterblättern nichts anfordert.
const DELAY: Duration = Duration::from_millis(250);

pub struct Preview {
    pub story_id: String,
    pub blocks: Vec<Block>,
    pub state: State,
    /// Bricht das Laden ab, sobald die Vorschau schließt oder wechselt.
    _running: Option<task::Handle>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Loading,
    /// Im Browserfenster steht die Abfrage der Seite und wartet auf eine Antwort.
    Asking,
    Full,
    /// Nur ein Teil oder der Anriss, mit Begründung.
    Partial(String),
}

impl Preview {
    /// Zeigt sofort den gespeicherten Volltext oder den Anriss und lädt den Rest nach.
    /// Mit `browser` lädt das Browserfenster, weil die Seite eine Abfrage davorstellt.
    pub fn open(story: &Story, saved: Option<String>, teaser: &[Block], browser: Option<Config>) -> (Self, Task<Message>) {
        let mut preview =
            Self { story_id: story.id.clone(), blocks: teaser.to_vec(), state: State::Full, _running: None };
        if let Some(html) = saved {
            preview.blocks = fulltext::blocks(&html, &story.url, &decode_entities(&story.title));
            return (preview, Task::none());
        }
        if !crate::share::is_web_link(&story.url) {
            preview.state = State::Partial("Der Artikel hat keinen gültigen Weblink.".into());
            return (preview, Task::none());
        }
        if let Some(cfg) = browser {
            return preview.with_browser(cfg, story, false);
        }
        let (id, url) = (story.id.clone(), story.url.clone());
        let known = Known { title: decode_entities(&story.title).to_string(), teaser: story.content.clone() };
        let load = async move {
            tokio::time::sleep(DELAY).await;
            page::load(url, known, Reach::Anywhere).await
        };
        let (task, handle) =
            Task::perform(load, move |r| Message::PreviewLoaded(id.clone(), r)).abortable();
        preview.state = State::Loading;
        preview._running = Some(handle.abort_on_drop());
        (preview, task)
    }

    /// Öffnet das Browserfenster, damit sich die Abfrage der Seite beantworten lässt.
    pub fn ask(self, cfg: Config, story: &Story) -> (Self, Task<Message>) {
        self.with_browser(cfg, story, true)
    }

    fn with_browser(mut self, cfg: Config, story: &Story, ask: bool) -> (Self, Task<Message>) {
        let (id, story) = (story.id.clone(), story.clone());
        let load = async move {
            tokio::time::sleep(DELAY).await;
            tokio::task::spawn_blocking(move || browser::fetch(&cfg, &story, ask)).await.unwrap_or_else(|e| Err(e.to_string()))
        };
        let (task, handle) = Task::perform(load, move |r| Message::PreviewLoaded(id.clone(), r)).abortable();
        self.state = if ask { State::Asking } else { State::Loading };
        self._running = Some(handle.abort_on_drop());
        (self, task)
    }

    pub fn loaded(&mut self, story: &Story, result: Result<Loaded, String>) {
        self.state = match result {
            Ok(page) => {
                let blocks = fulltext::blocks(&page.html, &story.url, &decode_entities(&story.title));
                self.blocks = blocks;
                page.note.map_or(State::Full, State::Partial)
            }
            Err(e) => State::Partial(e),
        };
    }
}

pub fn view<'a>(app: &'a App, preview: &'a Preview, story: &'a Story) -> Element<'a, Message> {
    let close = Message::ClosePreview;
    let head = row![
        app.icon(&story.feed_id),
        text(app.feed_title(&story.feed_id)).size(13).color(style::ACCENT).width(Fill),
        tool("Im Browser", false, Some(Message::OpenLink)),
        tool("Schließen", false, Some(close.clone())),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let mut content = column![
        button(text(decode_entities(&story.title)).size(28).font(BOLD).line_height(1.25))
            .padding(0)
            .style(style::title_link)
            .on_press(Message::OpenLink),
        text(app.story_meta(story)).size(12).color(style::DIM),
    ]
    .spacing(12)
    .max_width(760);
    let note = match &preview.state {
        State::Loading => Some("Kompletter Artikel wird geladen …"),
        State::Asking => Some("Die Seite fragt im neuen Fenster nach Cookies. Deine Antwort dort entscheidet, danach lädt der Artikel hier."),
        State::Partial(note) => Some(note.as_str()),
        State::Full => None,
    };
    if let Some(note) = note {
        let ask = (browser::SUPPORTED && note == CONSENT).then(|| tool("Abfrage öffnen", false, Some(Message::AskConsent)));
        let line = row![text(note).size(13).width(Fill)].push(ask).spacing(12).align_y(Alignment::Center);
        content = content.push(container(line).padding([8, 12]).width(Fill).style(style::keycap));
    }
    let pictures = app.is_on(Toggle::Pictures).then_some(&app.pictures);
    content = content
        .push(Space::new().height(4))
        .push(article_view::view(&preview.blocks, app.font_size as f32, pictures));
    let article = slim_scroll(container(content).center_x(Fill).padding([10, 28])).id(PREVIEW_ID);

    let card = container(column![head, article].spacing(10)).padding(16).max_width(940).height(Fill).style(style::dialog);
    // Klick daneben schließt, Klicks im Fenster nicht.
    opaque(mouse_area(container(opaque(card)).center(Fill).padding(28).style(style::backdrop)).on_press(close))
}
