//! Aufbereitung für die Artikelliste: Kurznamen, Anriss, Bündel zum selben Thema.

use crate::model::Story;
use crate::related::{plain_text, terms};
use crate::text::decode_entities;
use std::collections::{HashMap, HashSet};

/// So lang darf ein Blogname neben dem Artikel sein.
const NAME_LEN: usize = 12;
const TEASER_LEN: usize = 180;
/// Ein Thema besteht aus höchstens so vielen Wörtern.
const TOPIC_WORDS: usize = 3;
/// Wörter, die in einem Blognamen nichts aussagen.
const FILLER: &[&str] = &["news", "online", "blog", "blogs", "feed", "rss", "der", "die", "das", "the"];

/// Kürzt einen Blognamen: „heise online News“ → „heise“, „PCGameshardware: Computer“ → „PCG“.
pub fn short_name(title: &str) -> String {
    let title = decode_entities(title);
    let name = [" - ", " – ", " — ", " | ", ": "].iter().fold(title.as_str(), |t, sep| t.split(sep).next().unwrap_or(t));
    let name = name.trim();
    let name = [".de", ".com", ".net", ".org", ".at", ".ch"].iter().find_map(|tld| name.strip_suffix(tld)).unwrap_or(name);
    let all: Vec<&str> = name.split_whitespace().collect();
    let mut words: Vec<&str> = all.iter().copied().filter(|w| !FILLER.contains(&w.to_lowercase().as_str())).collect();
    if words.is_empty() {
        words = all;
    }
    let mut short = String::new();
    for word in &words {
        let space = usize::from(!short.is_empty());
        if short.chars().count() + space + word.chars().count() > NAME_LEN {
            break;
        }
        if space == 1 {
            short.push(' ');
        }
        short.push_str(word);
    }
    if !short.is_empty() {
        return short;
    }
    let word = words.first().copied().unwrap_or_default();
    let capitals: String = word.chars().filter(|c| c.is_uppercase()).collect();
    if (3..=5).contains(&capitals.chars().count()) {
        return capitals;
    }
    word.chars().take(NAME_LEN - 1).chain(['…']).collect()
}

/// Textanfang als Mini-Zusammenfassung, ohne wiederholten Titel. Leer, wenn der Feed keinen Text liefert.
pub fn teaser(title: &str, content: &str) -> String {
    let tidy = |s: &str| s.replace(['\u{ad}', '\u{200b}'], "").split_whitespace().collect::<Vec<_>>().join(" ");
    let text = tidy(&plain_text(content));
    let title = tidy(&decode_entities(title));
    // „Titel sind schnell gemacht“ ist ein Satz, da gehört der Titel dazu.
    let repeated = |rest: &&str| !title.is_empty() && !rest.trim_start().starts_with(char::is_lowercase);
    let text = text.strip_prefix(&title).filter(repeated).unwrap_or(&text);
    let text = text.trim_start_matches(|c: char| !c.is_alphanumeric() && !"„“\"»«(".contains(c));
    match text.char_indices().nth(TEASER_LEN) {
        None => text.to_string(),
        Some((end, _)) => {
            let cut = text[..end].rfind(' ').unwrap_or(end);
            format!("{} …", text[..cut].trim_end_matches([',', ';', ':', ' ']))
        }
    }
}

/// Mehrere Artikel zum selben Thema.
#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    /// Wörter, die in mehreren Titeln vorkommen, z. B. „Telekom · KI-Gigafabrik“.
    pub topic: String,
    /// Die weiteren Artikel, ohne den ersten.
    pub members: Vec<Story>,
    /// IDs der Blogs, die berichten, jeder einmal.
    pub feeds: Vec<String>,
}

/// Erste Artikel in der Reihenfolge der Liste und die Bündel je ID des ersten Artikels.
pub type Bundled = (Vec<Story>, HashMap<String, Bundle>);

/// Fasst Artikel zum selben Thema zusammen. Der erste in der Liste steht für das Bündel, die
/// anderen müssen ihm direkt ähneln – so entstehen keine Ketten über mehrere Themen.
pub fn bundle(stories: Vec<Story>, similar: &HashMap<String, Vec<String>>) -> Bundled {
    let index: HashMap<String, usize> = stories.iter().enumerate().map(|(i, s)| (s.id.clone(), i)).collect();
    let mut rest: Vec<Option<Story>> = stories.into_iter().map(Some).collect();
    let mut heads = Vec::new();
    let mut bundles = HashMap::new();
    for i in 0..rest.len() {
        let Some(head) = rest[i].take() else { continue };
        let others = similar.get(&head.id).into_iter().flatten();
        let mut found: Vec<usize> = others.filter_map(|id| index.get(id).copied()).collect();
        found.sort_unstable();
        let members: Vec<Story> = found.into_iter().filter_map(|j| rest[j].take()).collect();
        if !members.is_empty() {
            let mut feeds: Vec<String> = Vec::new();
            for s in std::iter::once(&head).chain(&members) {
                if !feeds.contains(&s.feed_id) {
                    feeds.push(s.feed_id.clone());
                }
            }
            bundles.insert(head.id.clone(), Bundle { topic: topic(&head, &members), members, feeds });
        }
        heads.push(head);
    }
    (heads, bundles)
}

