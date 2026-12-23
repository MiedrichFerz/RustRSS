//! Erkennt doppelte Artikel (Updates, Mehrfachveröffentlichungen) und Artikel
//! verschiedener Blogs zum selben Thema.
//!
//! Alles läuft lokal: Aus Titel und Textanfang entsteht je Artikel ein Vektor
//! seiner kennzeichnenden Wörter (TF-IDF), ähnliche Vektoren = ähnliches Thema.

use crate::text::decode_entities;
use std::collections::{HashMap, HashSet, VecDeque};

const DAY: i64 = 86_400;
/// Updates unter derselben Adresse erscheinen höchstens so viel später.
const UPDATE_WINDOW: i64 = 21 * DAY;
/// Gleicher Titel auf derselben Seite, aber andere Adresse.
const REPOST_WINDOW: i64 = 3 * DAY;
/// Berichte zum selben Thema liegen höchstens so weit auseinander.
pub(crate) const TOPIC_WINDOW: i64 = 3 * DAY;
/// Ab dieser Übereinstimmung (0–1) gelten Artikel als ähnlich.
pub const SIMILAR: f32 = 0.30;
/// So viele kennzeichnende Wörter zählen je Artikel.
const MAX_TERMS: usize = 40;
const MAX_TEXT: usize = 1500;
/// Höchstens so viele ähnliche Artikel je Artikel.
const MAX_SIMILAR: usize = 8;

/// Was die Erkennung von einem Artikel braucht.
#[derive(Debug, Clone)]
pub struct Doc {
    pub id: String,
    pub feed_id: String,
    pub title: String,
    pub url: String,
    pub content: String,
    pub published: i64,
}

#[derive(Debug, Default)]
pub struct Relations {
    /// (ältere Fassung, neueste Fassung)
    pub outdated: Vec<(String, String)>,
    /// (Artikel, ähnlicher Artikel, Übereinstimmung), in beide Richtungen
    pub similar: Vec<(String, String, f32)>,
}

pub fn analyze(mut docs: Vec<Doc>) -> Relations {
    // Neueste zuerst; die ID macht die Reihenfolge eindeutig.
    docs.sort_by(|a, b| b.published.cmp(&a.published).then_with(|| a.id.cmp(&b.id)));
    let titles: Vec<HashSet<String>> = docs.iter().map(|d| terms(&decode_entities(&d.title)).collect()).collect();
    let newest = find_outdated(&docs, &titles);
    let outdated = newest
        .iter()
        .enumerate()
        .filter(|(old, new)| old != *new)
        .map(|(old, new)| (docs[old].id.clone(), docs[*new].id.clone()))
        .collect();
    let current: Vec<usize> = (0..docs.len()).filter(|&i| newest[i] == i).collect();
    Relations { outdated, similar: find_similar(&docs, &current) }
}

/// Gibt zu jedem Artikel den Index seiner neuesten Fassung zurück.
fn find_outdated(docs: &[Doc], titles: &[HashSet<String>]) -> Vec<usize> {
    let mut newest: Vec<usize> = (0..docs.len()).collect();
    let mut by_url: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_title: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, d) in docs.iter().enumerate() {
        let url = canonical_url(&d.url);
        let site = url.split('/').next().unwrap_or_default().to_string();
        let mut words: Vec<_> = titles[i].iter().cloned().collect();
        words.sort();
        let same_url = by_url.get(&url).into_iter().flatten().find(|&&j| {
            // Manche Feeds verlinken immer dieselbe Übersichtsseite, deshalb
            // müssen auch die Titel etwas gemeinsam haben.
            docs[j].published - d.published <= UPDATE_WINDOW
                && (titles[i].intersection(&titles[j]).count() >= 2 || titles[i] == titles[j])
        });
        let key = (site, words.join(" "));
        let same_title =
            by_title.get(&key).into_iter().flatten().find(|&&j| docs[j].published - d.published <= REPOST_WINDOW);
        if let Some(&j) = same_url.or(same_title) {
            newest[i] = newest[j];
        }
        if !url.is_empty() {
            by_url.entry(url).or_default().push(i);
        }
        // Kurze Titel wie „Fundstücke der Woche“ wiederholen sich ohne Zusammenhang.
        if words.len() >= 4 {
            by_title.entry(key).or_default().push(i);
        }
    }
    newest
}

