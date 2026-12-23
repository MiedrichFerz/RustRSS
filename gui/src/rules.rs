//! Fenster für Regeln: Wörter ausblenden, hervorheben oder merken, Treffer vorab sehen, Regeln entfernen.

use crate::{hint, slim, style, tool, App, Message, BOLD};
use iced::widget::{button, column, container, row, scrollable, text, text_input, tooltip};
use iced::{Alignment, Element, Fill};
use reader_core::rules::{self, Effect, Rule};
use reader_core::text::decode_entities;
use reader_core::{Db, Story};

pub const INPUT_ID: &str = "rule";
/// So viele Titel zeigt die Vorschau der Treffer.
const EXAMPLES: usize = 3;

#[derive(Debug, Clone)]
pub enum Event {
    Text(String),
    /// Ein angetippter Vorschlag.
    Pick(String),
    OnlyFeed(bool),
    Effect(Effect),
    Add,
    Remove(i64),
}

#[derive(Default)]
pub struct Form {
    text: String,
    /// Blog des offenen Artikels, auf ihn lässt sich die Regel beschränken.
    feed_id: Option<String>,
    only_feed: bool,
    effect: Effect,
    suggestions: Vec<String>,
    hits: Vec<String>,
    rules: Vec<(Rule, usize)>,
}

impl Form {
    pub fn open(db: &Db, story: Option<&Story>) -> Self {
        Self {
            feed_id: story.map(|s| s.feed_id.clone()),
            suggestions: story.map(|s| rules::suggestions(&s.title, &s.tags)).unwrap_or_default(),
            rules: db.rules().unwrap_or_default(),
            ..Self::default()
        }
    }

    fn scope(&self) -> Option<&str> {
        self.feed_id.as_deref().filter(|_| self.only_feed)
    }

    /// Verarbeitet eine Eingabe. `Ok(true)`, wenn sich die Regeln geändert haben.
    pub fn update(&mut self, db: &mut Db, event: Event) -> anyhow::Result<bool> {
        let changed = match event {
            Event::Text(t) | Event::Pick(t) => {
                self.text = t;
                false
            }
            Event::OnlyFeed(on) => {
                self.only_feed = on;
                false
            }
            Event::Effect(effect) => {
                self.effect = effect;
                false
            }
            Event::Add => {
                let added = db.add_rule(&self.text, self.scope(), self.effect)?;
                if added {
                    self.text.clear();
                }
                added
            }
            Event::Remove(id) => {
                db.remove_rule(id)?;
                true
            }
        };
        self.hits = db.rule_matches(&self.text, self.scope())?;
        if changed {
            self.rules = db.rules()?;
        }
        Ok(changed)
    }

    /// Ob eine der Regeln diesen Artikel ausblendet.
    pub fn hides(&self, s: &Story) -> bool {
        let tags = s.tags.join(" ");
        !s.starred
            && self.rules.iter().filter(|(r, _)| r.effect == Effect::Mute).any(|(r, _)| {
                rules::Matcher::new(&r.text, r.feed_id.as_deref()).is_some_and(|m| m.matches(&s.feed_id, &s.title, &tags))
            })
    }
}

