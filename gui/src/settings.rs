//! Einstellungen: Schalter, Werte und der Dialog dazu.

use crate::{browser, keycap_button, slim, style, tool, App, Dialog, Message, BOLD};
use iced::widget::{column, container, row, scrollable, text, Space};
use iced::{Alignment, Element, Fill};
use reader_core::Config;

pub const SCALE_DEFAULT: u32 = 100;
const SCALES: std::ops::RangeInclusive<u32> = 70..=150;
const SCALE_STEP: u32 = 5;

pub fn clamp_scale(percent: u32) -> u32 {
    percent.clamp(*SCALES.start(), *SCALES.end())
}

/// Nächste Skalierung in Prozent, `None` am Ende der Skala.
pub fn next_scale(current: u32, up: bool) -> Option<u32> {
    let next = if up { current + SCALE_STEP } else { current.saturating_sub(SCALE_STEP) };
    SCALES.contains(&next).then_some(next)
}

/// Alles, was sich mit einem Schieberegler ein- und ausschalten lässt.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Toggle {
    UnreadOnly,
    Pictures,
    HideOutdated,
    Similar,
    Bundle,
    KeepStarred,
    /// Seiten mit Cookie-Abfrage über das Browserfenster vorab laden.
    BrowserPreload,
}

impl Toggle {
    pub const ALL: [Toggle; 7] = [
        Toggle::UnreadOnly,
        Toggle::Pictures,
        Toggle::HideOutdated,
        Toggle::Similar,
        Toggle::Bundle,
        Toggle::KeepStarred,
        Toggle::BrowserPreload,
    ];

    /// Schlüssel in der Datenbank; `None` = steht in der Config-Datei.
    pub fn key(self) -> Option<&'static str> {
        match self {
            Toggle::UnreadOnly => Some("gui_unread_only"),
            Toggle::Pictures => Some("gui_pictures"),
            Toggle::HideOutdated => Some("gui_hide_outdated"),
            Toggle::Similar => Some("gui_similar"),
            Toggle::Bundle => Some("gui_bundle"),
            Toggle::KeepStarred => None,
            Toggle::BrowserPreload => Some("gui_browser_preload"),
        }
    }

    pub fn default_on(self) -> bool {
        self != Toggle::BrowserPreload
    }
}

/// Zahlenwerte aus der Config-Datei, die sich schrittweise ändern lassen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Number {
    SyncInterval,
    SnoozeDays,
    UnreadDays,
    ReadDays,
}