fn find_similar(docs: &[Doc], current: &[usize]) -> Vec<(String, String, f32)> {
    let counts: Vec<HashMap<String, f32>> = current
        .iter()
        .map(|&i| {
            let mut tf: HashMap<String, f32> = HashMap::new();
            for t in terms(&plain_text(&docs[i].content)) {
                *tf.entry(t).or_default() += 1.0;
            }
            tf.values_mut().for_each(|n| *n = n.sqrt());
            for t in terms(&decode_entities(&docs[i].title)) {
                *tf.entry(t).or_default() += 3.0;
            }
            tf
        })
        .collect();
    let mut df: HashMap<&str, f32> = HashMap::new();
    for t in counts.iter().flat_map(|c| c.keys()) {
        *df.entry(t).or_default() += 1.0;
    }
    let total = current.len() as f32;
    let vectors: Vec<Vec<(&str, f32)>> = counts
        .iter()
        .map(|c| {
            let mut v: Vec<(&str, f32)> =
                c.iter().map(|(t, n)| (t.as_str(), n * ((1.0 + total) / df[t.as_str()]).ln())).collect();
            v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            v.truncate(MAX_TERMS);
            let norm = v.iter().map(|(_, w)| w * w).sum::<f32>().sqrt().max(f32::EPSILON);
            v.iter_mut().for_each(|(_, w)| *w /= norm);
            v
        })
        .collect();

    // `current` ist nach Zeit sortiert: Der Index je Wort enthält nur Artikel im Zeitfenster.
    let mut index: HashMap<&str, VecDeque<(usize, f32)>> = HashMap::new();
    let mut matches: Vec<Vec<(usize, f32)>> = vec![Vec::new(); current.len()];
    for (n, vector) in vectors.iter().enumerate() {
        let doc = &docs[current[n]];
        let mut scores: HashMap<usize, (f32, u32)> = HashMap::new();
        for &(term, weight) in vector {
            let list = index.entry(term).or_default();
            while list.front().is_some_and(|&(m, _)| docs[current[m]].published - doc.published > TOPIC_WINDOW) {
                list.pop_front();
            }
            for &(m, other) in list.iter() {
                let s = scores.entry(m).or_default();
                s.0 += weight * other;
                s.1 += 1;
            }
            list.push_back((n, weight));
        }
        for (m, (score, shared)) in scores {
            // Ein einzelnes gemeinsames Wort ist noch kein gemeinsames Thema.
            if score >= SIMILAR && shared >= 3 && docs[current[m]].feed_id != doc.feed_id {
                matches[n].push((m, score));
                matches[m].push((n, score));
            }
        }
    }
    let mut out = Vec::new();
    for (n, mut list) in matches.into_iter().enumerate() {
        list.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (m, score) in list.into_iter().take(MAX_SIMILAR) {
            out.push((docs[current[n]].id.clone(), docs[current[m]].id.clone(), score));
        }
    }
    out
}

/// Adresse ohne Protokoll, `www.`, Anker und Zählparameter.
fn canonical_url(url: &str) -> String {
    let url = url.trim().split('#').next().unwrap_or_default();
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let path = path.split_once("://").map_or(path, |(_, rest)| rest);
    let path = path.strip_prefix("www.").unwrap_or(path).trim_end_matches('/');
    let tracking = ["utm_", "wt_mc", "wt.", "fbclid", "gclid", "ref", "source", "from", "xtor", "cid"];
    let query: Vec<_> = query
        .split('&')
        .filter(|p| !p.is_empty() && !tracking.iter().any(|t| p.to_ascii_lowercase().starts_with(t)))
        .collect();
    if query.is_empty() { path.into() } else { format!("{path}?{}", query.join("&")) }
}

/// Textanfang ohne HTML-Tags.
pub(crate) fn plain_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut chars = 0;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => {
                out.push(c);
                chars += 1;
                if chars >= MAX_TEXT {
                    break;
                }
            }
            _ => {}
        }
    }
    // Zweimal, weil manche Feeds doppelt kodieren.
    decode_entities(&decode_entities(&out))
}

/// Bedeutungstragende Wörter, klein geschrieben und grob auf den Stamm gekürzt.
pub(crate) fn terms(text: &str) -> impl Iterator<Item = String> {
    let clean = text.to_lowercase().replace(['\u{ad}', '\u{200b}'], "");
    let words: Vec<String> = clean
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 || w.chars().any(|c| c.is_ascii_digit()))
        .filter(|w| !STOPWORDS.contains(w))
        .map(stem)
        .collect();
    words.into_iter()
}

fn stem(word: &str) -> String {
    for suffix in ["ern", "en", "er", "es", "em", "e", "s", "n"] {
        if let Some(s) = word.strip_suffix(suffix)
            && s.chars().count() >= 4
        {
            return s.into();
        }
    }
    word.into()
}

