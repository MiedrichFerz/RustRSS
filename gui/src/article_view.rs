//! Stellt die Bausteine eines Artikels dar.

use crate::pictures::{Picture, Pictures};
use crate::{style, Message, BOLD};
use iced::widget::{column, container, image, mouse_area, rich_text, row, span, stack, text, Space};
use iced::{border, font, mouse, padding, Element, Fill, Font};
use reader_core::article::{Block, Kind, Span};

/// `pictures` ist `None`, wenn Bilder ausgeschaltet sind.
pub fn view<'a>(blocks: &'a [Block], size: f32, pictures: Option<&'a Pictures>) -> Element<'a, Message> {
    let items = blocks.iter().enumerate().filter_map(|(i, b)| {
        let content = block(b, size, pictures)?;
        let gap = match &b.kind {
            _ if i == 0 => 0.0,
            Kind::Heading(..) => 26.0,
            _ if b.marker.is_some() => 7.0,
            Kind::Caption(_) => 6.0,
            _ => 16.0,
        };
        Some(container(content).width(Fill).padding(padding::top(gap)).into())
    });
    column(items).into()
}

fn block<'a>(b: &'a Block, size: f32, pictures: Option<&'a Pictures>) -> Option<Element<'a, Message>> {
    let content: Element<'a, Message> = match &b.kind {
        Kind::Paragraph(spans) => rich(spans, size, false).line_height(1.6).into(),
        Kind::Heading(level, spans) => {
            let factor = [1.5, 1.4, 1.22, 1.1, 1.0, 1.0][usize::from(*level).clamp(1, 6) - 1];
            rich(spans, size * factor, true).line_height(1.3).into()
        }
        Kind::Caption(spans) => rich(spans, size * 0.82, false).color(style::DIM).line_height(1.4).into(),
        Kind::Code(code) => container(text(code).font(Font::MONOSPACE).size(size * 0.86).line_height(1.45))
            .padding(14)
            .width(Fill)
            .style(style::keycap)
            .into(),
        Kind::Rule => container(Space::new().width(Fill).height(1)).style(style::line(style::LINE)).into(),
        Kind::Image { url, alt, link } => picture(url, alt, link.as_deref(), size, pictures)?,
    };
    let content = if b.indent == 0 {
        content
    } else {
        let marker = text(b.marker.as_deref().unwrap_or_default()).size(size).line_height(1.6).color(style::ACCENT);
        let marker = container(marker).width(size * 1.6).align_right(size * 1.6);
        row![Space::new().width(f32::from(b.indent - 1) * size * 1.4), marker, content].spacing(size * 0.55).into()
    };
    if !b.quote {
        return Some(content);
    }
    // Der Balken liegt als zweite Ebene darüber und ist dadurch so hoch wie der Inhalt.
    let bar = container(Space::new().width(3).height(Fill)).style(style::line(style::RUST));
    Some(stack![container(content).width(Fill).padding(padding::left(19)), bar].into())
}

fn rich<'a>(
    spans: &'a [Span],
    size: f32,
    heading: bool,
) -> iced::widget::text::Rich<'a, String, Message> {
    let spans: Vec<_> = spans
        .iter()
        .map(|s| {
            let base = if s.code { Font::MONOSPACE } else { Font::DEFAULT };
            let font = Font {
                weight: if s.bold || heading { font::Weight::Bold } else { font::Weight::Normal },
                style: if s.italic { font::Style::Italic } else { font::Style::Normal },
                ..base
            };
            let mut out = span(s.text.as_str()).font(font).link_maybe(s.link.clone());
            if s.link.is_some() {
                out = out.color(style::ACCENT).underline(true);
            }
            if s.code {
                out = out.size(size * 0.9).background(style::RAISED).border(border::rounded(4)).padding([1, 3]);
            }
            out
        })
        .collect();
    rich_text(spans).size(size).width(Fill).on_link_click(Message::OpenUrl)
}

fn picture<'a>(
    url: &'a str,
    alt: &'a str,
    link: Option<&'a str>,
    size: f32,
    pictures: Option<&'a Pictures>,
) -> Option<Element<'a, Message>> {
    match pictures.map(|p| p.get(url)) {
        Some(Picture::Hidden) => None,
        Some(Picture::Loading) => {
            let hint = text("Bild wird geladen …").size(12).color(style::DIM);
            Some(container(hint).center_x(Fill).center_y(140).style(style::keycap).into())
        }
        Some(Picture::Ready(handle)) => Some(
            // Ein Klick öffnet das verlinkte Ziel oder das Bild in voller Größe.
            mouse_area(image(handle.clone()).border_radius(8))
                .on_press(Message::OpenUrl(link.unwrap_or(url).into()))
                .interaction(mouse::Interaction::Pointer)
                .into(),
        ),
        // Ausgeschaltet oder nicht ladbar: Link statt Bild.
        Some(Picture::Failed) | None => {
            let label = if alt.is_empty() { "Bild öffnen".into() } else { format!("Bild öffnen: {alt}") };
            let label = span(label).link(url.to_string()).color(style::ACCENT).underline(true).font(BOLD);
            Some(rich_text![label].size(size * 0.86).on_link_click(Message::OpenUrl).into())
        }
    }
}
