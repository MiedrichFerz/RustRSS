//! Gebündelte Themen in der Artikelliste. Zugeklappt steht nur der erste Artikel in der Liste,
//! aufgeklappt folgen ihm die anderen.

use reader_core::digest::{Bundle, Bundled};
use reader_core::Story;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Bundles {
    /// Bündel nach ID des ersten Artikels. Aufgeklappt sind die `members` in die Liste umgezogen.
    heads: HashMap<String, Bundle>,
    /// Zugehöriger erster Artikel je weiterem Artikel.
    head_of: HashMap<String, String>,
    open: HashSet<String>,
}

impl Bundles {
    /// Übernimmt eine frisch gebündelte Liste. Aufgeklapptes bleibt offen, ebenso das Bündel von `keep`.
    pub fn arrange(&mut self, (mut list, heads): Bundled, keep: Option<&str>) -> Vec<Story> {
        let was_open = std::mem::take(&mut self.open);
        self.head_of = heads
            .iter()
            .flat_map(|(head, b)| b.members.iter().map(|m| (m.id.clone(), head.clone())))
            .collect();
        self.heads = heads;
        let keep = keep.and_then(|id| self.head_of.get(id)).cloned();
        for id in was_open.into_iter().chain(keep) {
            if self.heads.contains_key(&id) && !self.open.contains(&id) {
                self.toggle(&id, &mut list);
            }
        }
        list
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Klappt das Bündel auf oder zu, zu dem der Artikel gehört. `false`, wenn er allein steht.
    pub fn toggle(&mut self, id: &str, list: &mut Vec<Story>) -> bool {
        let head = self.head_of.get(id).cloned().unwrap_or_else(|| id.to_string());
        let (Some(bundle), Some(pos)) = (self.heads.get_mut(&head), list.iter().position(|s| s.id == head)) else {
            return false;
        };
        if self.open.remove(&head) {
            let head_of = &self.head_of;
            bundle.members = list.extract_if(.., |s| head_of.get(&s.id) == Some(&head)).collect();
        } else {
            list.splice(pos + 1..pos + 1, std::mem::take(&mut bundle.members));
            self.open.insert(head);
        }
        true
    }

    /// Erste Artikel aller Bündel, die gerade auf- (`open`) oder zugeklappt sind.
    pub fn heads(&self, open: bool) -> Vec<String> {
        self.heads.keys().filter(|h| self.open.contains(*h) == open).cloned().collect()
    }

    pub fn is_open(&self, head: &str) -> bool {
        self.open.contains(head)
    }

    pub fn is_member(&self, id: &str) -> bool {
        self.head_of.contains_key(id)
    }

    /// Erster Artikel des Bündels, zu dem der Artikel gehört.
    pub fn head<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        self.head_of.get(id).map(String::as_str).or_else(|| self.heads.contains_key(id).then_some(id))
    }

    /// Alle Artikel eines Bündels.
    pub fn ids(&self, head: &str) -> Vec<String> {
        let members = self.head_of.iter().filter(|(_, h)| *h == head).map(|(id, _)| id.clone());
        members.chain([head.to_string()]).collect()
    }

    /// Thema und Zahl der weiteren Artikel, wenn dieser für ein Bündel steht.
    pub fn info(&self, head: &str) -> Option<(&str, usize)> {
        let bundle = self.heads.get(head)?;
        Some((&bundle.topic, self.head_of.values().filter(|h| *h == head).count()))
    }

    /// Weitere Artikel, die zugeklappt unter diesem stehen.
    pub fn folded(&self, head: &str) -> &[Story] {
        self.heads.get(head).map_or(&[], |b| &b.members)
    }

    /// IDs der Blogs, die über das Thema berichten.
    pub fn feeds(&self, head: &str) -> &[String] {
        self.heads.get(head).map_or(&[], |b| &b.feeds)
    }

    /// Artikel, die gerade zugeklappt und damit nicht in der Liste sind.
    pub fn hidden(&mut self) -> impl Iterator<Item = &mut Story> {
        self.heads.values_mut().flat_map(|b| &mut b.members)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reader_core::digest::bundle;

    fn story(id: &str) -> Story {
        Story {
            id: id.into(),
            feed_id: id.into(),
            title: "T".into(),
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

    fn ids(list: &[Story]) -> String {
        list.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn folds_and_unfolds() {
        let similar = HashMap::from([("a".to_string(), vec!["c".to_string(), "d".to_string()])]);
        let all = || bundle(["a", "b", "c", "d"].map(story).to_vec(), &similar);
        let mut b = Bundles::default();
        let mut list = b.arrange(all(), None);
        assert_eq!((ids(&list).as_str(), b.info("a").unwrap().1, b.hidden().count()), ("ab", 2, 2));
        assert!(b.toggle("a", &mut list) && b.is_open("a"));
        assert_eq!((ids(&list).as_str(), b.info("a").unwrap().1, b.hidden().count()), ("acdb", 2, 0));
        assert!(!b.toggle("b", &mut list));
        assert_eq!((b.heads(true), b.heads(false)), (vec!["a".to_string()], vec![]));
        // Nach dem Neuladen bleibt es offen, Zuklappen geht auch von einem weiteren Artikel aus.
        list = b.arrange(all(), None);
        assert_eq!(ids(&list), "acdb");
        assert!(b.toggle("d", &mut list));
        assert_eq!(ids(&list), "ab");
        // Der ausgewählte Artikel darf nicht verschwinden.
        assert_eq!(ids(&b.arrange(all(), Some("d"))), "acdb");
    }
}