/// So weit vor dem Zeitraum eines Überblicks können Berichte zum selben Thema liegen.
pub const OVERVIEW_MARGIN: i64 = crate::related::TOPIC_WINDOW;

/// Überblick: nur Themen, über die mehrere Blogs berichten, die mit den meisten Blogs zuerst.
/// Ein Thema fällt weg, wenn `keep` für keinen seiner Artikel gilt oder alle vor `since` erschienen sind.
/// Ältere Berichte bis `OVERVIEW_MARGIN` davor sollten in `stories` stehen, sie zählen mit.
pub fn overview(
    stories: Vec<Story>,
    similar: &HashMap<String, Vec<String>>,
    since: i64,
    keep: impl Fn(&Story) -> bool,
) -> Bundled {
    // Für ein Thema steht der Artikel, der den meisten anderen Blogs ähnelt, bei Gleichstand der neueste.
    let feed_of: HashMap<&str, &str> = stories.iter().map(|s| (s.id.as_str(), s.feed_id.as_str())).collect();
    let blogs = |s: &Story| {
        let others = similar.get(&s.id).into_iter().flatten();
        others.filter_map(|id| feed_of.get(id.as_str())).collect::<HashSet<_>>().len()
    };
    let mut order: Vec<(usize, i64, usize)> =
        stories.iter().enumerate().map(|(i, s)| (blogs(s), s.published, i)).collect();
    order.sort_by_key(|&(blogs, published, i)| (std::cmp::Reverse((blogs, published)), i));
    let mut stories: Vec<Option<Story>> = stories.into_iter().map(Some).collect();
    let stories = order.into_iter().filter_map(|(_, _, i)| stories[i].take()).collect();

    let (mut heads, mut bundles) = bundle(stories, similar);
    heads.retain(|h| {
        bundles.get(&h.id).is_some_and(|b| {
            let mut all = std::iter::once(h).chain(&b.members);
            b.feeds.len() > 1 && all.clone().any(&keep) && all.any(|s| s.published >= since)
        })
    });
    // Vorne steht ein Bericht aus dem Zeitraum, nicht einer von davor.
    for head in heads.iter_mut().filter(|h| h.published < since) {
        let Some(mut b) = bundles.remove(&head.id) else { continue };
        if let Some(newest) = b.members.iter_mut().max_by_key(|s| s.published) {
            std::mem::swap(head, newest);
            b.topic = topic(head, &b.members);
        }
        bundles.insert(head.id.clone(), b);
    }
    let shown: HashSet<&str> = heads.iter().map(|h| h.id.as_str()).collect();
    bundles.retain(|id, _| shown.contains(id.as_str()));
    bundles.values_mut().for_each(|b| b.members.sort_by_key(|s| std::cmp::Reverse(s.published)));
    heads.sort_by_key(|h| {
        let b = &bundles[&h.id];
        let latest = b.members.iter().map(|s| s.published).chain([h.published]).max();
        std::cmp::Reverse((b.feeds.len(), latest))
    });
    (heads, bundles)
}