/// Häufige Wörter ohne Thema, dazu typische Zusätze von Nachrichtenseiten.
#[rustfmt::skip]
const STOPWORDS: &[&str] = &[
    "der", "die", "das", "den", "dem", "des", "ein", "eine", "einen", "einem", "einer", "eines", "und", "oder",
    "aber", "auch", "auf", "aus", "bei", "beim", "bis", "für", "mit", "nach", "nicht", "noch", "nur", "ohne", "sich",
    "sie", "sind", "ist", "war", "waren", "wird", "werden", "wurde", "wurden", "worden", "über", "unter", "vom",
    "von", "vor", "wie", "wir", "zum", "zur", "als", "also", "alle", "allem", "allen", "aller", "alles", "dass",
    "dazu", "dabei", "damit", "dann", "doch", "durch", "hat", "haben", "hatte", "hatten", "ihr", "ihre", "ihren",
    "ihrem", "ihrer", "ich", "man", "mehr", "sehr", "sein", "seine", "seinen", "seiner", "seit", "soll", "sollen",
    "sowie", "kann", "können", "könnte", "muss", "müssen", "will", "wollen", "was", "wenn", "wer", "wieder", "wo",
    "zwischen", "diese", "dieser", "dieses", "diesem", "diesen", "jetzt", "hier", "immer", "schon", "gibt", "geht",
    "macht", "neue", "neuen", "neuer", "neues", "neu", "euch", "ihnen", "uns", "unter", "viele", "vielen", "weil",
    "weiter", "weitere", "weiteren", "während", "gegen", "heute", "ersten", "erste", "zwei", "drei", "jahr", "jahre",
    "jahren", "laut", "etwa", "rund", "bereits", "sogar", "the", "and", "for", "with", "that", "this", "from", "are",
    "you", "your", "has", "have", "was", "not", "but", "all", "can", "its", "will", "how", "new", "more", "now",
    "update", "news", "anzeige", "artikel", "beitrag", "bild", "bilder", "quelle", "weiterlesen", "lesen", "kommentare",
    "https", "http", "www", "com", "html",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(id: &str, feed: &str, title: &str, url: &str, hours_ago: i64) -> Doc {
        Doc {
            id: id.into(),
            feed_id: feed.into(),
            title: title.into(),
            url: url.into(),
            content: String::new(),
            published: 100 * DAY - hours_ago * 3600,
        }
    }

    #[test]
    fn finds_updates_but_not_podcast_episodes() {
        let r = analyze(vec![
            doc("v1", "cb", "Xbox-Ausfall: Anmeldung gestört", "https://www.cb.de/xbox.1/", 9),
            doc("v3", "cb", "Xbox-Ausfall: Anmeldung läuft (Update 2)", "https://cb.de/xbox.1?utm_source=rss", 1),
            doc("v2", "cb", "Xbox-Ausfall: Anmeldung gestört (Update)", "https://www.cb.de/xbox.1/", 5),
            doc("p1", "pod", "Gebrauchte Grafikkarte kaufen", "https://gs.de/podcast", 5),
            doc("p2", "pod", "Warum City-Builder so gut sind", "https://gs.de/podcast", 30),
            doc("n1", "news", "Gebrauchte Grafikkarte kaufen? Diese Tricks kennen", "https://gs.de/videos/1", 6),
            doc("n2", "pod2", "Gebrauchte Grafikkarte kaufen? Diese Tricks kennen", "https://gs.de/podcast2", 5),
        ]);
        let mut pairs: Vec<_> = r.outdated.iter().map(|(a, b)| format!("{a}>{b}")).collect();
        pairs.sort();
        assert_eq!(pairs, ["n1>n2", "v1>v3", "v2>v3"]);
    }

    #[test]
    fn finds_same_topic_in_other_feeds() {
        let mut docs: Vec<Doc> = (0..40)
            .map(|i| doc(&format!("x{i}"), "a", &format!("Meldung{i} Thema{i} Nummer{i}"), &format!("https://a.de/{i}"), i))
            .collect();
        docs.push(doc("a", "a", "Xbox-Ausfall: Anmeldung und Spiele gestört", "https://a.de/xbox", 2));
        docs.push(doc("b", "b", "Störung: Xbox-Anmeldung und viele Spiele betroffen", "https://b.de/1", 4));
        docs.push(doc("old", "b", "Xbox-Ausfall: Anmeldung und Spiele gestört", "https://b.de/2", 200));
        let r = analyze(docs);
        let mut pairs: Vec<_> = r.similar.iter().map(|(a, b, _)| format!("{a}~{b}")).collect();
        pairs.sort();
        assert_eq!(pairs, ["a~b", "b~a"]);
    }
}