pub fn view<'a>(app: &'a App, form: &'a Form) -> Element<'a, Message> {
    let event = |e| Message::Rules(e);
    let input = text_input("Wort oder Wortgruppe, z. B. Anzeige:", &form.text)
        .id(INPUT_ID)
        .on_input(|t| Message::Rules(Event::Text(t)))
        .on_submit(event(Event::Add))
        .padding([9, 14])
        .size(14)
        .style(style::input)
        .width(Fill);
    let valid = rules::Matcher::new(&form.text, None).is_some();
    let add = button(text(label(form.effect)).size(13))
        .padding([9, 14])
        .style(style::accent)
        .on_press_maybe(valid.then_some(event(Event::Add)));
    let mut content = column![row![input, add].spacing(8).align_y(Alignment::Center)].spacing(12);

    let effects = Effect::ALL.map(|e| tool(label(e), e == form.effect, Some(event(Event::Effect(e)))));
    content = content.push(labeled("Artikel", row(effects).spacing(6).wrap().into()));
    if !form.suggestions.is_empty() {
        let chips = form.suggestions.iter().map(|s| tool(s, *s == form.text, Some(event(Event::Pick(s.clone())))));
        content = content.push(labeled("Aus dem Artikel", row(chips).spacing(6).wrap().into()));
    }
    if let Some(feed) = &form.feed_id {
        let only = format!("Nur {}", app.feed_title(feed));
        let scope = row![
            tool("Alle Blogs", !form.only_feed, Some(event(Event::OnlyFeed(false)))),
            tool(&only, form.only_feed, Some(event(Event::OnlyFeed(true)))),
        ]
        .spacing(6);
        content = content.push(labeled("Gilt für", scope.wrap().into()));
    }
    if valid {
        let count = match form.hits.len() {
            0 => "Trifft derzeit keinen Artikel".to_string(),
            // Gemerkt wird nur, was neu dazukommt.
            n if form.effect == Effect::Star => format!("Gilt für neue Artikel. Von den vorhandenen passen {n}:"),
            1 => "Trifft 1 Artikel:".to_string(),
            n => format!("Trifft {n} Artikel, zum Beispiel:"),
        };
        let examples = form.hits.iter().take(EXAMPLES).map(|t| {
            text(decode_entities(t)).size(12).color(style::DIM).wrapping(text::Wrapping::None).into()
        });
        let hits = column![text(count).size(13), column(examples).spacing(4)].spacing(6);
        content = content.push(container(hits).padding([8, 12]).width(Fill).clip(true).style(style::keycap));
    }

    let title = text("Regeln").size(13).font(BOLD).color(style::ACCENT);
    content = content.push(container(title).padding(iced::padding::top(6)));
    if form.rules.is_empty() {
        content = content.push(text("Noch keine Regeln").size(13).color(style::DIM));
    } else {
        let rules = form.rules.iter().map(|(rule, hits)| view_rule(app, rule, *hits));
        content = content.push(column(rules).spacing(4));
    }
    let note = "Gesucht wird in Titel und Schlagwörtern. Gemerkte Artikel bleiben immer sichtbar, \
                h blendet Ausgeblendetes vorübergehend ein.";
    content = content.push(text(note).size(12).color(style::DIM));
    scrollable(content.padding(iced::padding::right(16))).direction(slim()).style(style::scroll).into()
}

fn label(effect: Effect) -> &'static str {
    match effect {
        Effect::Mute => "Ausblenden",
        Effect::Highlight => "Hervorheben",
        Effect::Star => "Merken",
    }
}

fn labeled<'a>(name: &'a str, control: Element<'a, Message>) -> Element<'a, Message> {
    row![text(name).size(12).color(style::DIM).width(100), container(control).width(Fill)]
        .align_y(Alignment::Center)
        .into()
}

fn view_rule<'a>(app: &App, rule: &'a Rule, hits: usize) -> Element<'a, Message> {
    let scope = match &rule.feed_id {
        None => "alle Blogs".to_string(),
        Some(id) => Some(app.feed_title(id)).filter(|t| !t.is_empty()).unwrap_or("abbestellter Blog".into()),
    };
    let remove = button(text("×").size(18).line_height(1.0))
        .padding([2, 8])
        .style(style::clear)
        .on_press(Message::Rules(Event::Remove(rule.id)));
    row![
        container(text(&rule.text).size(14).wrapping(text::Wrapping::None)).width(Fill).clip(true),
        text(format!("{} · {scope} · {hits} Artikel", label(rule.effect))).size(12).color(style::DIM),
        tooltip(remove, hint("Regel entfernen"), tooltip::Position::Left).gap(6),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}