/// Wörter aus dem Titel des ersten Artikels, die auch in anderen Titeln stehen, häufigste zuerst.
fn topic(head: &Story, members: &[Story]) -> String {
    let title = |s: &Story| decode_entities(&s.title).replace('\u{ad}', "");
    let others: Vec<HashSet<String>> = members.iter().map(|s| terms(&title(s)).collect()).collect();
    let head = title(head);
    let mut seen = HashSet::new();
    let mut words: Vec<(usize, &str)> = Vec::new();
    for word in head.split_whitespace() {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        let own: Vec<String> = terms(word).collect();
        let hits = own.iter().map(|t| others.iter().filter(|o| o.contains(t)).count()).max().unwrap_or(0);
        // Nur Hauptwörter, Namen und Zahlen taugen als Thema.
        let telling = word.chars().next().is_some_and(|c| c.is_uppercase() || c.is_numeric());
        if hits > 0 && telling && own.into_iter().all(|t| seen.insert(t)) {
            words.push((hits, word));
        }
    }
    words.sort_by_key(|(hits, _)| std::cmp::Reverse(*hits));
    words.iter().take(TOPIC_WORDS).map(|(_, w)| *w).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn story(id: &str, title: &str) -> Story {
        Story {
            id: id.into(),
            feed_id: id.into(),
            title: title.into(),
            author: String::new(),
            url: String::new(),
            content: String::new(),
            tags: vec![],
            published: 0,
            score: 0,
            read: false,
            starred: false,
            snoozed_until: None,
        }
    }

    #[test]
    fn shortens_blog_names() {
        for (long, short) in [
            ("Golem.de", "Golem"),
            ("heise online News", "heise"),
            ("Caschys Blog", "Caschys"),
            ("ComputerBase", "ComputerBase"),
            ("PCGameshardware: Computer, IT-Technik", "PCG"),
            ("GameStar - News", "GameStar"),
            ("News", "News"),
            ("Donaudampfschifffahrt", "Donaudampfs…"),
        ] {
            assert_eq!(short_name(long), short);
        }
    }

    #[test]
    fn teaser_is_plain_and_skips_title() {
        assert_eq!(teaser("Neuer Mac", "<h1>Neuer Mac</h1><p>Apple hat&nbsp;ihn vor\u{ad}gestellt.</p>"), "Apple hat ihn vorgestellt.");
        assert_eq!(teaser("Bällchen", "Bällchen sind schnell gemacht."), "Bällchen sind schnell gemacht.");
        assert_eq!(teaser("A", ""), "");
        let long = teaser("A", &"Wort ".repeat(100));
        assert!(long.ends_with("Wort …") && long.chars().count() <= TEASER_LEN + 2, "{long}");
    }

    #[test]
    fn bundles_without_chains() {
        let stories = vec![
            story("a", "Telekom plant KI-Gigafabrik in Bayern"),
            story("x", "Anderes Thema"),
            story("b", "KI-Gigafabrik: Telekom baut bei Schweinfurt"),
            story("c", "Schweinfurt feiert"),
        ];
        // a–b und b–c ähneln sich, a–c nicht.
        let pairs = [("a", vec!["b"]), ("b", vec!["a", "c"]), ("c", vec!["b"])];
        let pairs = pairs.into_iter().map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect())).collect();
        let (heads, bundles) = bundle(stories, &pairs);
        assert_eq!(heads.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["a", "x", "c"]);
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles["a"].members[0].id, "b");
        assert_eq!(bundles["a"].topic, "Telekom · KI-Gigafabrik");
        assert_eq!(bundles["a"].feeds, ["a", "b"]);
    }

    #[test]
    fn overview_ranks_topics_by_blogs() {
        let at = |id: &str, published, read| Story { published, read, ..story(id, id) };
        // „m“ verbindet drei Blogs, ist aber nicht der neueste. „p“ und „q“ sind neuer, aber nur zu zweit.
        let list = || {
            vec![at("p", 90, true), at("q", 80, true), at("n", 70, false), at("m", 60, true), at("o", 50, true), at("x", 99, false)]
        };
        let pairs = [("m", vec!["n", "o"]), ("n", vec!["m"]), ("o", vec!["m"]), ("p", vec!["q"]), ("q", vec!["p"])];
        let pairs = pairs.into_iter().map(|(k, v)| (k.to_string(), v.into_iter().map(String::from).collect())).collect();
        let ids = |list: &[Story]| list.iter().map(|s| s.id.as_str()).collect::<String>();
        let (heads, bundles) = overview(list(), &pairs, 0, |_| true);
        assert_eq!((ids(&heads).as_str(), bundles.len()), ("mp", 2));
        assert_eq!((ids(&bundles["m"].members).as_str(), bundles["m"].feeds.len()), ("no", 3));
        // Ganz gelesene Themen fallen weg, halb gelesene nicht.
        let (heads, bundles) = overview(list(), &pairs, 0, |s| !s.read);
        assert_eq!((ids(&heads).as_str(), bundles.len()), ("m", 1));
        // Ab 65: „m“ und „o“ sind älter, zählen aber mit. Vorne steht der Bericht aus dem Zeitraum.
        let (heads, bundles) = overview(list(), &pairs, 65, |s| !s.read);
        assert_eq!((ids(&heads).as_str(), ids(&bundles["n"].members).as_str()), ("n", "mo"));
        assert_eq!(bundles["n"].feeds.len(), 3);
        // Ganz vor dem Zeitraum: kein Thema.
        assert!(overview(list(), &pairs, 75, |s| !s.read).0.is_empty());
    }
}
