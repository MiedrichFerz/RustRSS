//! Schnellvorschau: lädt den kompletten Artikel von der Webseite und zeigt ihn
//! in einem Fenster über der Oberfläche.

use crate::{article_view, slim_scroll, style, tool, App, Message, Toggle, BOLD};
use iced::widget::{button, column, container, mouse_area, opaque, row, text, Space};
use iced::{task, Alignment, Element, Fill, Task};
use reader_core::article::Block;
use reader_core::fulltext::{self, Known, More, Problem, MAX_PAGES};
use reader_core::text::decode_entities;
use reader_core::Story;
use std::collections::HashSet;
use std::time::Duration;

pub const PREVIEW_ID: &str = "preview";
const MAX_BYTES: usize = 8 * 1024 * 1024;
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
    Full,
    /// Nur ein Teil oder der Anriss, mit Begründung.
    Partial(String),
}

/// Ergebnis des Ladens: bereinigtes HTML und ein Hinweis, falls etwas fehlt.
#[derive(Debug, Clone)]
pub struct Loaded {
    pub html: String,
    pub note: Option<String>,
}

impl Preview {
    /// Zeigt sofort den gespeicherten Volltext oder den Anriss und lädt den Rest nach.
    pub fn open(story: &Story, saved: Option<String>, teaser: &[Block]) -> (Self, Task<Message>) {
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
        let (id, url) = (story.id.clone(), story.url.clone());
        let known = Known { title: decode_entities(&story.title).to_string(), teaser: story.content.clone() };
        let (task, handle) =
            Task::perform(load(url, known), move |r| Message::PreviewLoaded(id.clone(), r)).abortable();
        preview.state = State::Loading;
        preview._running = Some(handle.abort_on_drop());
        (preview, task)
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

async fn load(url: String, known: Known) -> Result<Loaded, String> {
    tokio::time::sleep(DELAY).await;
    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (compatible; rss-reader)")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|e| e.to_string())?;
    let mut page = fetch(&client, &url, Some(known.clone())).await?;
    let mut note = None;
    if let More::Complete(all) = &page.more {
        // Klappt das nicht, bleibt es bei der ersten Seite.
        match fetch(&client, all, Some(known)).await {
            Ok(complete) => page = fulltext::Page { more: More::None, ..complete },
            Err(_) => note = Some("Weitere Seiten des Artikels gibt es nur im Browser.".into()),
        }
    }
    let mut html = page.html;
    let mut paywalled = page.paywalled;
    let mut seen = HashSet::from([url]);
    let mut more = page.more;
    while let More::Next(next) = more {
        if !seen.insert(next.clone()) {
            break;
        }
        if seen.len() > MAX_PAGES {
            note = Some(format!("Der Artikel hat mehr als {MAX_PAGES} Seiten, der Rest steht im Browser."));
            break;
        }
        match fetch(&client, &next, None).await {
            Ok(page) => {
                html.push_str("<hr>");
                html.push_str(&page.html);
                paywalled |= page.paywalled;
                more = page.more;
            }
            Err(_) => {
                note = Some("Weitere Seiten ließen sich nicht laden, sie stehen im Browser.".into());
                break;
            }
        }
    }
    if paywalled {
        note = Some("Bezahlartikel: Hier steht nur der frei lesbare Teil.".into());
    }
    Ok(Loaded { html, note })
}

async fn fetch(client: &reqwest::Client, url: &str, known: Option<Known>) -> Result<fulltext::Page, String> {
    let failed = |e: reqwest::Error| {
        if let Some(status) = e.status() {
            format!("Die Seite antwortet mit Fehler {}.", status.as_u16())
        } else if e.is_timeout() {
            "Die Seite antwortet nicht rechtzeitig.".into()
        } else {
            "Die Seite ist nicht erreichbar.".to_string()
        }
    };
    let mut response = client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(failed)?;
    let url = response.url().to_string();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err("Die Seite ist zu groß für die Vorschau.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let parsed = tokio::task::spawn_blocking(move || {
        // Ältere Seiten sind nicht UTF-8, sondern Latin-1.
        let page = String::from_utf8(bytes).unwrap_or_else(|e| e.as_bytes().iter().map(|&b| char::from(b)).collect());
        fulltext::extract(&page, &url, known.as_ref())
    })
    .await
    .map_err(|_| "Die Seite ließ sich nicht auswerten.".to_string())?;
    parsed.map_err(|p| match p {
        Problem::Consent => "Die Seite verlangt erst eine Zustimmung zu Cookies und Werbung.".into(),
        Problem::NotFound => "Auf der Seite ließ sich kein Artikeltext finden.".into(),
    })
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
        State::Partial(note) => Some(note.as_str()),
        State::Full => None,
    };
    if let Some(note) = note {
        content = content.push(container(text(note).size(13)).padding([8, 12]).width(Fill).style(style::keycap));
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
