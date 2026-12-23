//! Zerlegt Artikel-HTML in einfache Bausteine (Absätze, Überschriften, Bilder …),
//! die eine Oberfläche ohne Browser darstellen kann.

use crate::text::decode_entities;
use scraper::node::{Element, Node};
use scraper::{ElementRef, Html};
use url::Url;

/// Tiefer verschachtelte Elemente werden ignoriert (Schutz vor kaputtem HTML).
const MAX_DEPTH: usize = 200;
/// Bilder bis zu dieser Kantenlänge sind Zählpixel.
pub const PIXEL_SIZE: u32 = 2;
/// Bilder bis zu dieser Kantenlänge sind Smileys und Ähnliches, dafür steht ihr Alternativtext.
const INLINE_SIZE: u32 = 32;

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub enum Kind {
    Paragraph(Vec<Span>),
    /// Überschrift mit Ebene 1–6.
    Heading(u8, Vec<Span>),
    /// Bildunterschrift.
    Caption(Vec<Span>),
    Code(String),
    Image { url: String, alt: String, link: Option<String> },
    Rule,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Block {
    pub kind: Kind,
    /// Einrückung durch Listen, 0 = keine.
    pub indent: u8,
    /// Aufzählungszeichen oder Nummer, nur beim ersten Baustein eines Listenpunkts.
    pub marker: Option<String>,
    /// Steht in einem Zitat.
    pub quote: bool,
}

/// `base` ist die Adresse des Artikels, relative Links werden darüber aufgelöst.
pub fn parse(html: &str, base: &str) -> Vec<Block> {
    let doc = Html::parse_fragment(html);
    let mut b = Builder { base: Url::parse(base).ok(), ..Default::default() };
    b.children(doc.root_element(), &Span::default(), 0);
    b.flush(Role::Paragraph);
    b.blocks
}

enum Role {
    Paragraph,
    Heading(u8),
    Caption,
}

#[derive(Default)]
struct Builder {
    base: Option<Url>,
    blocks: Vec<Block>,
    spans: Vec<Span>,
    /// Offene Listen: `Some(n)` = nummeriert, `n` ist die nächste Nummer.
    lists: Vec<Option<i64>>,
    marker: Option<String>,
    quotes: usize,
}

impl Builder {
    fn children(&mut self, el: ElementRef, style: &Span, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        for node in el.children() {
            match node.value() {
                Node::Text(t) => self.text(t, style),
                Node::Element(_) => {
                    if let Some(el) = ElementRef::wrap(node) {
                        self.element(el, style, depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    fn element(&mut self, el: ElementRef, style: &Span, depth: usize) {
        let e = el.value();
        let mut style = style.clone();
        match e.name() {
            "script" | "style" | "head" | "title" | "noscript" | "template" | "svg" | "form" | "button" | "input"
            | "select" | "textarea" | "object" => {}
            "br" => self.line_break(&style),
            "hr" => {
                self.flush(Role::Paragraph);
                self.push(Kind::Rule);
            }
            "b" | "strong" => {
                style.bold = true;
                self.children(el, &style, depth);
            }
            "i" | "em" | "cite" => {
                style.italic = true;
                self.children(el, &style, depth);
            }
            "code" | "kbd" | "samp" | "tt" => {
                style.code = true;
                self.children(el, &style, depth);
            }
            "a" => {
                style.link = e.attr("href").and_then(|h| self.resolve(h)).or(style.link);
                self.children(el, &style, depth);
            }
            "img" => self.image(e, &style),
            "iframe" | "embed" | "video" | "audio" => self.media(el, &style),
            "pre" => {
                self.flush(Role::Paragraph);
                let code: String = el.text().collect();
                let code = code.trim_matches('\n').trim_end();
                if !code.is_empty() {
                    self.push(Kind::Code(code.replace('\t', "    ")));
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush(Role::Paragraph);
                self.children(el, &style, depth);
                self.flush(Role::Heading(e.name().as_bytes()[1] - b'0'));
            }
            "figcaption" | "caption" => {
                self.flush(Role::Paragraph);
                self.children(el, &style, depth);
                self.flush(Role::Caption);
            }
            "blockquote" => {
                self.flush(Role::Paragraph);
                self.quotes += 1;
                self.children(el, &style, depth);
                self.flush(Role::Paragraph);
                self.quotes -= 1;
            }
            "ul" | "ol" => {
                self.flush(Role::Paragraph);
                let start = e.attr("start").and_then(|s| s.parse().ok()).unwrap_or(1);
                self.lists.push((e.name() == "ol").then_some(start));
                self.children(el, &style, depth);
                self.flush(Role::Paragraph);
                self.lists.pop();
                self.marker = None;
            }
            "li" => {
                self.flush(Role::Paragraph);
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        let marker = format!("{n}.");
                        *n = n.saturating_add(1);
                        marker
                    }
                    _ => "•".into(),
                });
                self.children(el, &style, depth);
                self.flush(Role::Paragraph);
                self.marker = None;
            }
            // Tabellen: eine Zeile je Tabellenzeile, Zellen durch Striche getrennt.
            "td" | "th" => {
                if !self.spans.is_empty() {
                    self.text(" | ", &Span::default());
                }
                style.bold |= e.name() == "th";
                self.children(el, &style, depth);
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside" | "nav" | "figure"
            | "table" | "tr" | "dl" | "dt" | "dd" | "details" | "summary" | "address" | "center" => {
                self.flush(Role::Paragraph);
                self.children(el, &style, depth);
                self.flush(Role::Paragraph);
            }
            _ => self.children(el, &style, depth),
        }
    }

    /// Fügt Text an und fasst dabei Leerraum wie ein Browser zusammen.
    fn text(&mut self, text: &str, style: &Span) {
        // Manche Feeds kodieren doppelt (`&amp;uuml;`). In Code könnte das Absicht sein.
        let decoded = if style.code { text.to_string() } else { decode_entities(text) };
        let mut out = String::new();
        let mut space = self.spans.last().is_none_or(|s| s.text.ends_with([' ', '\n']));
        for c in decoded.chars() {
            if c.is_ascii_whitespace() {
                if !space {
                    out.push(' ');
                }
                space = true;
            } else {
                out.push(c);
                space = false;
            }
        }
        self.append(out, style);
    }

    fn append(&mut self, text: String, style: &Span) {
        if text.is_empty() {
            return;
        }
        let new = Span { text, ..style.clone() };
        if let Some(last) = self.spans.last_mut()
            && (last.bold, last.italic, last.code, &last.link) == (new.bold, new.italic, new.code, &new.link)
        {
            last.text.push_str(&new.text);
        } else {
            self.spans.push(new);
        }
    }

    fn line_break(&mut self, style: &Span) {
        if let Some(last) = self.spans.last_mut() {
            let len = last.text.trim_end_matches(' ').len();
            last.text.truncate(len);
            self.append("\n".into(), style);
        }
    }

    fn image(&mut self, e: &Element, style: &Span) {
        let size = |name| e.attr(name).and_then(|v| v.trim_end_matches("px").trim().parse::<u32>().ok());
        let smallest = size("width").into_iter().chain(size("height")).min();
        if smallest.is_some_and(|s| s <= PIXEL_SIZE) {
            return;
        }
        let alt = e.attr("alt").unwrap_or_default().trim().to_string();
        if size("width").is_some_and(|s| s <= INLINE_SIZE) && size("height").is_none_or(|s| s <= INLINE_SIZE) {
            return self.text(&alt, style);
        }
        // Nachladende Seiten verstecken die echte Adresse in data-Attributen.
        let srcset = |name| e.attr(name).and_then(largest_in_srcset);
        let source = [e.attr("data-src"), e.attr("data-lazy-src"), e.attr("data-original"), e.attr("src")]
            .into_iter()
            .chain([srcset("srcset"), srcset("data-srcset")])
            .flatten()
            .find_map(|s| self.resolve(s));
        if let Some(url) = source {
            self.flush(Role::Paragraph);
            self.push(Kind::Image { url, alt, link: style.link.clone() });
        }
    }

    /// Videos und Einbettungen lassen sich nicht abspielen, dafür steht ein Link.
    fn media(&mut self, el: ElementRef, style: &Span) {
        let e = el.value();
        let nested = || el.child_elements().find_map(|c| c.value().attr("src"));
        if let Some(url) = e.attr("src").or_else(nested).and_then(|s| self.resolve(s)) {
            self.flush(Role::Paragraph);
            let label = match e.name() {
                "video" => "▶ Video öffnen",
                "audio" => "▶ Audio öffnen",
                _ => "▶ Eingebetteten Inhalt öffnen",
            };
            self.append(label.into(), &Span { link: Some(url), ..style.clone() });
            self.flush(Role::Paragraph);
        }
    }

    /// Macht aus dem Attribut eine vollständige Webadresse, alles andere fällt weg.
    fn resolve(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        let url = match &self.base {
            Some(base) => base.join(href).ok()?,
            None => Url::parse(href).ok()?,
        };
        matches!(url.scheme(), "http" | "https").then(|| url.into())
    }

    fn flush(&mut self, role: Role) {
        let mut spans = std::mem::take(&mut self.spans);
        while let Some(last) = spans.last_mut() {
            let len = last.text.trim_end().len();
            last.text.truncate(len);
            if len > 0 {
                break;
            }
            spans.pop();
        }
        if spans.is_empty() {
            return;
        }
        self.push(match role {
            Role::Paragraph => Kind::Paragraph(spans),
            Role::Heading(n) => Kind::Heading(n, spans),
            Role::Caption => Kind::Caption(spans),
        });
    }

    fn push(&mut self, kind: Kind) {
        self.blocks.push(Block {
            kind,
            indent: self.lists.len().min(6) as u8,
            marker: self.marker.take(),
            quote: self.quotes > 0,
        });
    }
}

/// Adresse des breitesten Bildes aus einem `srcset`.
fn largest_in_srcset(srcset: &str) -> Option<&str> {
    srcset
        .split(", ")
        .filter_map(|entry| {
            let mut parts = entry.trim().trim_end_matches(',').split_ascii_whitespace();
            let url = parts.next()?;
            let size: f32 = parts.next().and_then(|d| d.trim_end_matches(['w', 'x']).parse().ok()).unwrap_or(1.0);
            Some((url, size))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(url, _)| url)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "https://blog.de/2026/artikel";

    /// Kurzschreibweise der Bausteine für die Vergleiche unten.
    fn dump(html: &str) -> Vec<String> {
        let text = |spans: &[Span]| {
            spans
                .iter()
                .map(|s| {
                    let mut t = s.text.clone();
                    for (on, sign) in [(s.bold, "*"), (s.italic, "_"), (s.code, "`")] {
                        if on {
                            t = format!("{sign}{t}{sign}");
                        }
                    }
                    s.link.as_ref().map_or(t.clone(), |l| format!("[{t}]({l})"))
                })
                .collect::<String>()
        };
        parse(html, BASE)
            .iter()
            .map(|b| {
                let kind = match &b.kind {
                    Kind::Paragraph(s) => text(s),
                    Kind::Heading(n, s) => format!("h{n} {}", text(s)),
                    Kind::Caption(s) => format!("caption {}", text(s)),
                    Kind::Code(c) => format!("code {c}"),
                    Kind::Image { url, alt, link } => format!("img {url} {alt} {}", link.as_deref().unwrap_or("-")),
                    Kind::Rule => "---".into(),
                };
                let marker = b.marker.as_ref().map(|m| format!("{m} ")).unwrap_or_default();
                format!("{}{}{marker}{kind}", if b.quote { "> " } else { "" }, "  ".repeat(b.indent as usize))
            })
            .collect()
    }

    #[test]
    fn text_and_links() {
        assert_eq!(
            dump("<h2>Titel</h2>\n<p>Ein  <b>fetter</b> <a href='/x?a=1&amp;b=2'>Link</a>.<br> Neue\nZeile</p>lose<hr>"),
            ["h2 Titel", "Ein *fetter* [Link](https://blog.de/x?a=1&b=2).\nNeue Zeile", "lose", "---"]
        );
        // Gefährliche und leere Ziele werden zu normalem Text.
        assert_eq!(dump("<a href='javascript:alert(1)'>a</a><a href='file:///c:/x'>b</a><a href='#n'>c</a>"), ["abc"]);
        assert_eq!(dump("f&amp;uuml;r <code>&amp;uuml;</code>"), ["für `&uuml;`"]);
        assert!(dump("<p> &nbsp; </p><script>x</script><style>y</style>").is_empty());
    }

    #[test]
    fn lists_quotes_code_tables() {
        assert_eq!(
            dump("<ul><li>a</li><li><p>b</p><p>c</p><ol start=3><li>d</li><li>e</li></ol></li></ul>z"),
            ["  • a", "  • b", "  c", "    3. d", "    4. e", "z"]
        );
        assert_eq!(dump("<blockquote><p>q</p></blockquote><p>r</p>"), ["> q", "r"]);
        assert_eq!(dump("<pre><code>fn x() {\n\ty\n}\n</code></pre>"), ["code fn x() {\n    y\n}"]);
        assert_eq!(dump("<table><tr><th>a</th><th>b</th></tr><tr><td>1</td><td>2</td></tr></table>"), ["*a* | *b*", "1 | 2"]);
    }

    #[test]
    fn images_and_media() {
        assert_eq!(
            dump("<figure><a href='/gross'><img src='data:image/gif;base64,x' data-src='b.png' alt='B'></a><figcaption>Text</figcaption></figure>"),
            ["img https://blog.de/2026/b.png B https://blog.de/gross", "caption Text"]
        );
        assert_eq!(dump("<img srcset='/s.jpg 300w, /l.jpg 1200w'>"), ["img https://blog.de/l.jpg  -"]);
        assert_eq!(dump("a<img src='/p.gif' width=1 height=1>b <img src='/s.png' width=16 alt=':)'>"), ["ab :)"]);
        assert_eq!(
            dump("<video><source src='/v.mp4'></video>"),
            ["[▶ Video öffnen](https://blog.de/v.mp4)"]
        );
    }

    #[test]
    fn survives_deep_nesting() {
        let html = "<div>".repeat(5000) + "x";
        assert!(parse(&html, "").len() <= 1);
    }
}
