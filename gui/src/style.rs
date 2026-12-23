//! Farben und Stile der Oberfläche, abgestimmt auf das App-Icon.

use iced::theme::Palette;
use iced::widget::{button, container, scrollable, text_input};
use iced::{border, Background, Border, Color, Shadow, Theme, Vector};

pub const BG: Color = Color::from_rgb8(0x17, 0x14, 0x13);
pub const PANEL: Color = Color::from_rgb8(0x20, 0x1c, 0x1a);
pub const RAISED: Color = Color::from_rgb8(0x2c, 0x27, 0x24);
pub const LINE: Color = Color::from_rgb8(0x3b, 0x34, 0x30);
pub const TEXT: Color = Color::from_rgb8(0xf0, 0xe8, 0xe1);
pub const DIM: Color = Color::from_rgb8(0xa8, 0x9c, 0x93);
pub const ACCENT: Color = Color::from_rgb8(0xf5, 0x8a, 0x4b);
pub const RUST: Color = Color::from_rgb8(0xd9, 0x53, 0x2c);

/// Artikel, die eine Regel hervorhebt.
pub const GOLD: Color = Color::from_rgb8(0xf2, 0xc1, 0x4e);

pub fn theme() -> Theme {
    Theme::custom(
        "Rost",
        Palette {
            background: BG,
            text: TEXT,
            primary: ACCENT,
            success: Color::from_rgb8(0x7a, 0xff, 0xb0),
            warning: GOLD,
            danger: Color::from_rgb8(0xe5, 0x48, 0x4d),
        },
    )
}

/// Mischt zwei Farben, `t` = 0 ergibt `a`, `t` = 1 ergibt `b`.
pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let m = |x: f32, y: f32| x + (y - x) * t;
    Color::from_rgba(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b), m(a.a, b.a))
}

fn outlined(radius: f32, color: Color) -> Border {
    border::rounded(radius).width(1).color(color)
}

/// Karte, auf der Seitenleiste, Liste und Artikel liegen.
pub fn panel(_: &Theme) -> container::Style {
    container::Style { background: Some(PANEL.into()), border: border::rounded(12), ..Default::default() }
}

/// Schwebendes Fenster (Tastenkürzel, Anmeldung).
pub fn dialog(_: &Theme) -> container::Style {
    container::Style {
        background: Some(PANEL.into()),
        border: outlined(16.0, LINE),
        shadow: Shadow { color: Color::from_rgba8(0, 0, 0, 0.5), offset: Vector::new(0.0, 8.0), blur_radius: 32.0 },
        ..Default::default()
    }
}

pub fn backdrop(_: &Theme) -> container::Style {
    container::Style { background: Some(Color::from_rgba8(0, 0, 0, 0.6).into()), ..Default::default() }
}

/// Taste, wie sie in der Kürzel-Übersicht steht.
pub fn keycap(_: &Theme) -> container::Style {
    container::Style { background: Some(RAISED.into()), border: outlined(6.0, LINE), ..Default::default() }
}

/// Zähler in der Seitenleiste.
pub fn badge(_: &Theme) -> container::Style {
    container::Style { background: Some(RAISED.into()), border: border::rounded(9), ..Default::default() }
}

/// Punkt vor ungelesenen Artikeln.
pub fn dot(unread: bool) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: unread.then_some(ACCENT.into()),
        border: border::rounded(4),
        ..Default::default()
    }
}

/// Zeile in Seitenleiste und Artikelliste.
pub fn list_row(selected: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let background = match (selected, status) {
            (true, _) => Some(Background::from(RUST.scale_alpha(0.32))),
            (_, button::Status::Hovered | button::Status::Pressed) => Some(RAISED.into()),
            _ => None,
        };
        button::Style { background, text_color: TEXT, border: border::rounded(8), ..Default::default() }
    }
}

/// Zurückhaltender Knopf.
pub fn soft(_: &Theme, status: button::Status) -> button::Style {
    let (background, text_color) = match status {
        button::Status::Hovered | button::Status::Pressed => (LINE, TEXT),
        button::Status::Disabled => (PANEL, DIM),
        button::Status::Active => (RAISED, TEXT),
    };
    button::Style { background: Some(background.into()), text_color, border: outlined(8.0, LINE), ..Default::default() }
}

/// Hervorgehobener Knopf.
pub fn accent(_: &Theme, status: button::Status) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => ACCENT,
        button::Status::Disabled => LINE,
        button::Status::Active => mix(RUST, ACCENT, 0.5),
    };
    button::Style { background: Some(background.into()), text_color: BG, border: border::rounded(8), ..Default::default() }
}

pub fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused { .. });
    text_input::Style {
        background: PANEL.into(),
        border: outlined(10.0, if focused { ACCENT } else { LINE }),
        placeholder: DIM,
        value: TEXT,
        selection: RUST.scale_alpha(0.6),
        ..text_input::default(theme, status)
    }
}

/// Schmaler Scrollbalken ohne sichtbare Schiene.
pub fn scroll(theme: &Theme, status: scrollable::Status) -> scrollable::Style {
    let mut s = scrollable::default(theme, status);
    let active = matches!(
        status,
        scrollable::Status::Dragged { .. } | scrollable::Status::Hovered { is_vertical_scrollbar_hovered: true, .. }
    );
    s.vertical_rail.background = None;
    s.vertical_rail.scroller.background = if active { ACCENT } else { LINE }.into();
    s.vertical_rail.scroller.border = border::rounded(3);
    s
}

/// Knopf in den Leisten über Liste und Artikel, `active` = ausgewählt.
pub fn tool(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme, status| {
        let base = soft(theme, status);
        match (active, status) {
            (true, _) => button::Style {
                background: Some(RUST.scale_alpha(0.32).into()),
                text_color: ACCENT,
                border: outlined(8.0, RUST),
                ..base
            },
            (_, button::Status::Disabled) => button::Style { text_color: DIM.scale_alpha(0.5), ..base },
            _ => base,
        }
    }
}

/// Einfarbige Linie (Trennstrich, Balken neben Zitaten).
pub fn line(color: Color) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style { background: Some(color.into()), border: border::rounded(2), ..Default::default() }
}

/// Überschrift, die sich anklicken lässt.
pub fn title_link(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style { text_color: if hovered { ACCENT } else { TEXT }, ..Default::default() }
}

/// Das x im Suchfeld.
pub fn clear(_: &Theme, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style { text_color: if hovered { ACCENT } else { DIM }, ..Default::default() }
}
