//! Holt aus einer Webseite den eigentlichen Artikel, ohne Menüs, Werbung und
//! Empfehlungen – nach demselben Verfahren wie die Leseansicht von Firefox.
//!
//! Hier steckt nur die Auswertung, das Laden übernimmt die Oberfläche.

use crate::article::{self, Block, Kind, Span};
use crate::related::{plain_text, terms};
use dom_smoothie::Readability;
use std::collections::HashSet;
use url::Url;

/// Mehr Seiten eines mehrseitigen Artikels werden nicht zusammengesetzt.
pub const MAX_PAGES: usize = 12;

/// Kästen, die nie zum Artikel gehören. `i` = Groß-/Kleinschreibung egal.
const CLUTTER: &str = "nav, aside, footer, form, dialog, [role=navigation], [role=dialog], \
    [id^=cmp-], [id*=consent i], [class*=consent i], [class*=breadcrumb i], \
    [class^=aawp], [class*=author-box], [class*=authorbox], [class*=disclaimer], [id*=toc-container], \
    [class*=plus-teaser], [id*=plus-teaser], [class*=recommendation], [class*=newsletter i], \
    [class*=social-share], [class*=sharing], \
    [role=tooltip], .sr-only, .visually-hidden, \
    .go-vh, [class*=go-button], [class*=go-bookmark], .go-alink, [class*=affiliate-disclosure], .go-article-end";

/// Absätze, die so beginnen, sind Beiwerk.
const CLUTTER_TEXT: &[&str] = &[
    "Hinweis: Dieser Artikel enthält Affiliate",
    "Hinweis: In unseren Beiträgen nutzen wir teilweise Provision",
    "Letzte Aktualisierung am",
    "An dieser Stelle steht ein externer Inhalt",
    "X-Embeds laden",
    "Filed in .",
    "Empfohlene Beiträge",
    "Läuft gerade ",
];
/// Ganze Absätze, die nur Bedienelemente beschriften.
const CLUTTER_EXACT: &[&str] =
    &[
    "Inhaltsverzeichnis",
    "Auf einer Seite Inhaltsverzeichnis",
    "Auf einer Seite lesen",
    "Artikel auf einer Seite lesen",
    "Autoplay",
    "Anzeige",
    "ANZEIGE",
];
/// Ab dieser Überschrift folgt nichts mehr vom Artikel.
const END_HEADINGS: &[&str] = &["Mitmachen und kommentieren"];

/// Was von einem Artikel schon bekannt ist, um die richtige Seite zu erkennen.
#[derive(Debug, Clone)]
pub struct Known {
    pub title: String,
    pub teaser: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// Bereinigtes HTML des Artikels.
    pub html: String,
    /// Die Seite gibt an, dass der Rest nur für Abonnenten ist.
    pub paywalled: bool,
    pub more: More,
}

