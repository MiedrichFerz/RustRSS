//! Regeln: Artikel nach Wörtern in Titel und Schlagwörtern ausblenden, hervorheben oder merken.

use crate::text::decode_entities;

/// Was mit passenden Artikeln geschieht.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effect {
    /// Aus den Listen ausblenden. Ältere Versionen kannten nur das.
    #[default]
    Mute,
    /// In der Liste farbig hervorheben.
    Highlight,
    /// Neue Artikel automatisch merken.
    Star,
}

impl Effect {
    pub const ALL: [Effect; 3] = [Effect::Mute, Effect::Highlight, Effect::Star];

    pub fn as_str(self) -> &'static str {
        match self {
            Effect::Mute => "mute",
            Effect::Highlight => "highlight",
            Effect::Star => "star",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.as_str() == s)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: i64,
    pub text: String,
    /// `None` = gilt für alle Blogs.
    pub feed_id: Option<String>,
    pub effect: Effect,
}

/// Eine Regel ohne die Nummer, die nur in der jeweiligen Datenbank gilt.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WordRule {
    pub text: String,
    pub feed_id: Option<String>,
    #[serde(default)]
    pub effect: Effect,
}

impl WordRule {
    pub fn same(&self, other: &WordRule) -> bool {
        self.effect == other.effect
            && self.feed_id == other.feed_id
            && self.text.eq_ignore_ascii_case(&other.text)
    }

    pub fn is_in(&self, list: &[WordRule]) -> bool {
        list.iter().any(|m| m.same(self))
    }
}

/// Gemeinsamer Stand der Regeln auf dem Homeserver.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SharedRules {
    /// Kennung der Server-Datenbank. Nach einer Neueinrichtung ist sie anders, und ein
    /// leerer Server heißt dann nicht „alles gelöscht“.
    pub store: String,
    pub rules: Vec<WordRule>,
}

/// Was ein Gerät zum Abgleich schickt.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RuleSync {
    /// Stand nach dem letzten Abgleich. Der Vergleich mit `rules` zeigt, was neu und was gelöscht ist.
    pub base: SharedRules,
    pub rules: Vec<WordRule>,
}

/// Vorbereitete Regel, damit der Vergleich mit vielen Artikeln schnell ist.
pub struct Matcher {
    needle: String,
    feed_id: Option<String>,
}

impl Matcher {
    /// `None`, wenn der Text keinen Buchstaben und keine Ziffer enthält.
    pub fn new(text: &str, feed_id: Option<&str>) -> Option<Self> {
        let needle = normalize(text);
        needle.contains(char::is_alphanumeric).then(|| Self { needle, feed_id: feed_id.map(Into::into) })
    }

    pub fn matches(&self, feed_id: &str, title: &str, tags: &str) -> bool {
        self.feed_id.as_deref().is_none_or(|f| f == feed_id)
            && (contains(&normalize(title), &self.needle) || contains(&normalize(tags), &self.needle))
    }
}

/// Klein geschrieben, ohne Trennstellen, mit einfachen Leerzeichen.
fn normalize(text: &str) -> String {
    let text = decode_entities(text).to_lowercase().replace(['\u{ad}', '\u{200b}'], "");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Sucht ab einem Wortanfang: „auto“ trifft „Autos“, aber nicht „Restaurantautor“.
/// Kurze Wörter wie „KI“ müssen ganz übereinstimmen, sonst träfen sie auch „Kino“.
fn contains(text: &str, needle: &str) -> bool {
    let whole = needle.chars().count() <= 3;
    let word_char = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    text.match_indices(needle).any(|(at, _)| {
        let starts = !word_char(needle.chars().next()) || !word_char(text[..at].chars().next_back());
        let end = at + needle.len();
        let ends = !whole || !word_char(needle.chars().next_back()) || !word_char(text[end..].chars().next());
        starts && ends
    })
}

/// Vorschläge zum Antippen: der Vorspann des Titels („Anzeige:“, „heise+ |“) und die Schlagwörter.
pub fn suggestions(title: &str, tags: &[String]) -> Vec<String> {
    let title = decode_entities(title).replace('\u{ad}', "");
    // Der Doppelpunkt bleibt dran, sonst träfe „Anzeige“ auch „Anzeigetafel“.
    let lead = match title.split_once(" | ") {
        Some((lead, _)) => Some(lead.trim().to_string()),
        None => title.split_once(": ").map(|(lead, _)| format!("{}:", lead.trim())),
    };
    let mut out: Vec<String> = lead.filter(|l| l.chars().count() <= 40).into_iter().collect();
    for tag in tags {
        if out.len() < 6 && !out.iter().any(|o| o.eq_ignore_ascii_case(tag)) {
            out.push(tag.clone());
        }
    }
    out.retain(|s| Matcher::new(s, None).is_some());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(rule: &str, title: &str) -> bool {
        Matcher::new(rule, None).unwrap().matches("f", title, "Hardware, Künstliche Intelligenz")
    }

    #[test]
    fn matches_words_not_fragments() {
        assert!(hit("anzeige:", "Anzeige: Lego zum Bestpreis"));
        assert!(hit("heise+", "heise+ | Lean im Test"));
        assert!(!hit("heise+", "heise online"));
        assert!(hit("(g+)", "(g+) Open Source im Mobilfunk"));
        assert!(hit("KI", "Neue KI-Modelle") && !hit("KI", "Kinofilm") && !hit("KI", "Loki"));
        assert!(hit("Auto", "Die Autos von morgen") && !hit("Auto", "Restaurantautor"));
        assert!(hit("Grafikkarte", "Neue Gra\u{ad}fikkarten &amp; mehr"));
        assert!(hit("künstliche intelligenz", "Ohne Bezug im Titel"));
        assert!(Matcher::new(" : ", None).is_none());
    }

    #[test]
    fn limits_rule_to_one_blog() {
        let m = Matcher::new("Anzeige", Some("golem")).unwrap();
        assert!(m.matches("golem", "Anzeige: X", "") && !m.matches("heise", "Anzeige: X", ""));
    }

    #[test]
    fn suggests_lead_and_tags() {
        let tags = ["apple".to_string(), "Mac".to_string()];
        assert_eq!(suggestions("Apple: Neuer Mac", &tags), ["Apple:", "apple", "Mac"]);
        assert_eq!(suggestions("heise+ | Lean: Beweise", &[]), ["heise+"]);
        assert!(suggestions("Ohne Vorspann", &[]).is_empty());
    }
}
