//! Artikel teilen: Zwischenablage, E-Mail, WhatsApp.

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    Link,
    TitleAndLink,
    Mail,
    WhatsApp,
}

pub const TARGETS: &[(Target, &str)] = &[
    (Target::Link, "Link kopieren"),
    (Target::TitleAndLink, "Titel und Link kopieren"),
    (Target::Mail, "E-Mail"),
    (Target::WhatsApp, "WhatsApp"),
];

#[derive(Debug, PartialEq)]
pub enum Action {
    Copy(String),
    Open(String),
}

pub fn action(target: Target, title: &str, url: &str) -> Action {
    match target {
        Target::Link => Action::Copy(url.into()),
        Target::TitleAndLink => Action::Copy(format!("{title}\n{url}")),
        Target::Mail => Action::Open(format!("mailto:?subject={}&body={}", encode(title), encode(url))),
        Target::WhatsApp => Action::Open(format!("https://wa.me/?text={}", encode(&format!("{title}\n{url}")))),
    }
}

/// Feeds sind fremde Daten: Nur Weblinks öffnen, keine Dateien oder Programme.
pub fn is_web_link(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    url.starts_with("https://") || url.starts_with("http://")
}

/// Prozent-Kodierung für Werte in einer URL.
fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_share_links() {
        let (title, url) = ("Käse & Brot", "https://a.de/?x=1&y=2");
        assert_eq!(action(Target::Link, title, url), Action::Copy(url.into()));
        assert_eq!(
            action(Target::Mail, title, url),
            Action::Open("mailto:?subject=K%C3%A4se%20%26%20Brot&body=https%3A%2F%2Fa.de%2F%3Fx%3D1%26y%3D2".into())
        );
        assert!(is_web_link("HTTPS://a.de") && !is_web_link("file:///c:/x.exe") && !is_web_link("C:\\x.exe"));
    }
}