/// Wo ein mehrseitiger Artikel weitergeht.
#[derive(Debug, Clone, PartialEq)]
pub enum More {
    None,
    /// Folgeseite, wird angehängt.
    Next(String),
    /// Derselbe Artikel komplett auf einer Seite, ersetzt diese.
    Complete(String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Problem {
    /// Statt des Artikels kommt eine Abfrage zu Cookies und Werbung.
    Consent,
    NotFound,
}

/// `url` ist die Adresse nach allen Weiterleitungen. Ohne `known` (bei
/// Folgeseiten) entfällt die Prüfung, ob der Text zum Artikel passt.
pub fn extract(page: &str, url: &str, known: Option<&Known>) -> Result<Page, Problem> {
    let path = Url::parse(url).map(|u| u.path().to_ascii_lowercase()).unwrap_or_default();
    if path.contains("zustimmung") || path.contains("consent") {
        return Err(Problem::Consent);
    }
    let mut reader = Readability::new(page, Some(url), None).map_err(|_| Problem::NotFound)?;
    let more = find_more(&reader, url);
    reader.doc.select(CLUTTER).remove();
    let html = reader.parse().map_err(|_| Problem::NotFound)?.content.to_string();
    if let Some(known) = known
        && !fits(&html, known)
    {
        let text = plain_text(&html).to_lowercase();
        let consent = ["cookie", "tracking", "einwilligung"].iter().filter(|w| text.contains(*w)).count() >= 2;
        return Err(if consent { Problem::Consent } else { Problem::NotFound });
    }
    let compact: String = page.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    let paywalled =
        ["\"isaccessibleforfree\":false", "\"isaccessibleforfree\":\"false"].iter().any(|p| compact.contains(p));
    Ok(Page { html, paywalled, more })
}

/// Kommen die Wörter aus Titel und Anriss im gefundenen Text vor?
fn fits(html: &str, known: &Known) -> bool {
    let title: HashSet<String> = terms(&known.title).collect();
    let wanted: HashSet<String> = title.iter().cloned().chain(terms(&plain_text(&known.teaser))).collect();
    let mut text = String::new();
    for block in article::parse(html, "") {
        if let Kind::Paragraph(spans) | Kind::Heading(_, spans) | Kind::Caption(spans) = &block.kind {
            text.push_str(&plain(spans));
            text.push(' ');
        }
    }
    let found: HashSet<String> = terms(&text).collect();
    let text = text.to_lowercase();
    // Auch als Wortteil: „Konfiguration“ steckt in „Fehlkonfiguration“.
    let in_title = title.iter().filter(|w| text.contains(w.as_str())).count();
    // Der Anriss kann viel Eigenwerbung enthalten, dann entscheidet der Titel.
    !found.is_empty() &&
        (wanted.intersection(&found).count() * 3 >= wanted.len() || (in_title >= 2 && in_title * 2 >= title.len()))
}

fn find_more(reader: &Readability, url: &str) -> More {
    let Ok(base) = Url::parse(url) else { return More::None };
    let resolve = |href: &str| base.join(href).ok().filter(|u| u.host() == base.host() && u.scheme() == base.scheme());
    let complete = reader.doc.select("a[href*='seite=all']");
    if let Some(u) = complete.attr("href").and_then(|h| resolve(&h))
        && u.path() == base.path()
        && u.query() != base.query()
    {
        return More::Complete(u.into());
    }
    let next = reader.doc.select("link[rel=next], a[rel=next]");
    match next.attr("href").and_then(|h| resolve(&h)) {
        // Oft zeigt "next" auf eine Galerie oder den nächsten Artikel.
        Some(u) if is_page_of(&u, &base) => More::Next(u.into()),
        _ => More::None,
    }
}

/// Ist `next` eine nummerierte Seite desselben Artikels, etwa `…/seite-2` oder `…,seite2.html`?
fn is_page_of(next: &Url, base: &Url) -> bool {
    let path = next.path().trim_end_matches('/').trim_end_matches(".html");
    let stem = path.trim_end_matches(|c: char| c.is_ascii_digit());
    if stem.len() == path.len() {
        return false;
    }
    let stem = stem.trim_end_matches(['-', '/']);
    let Some(stem) = stem.strip_suffix("seite").or_else(|| stem.strip_suffix("page")) else { return false };
    let article = stem.trim_end_matches(['/', ',', '-']);
    article.len() < stem.len() && article.len() > 1 && base.path().starts_with(article)
}

/// Bausteine zum Anzeigen, ohne wiederholten Titel und übliche Zusätze.
pub fn blocks(html: &str, url: &str, title: &str) -> Vec<Block> {
    let same = |text: &str| terms(text).eq(terms(title));
    let mut out: Vec<Block> = Vec::new();
    for block in article::parse(html, url) {
        let text = match &block.kind {
            Kind::Paragraph(s) | Kind::Heading(_, s) | Kind::Caption(s) => plain(s).trim().to_string(),
            _ => String::new(),
        };
        if matches!(block.kind, Kind::Heading(..)) {
            if END_HEADINGS.contains(&text.as_str()) {
                break;
            }
            if out.len() < 4 && same(&text) {
                continue;
            }
        }
        if CLUTTER_EXACT.contains(&text.as_str()) || CLUTTER_TEXT.iter().any(|c| text.starts_with(c)) {
            continue;
        }
        // Titelbilder stehen oft zweimal hintereinander.
        if matches!(block.kind, Kind::Image { .. }) && out.iter().any(|b| b.kind == block.kind) {
            continue;
        }
        out.push(block);
    }
    trim_fragments(&mut out);
    out
}

/// Entfernt am Ende eine Reihe kurzer Satzfetzen: Schlagwörter, Datumsangaben und
/// Überreste von Videolisten.
fn trim_fragments(blocks: &mut Vec<Block>) {
    let is_fragment = |b: &Block| match &b.kind {
        Kind::Paragraph(s) => {
            let text = plain(s);
            b.marker.is_none() && text.chars().count() < 40 && !text.trim_end().ends_with(['.', '!', '?', ':', ')']) || text == "wird geladen ..."
        }
        Kind::Image { .. } => true,
        _ => false,
    };
    let start = blocks.iter().rposition(|b| !is_fragment(b)).map_or(0, |i| i + 1);
    let texts = blocks[start..].iter().filter(|b| matches!(b.kind, Kind::Paragraph(_))).count();
    if start > 0 && texts >= 4 {
        blocks.truncate(start);
    }
}

fn plain(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "Der Hersteller hat heute einen neuen Akku vorgestellt, der doppelt so lange hält. \
        Das Laden dauert zehn Minuten, sagt das Unternehmen, und der Preis bleibt gleich.";

    fn page(extra: &str) -> String {
        let text = format!("<p>{BODY}</p>").repeat(6);
        format!(
            "<html><head><title>Akku</title>{extra}</head><body><nav>Startseite Menü</nav>\
             <div id=\"cmp-modal\"><p>{}</p></div>\
             <article><h1>Neuer Akku vorgestellt</h1>{text}<div class=\"tdb-author-box\"><p>Über den Autor</p></div>\
             <p>Empfohlene Beiträge</p></article></body></html>",
            "Wir verwenden Cookies und Tracking, bitte erteile deine Einwilligung. ".repeat(40)
        )
    }

    fn known(title: &str) -> Known {
        Known { title: title.into(), teaser: "<p>Der Akku hält doppelt so lange.</p>".into() }
    }

    #[test]
    fn keeps_article_and_drops_clutter() {
        let p = extract(&page(""), "https://a.de/akku", Some(&known("Neuer Akku vorgestellt"))).unwrap();
        assert!((p.paywalled, &p.more) == (false, &More::None));
        let text: String = blocks(&p.html, "https://a.de/akku", "Neuer Akku vorgestellt")
            .iter()
            .map(|b| if let Kind::Paragraph(s) | Kind::Heading(_, s) = &b.kind { plain(s) } else { String::new() })
            .collect();
        assert!(text.contains("doppelt so lange"));
        for bad in ["Cookies", "Startseite", "Autor", "Empfohlene", "Neuer Akku vorgestellt"] {
            assert!(!text.contains(bad), "{bad}: {text}");
        }
    }

    #[test]
    fn reports_consent_and_wrong_pages() {
        let k = known("Neuer Akku vorgestellt");
        assert_eq!(extract(&page(""), "https://a.de/zustimmung/auswahl.html", Some(&k)), Err(Problem::Consent));
        let consent = format!("<p>{}</p>", "Cookies und Tracking brauchen deine Einwilligung, sagt das Gesetz. ".repeat(20));
        assert_eq!(extract(&consent, "https://a.de/x", Some(&k)), Err(Problem::Consent));
        let other = Known { title: "Raumsonde erreicht Jupitermond Europa".into(), teaser: String::new() };
        assert_eq!(extract(&page(""), "https://a.de/x", Some(&other)), Err(Problem::NotFound));
    }

    #[test]
    fn finds_paywall_and_following_pages() {
        let more = |extra: &str, url: &str| extract(&page(extra), url, None).unwrap().more;
        let next = |href: &str| format!("<link rel=\"next\" href=\"{href}\">");
        let url = "https://a.de/test.1/";
        assert_eq!(more(&next("/test.1/seite-2"), url), More::Next("https://a.de/test.1/seite-2".into()));
        assert_eq!(more(&next("/test.1/seite-3"), "https://a.de/test.1/seite-2"), More::Next("https://a.de/test.1/seite-3".into()));
        let gs = "https://a.de/artikel/maus,25.html";
        assert_eq!(more(&next("/artikel/maus,25,seite2.html"), gs), More::Next("https://a.de/artikel/maus,25,seite2.html".into()));
        assert_eq!(more(&next("/test.1/galerie/12/"), url), More::None);
        assert_eq!(more(&next("/page/2"), url), More::None);
        assert_eq!(more(&next("/tablet-rueckseite-15/galerie/4/"), "https://a.de/tablet-rueckseite-15/"), More::None);
        assert_eq!(more(&next("/tablet-rueckseite-16/"), "https://a.de/tablet-rueckseite-15/"), More::None);
        assert_eq!(more(&next("https://b.de/test.1/seite-2"), url), More::None);
        let paid = page("<script type=\"application/ld+json\">{\"isAccessibleForFree\": false}</script>");
        assert!(extract(&paid, url, None).unwrap().paywalled);
    }
}