impl Number {
    fn steps(self) -> &'static [i64] {
        match self {
            Number::SyncInterval => &[0, 5, 10, 15, 30, 60, 120, 240],
            Number::SnoozeDays => &[1, 2, 3, 5, 7, 14, 30],
            Number::UnreadDays => &[14, 30, 60, 90, 180, 365],
            Number::ReadDays => &[3, 7, 14, 30, 60, 90],
        }
    }

    fn get(self, cfg: &Config) -> i64 {
        match self {
            Number::SyncInterval => cfg.sync.interval_minutes as i64,
            Number::SnoozeDays => cfg.sync.snooze_days,
            Number::UnreadDays => cfg.retention.unread_days,
            Number::ReadDays => cfg.retention.read_days,
        }
    }

    /// Nächster Wert nach oben oder unten, `None` am Ende der Skala.
    fn next(self, cfg: &Config, up: bool) -> Option<i64> {
        let current = self.get(cfg);
        let steps = self.steps().iter().copied();
        if up { steps.into_iter().find(|s| *s > current) } else { steps.rev().find(|s| *s < current) }
    }

    pub fn step(self, cfg: &mut Config, up: bool) {
        let Some(value) = self.next(cfg, up) else { return };
        match self {
            Number::SyncInterval => cfg.sync.interval_minutes = value as u64,
            Number::SnoozeDays => cfg.sync.snooze_days = value,
            Number::UnreadDays => cfg.retention.unread_days = value,
            Number::ReadDays => cfg.retention.read_days = value,
        }
    }

    fn label(self, cfg: &Config) -> String {
        match (self, self.get(cfg)) {
            (Number::SyncInterval, 0) => "aus".into(),
            (Number::SyncInterval, n) => format!("{n} Min."),
            (_, 1) => "1 Tag".into(),
            (_, n) => format!("{n} Tage"),
        }
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let toggle = |t: Toggle, title, hint| line(title, hint, app.view_toggle(t));
    let number = |n: Number, title, hint| {
        let step = |up| n.next(&app.cfg, up).map(|_| Message::SetNumber(n, up));
        line(title, hint, stepper(n.label(&app.cfg), step(false), step(true)))
    };
    let font_size = stepper(app.font_size.to_string(), app.font_step(-1), app.font_step(1));
    let scale = |up| next_scale(app.scale, up).map(Message::Scale);
    let scale = stepper(format!("{} %", app.scale), scale(false), scale(true));
    let path = Config::path().map(|p| p.display().to_string()).unwrap_or_default();
    let manage_rules = tool("Verwalten", false, Some(Message::Dialog(Some(Dialog::Rules))));
    let sites = browser::SUPPORTED.then(|| {
        let answered = app.browser_hosts.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
        let hint = if answered.is_empty() { "Noch keine Seite freigegeben, das geht in der Vorschau".into() } else { format!("Freigegeben: {answered}") };
        let clear = tool("Cookies löschen", false, (!answered.is_empty()).then_some(Message::ClearBrowser));
        column![
            section("Seiten mit Cookie-Abfrage"),
            line("Eigenes Browserfenster", hint, clear),
            toggle(Toggle::BrowserPreload, "Neue Artikel vorab laden", "Nur freigegebene Seiten, auch fürs Handy über den Homeserver"),
        ]
        .spacing(14)
    });
    let content = column![
        section("Darstellung"),
        line("Skalierung", "Für die ganze Oberfläche, gilt nur auf diesem Gerät", scale),
        line("Schriftgröße", "Für den Text im Lesebereich", font_size),
        section("Artikel"),
        toggle(Toggle::HideOutdated, "Doppelte ausblenden", "Zeigt von aktualisierten Artikeln nur die neueste Fassung"),
        toggle(Toggle::Similar, "Ähnliche Artikel anzeigen", "Findet Berichte anderer Blogs zum selben Thema"),
        toggle(Toggle::Bundle, "Themen bündeln", "Mehrere Berichte zum selben Thema stehen in einer Zeile"),
        toggle(Toggle::UnreadOnly, "Gelesenes ausblenden", "Auch Blogs ohne neue Artikel verschwinden"),
        toggle(Toggle::Pictures, "Bilder laden", "Ausgeschaltet stehen dort nur Links"),
        line("Regeln für Wörter", "Artikel ausblenden, hervorheben oder merken", manage_rules),
    ]
    .push(sites)
    .push(section("Synchronisierung"))
    .extend([
        number(Number::SyncInterval, "Automatisch alle", "Solange die App läuft"),
        number(Number::SnoozeDays, "Aufschieben um", "So lange verschwindet ein aufgeschobener Artikel"),
        section("Aufbewahrung"),
        number(Number::UnreadDays, "Ungelesenes behalten", "Ältere Artikel löscht der nächste Sync"),
        number(Number::ReadDays, "Gelesenes behalten", "Gerechnet ab dem Lesen"),
        toggle(Toggle::KeepStarred, "Gemerktes nie löschen", "Unabhängig vom Alter"),
        text(format!("Config-Datei: {path}")).size(11).color(style::DIM).into(),
    ])
    .spacing(14)
    .padding(iced::padding::right(16));
    scrollable(content).direction(slim()).style(style::scroll).into()
}

fn section(title: &str) -> Element<'_, Message> {
    container(text(title).size(13).font(BOLD).color(style::ACCENT)).padding(iced::padding::top(6)).into()
}

fn line<'a>(title: &'a str, hint: impl text::IntoFragment<'a>, control: Element<'a, Message>) -> Element<'a, Message> {
    let label = column![text(title).size(14), text(hint).size(12).color(style::DIM)].spacing(3).width(Fill);
    row![label, control].spacing(16).align_y(Alignment::Center).into()
}

fn stepper<'a>(value: String, down: Option<Message>, up: Option<Message>) -> Element<'a, Message> {
    row![
        keycap_button("−", down),
        container(text(value).size(13)).center_x(72),
        keycap_button("+", up),
        Space::new().width(0),
    ]
    .align_y(Alignment::Center)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_stays_in_range() {
        assert_eq!((next_scale(100, true), next_scale(100, false)), (Some(105), Some(95)));
        assert_eq!((next_scale(150, true), next_scale(70, false)), (None, None));
        assert_eq!((clamp_scale(0), clamp_scale(900)), (70, 150));
    }

    #[test]
    fn numbers_step_through_scale() {
        let mut cfg = Config::default();
        cfg.sync.interval_minutes = 20; // von Hand eingetragener Zwischenwert
        Number::SyncInterval.step(&mut cfg, true);
        assert_eq!(cfg.sync.interval_minutes, 30);
        for _ in 0..20 {
            Number::SyncInterval.step(&mut cfg, false);
        }
        assert_eq!((cfg.sync.interval_minutes, Number::SyncInterval.label(&cfg)), (0, "aus".into()));
    }
}
