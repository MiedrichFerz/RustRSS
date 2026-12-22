/// Ein abonnierter Feed.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Feed {
    pub id: String,
    pub title: String,
    /// Ordner/Kategorie, leer für die oberste Ebene.
    pub folder: String,
    pub site_url: String,
    /// Icon der Seite als Base64-PNG, leer wenn unbekannt.
    #[serde(default)]
    pub favicon: String,
}

/// Ein Artikel, wie ihn ein Backend liefert bzw. wie er im Cache liegt.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Story {
    /// Eindeutige ID beim Backend (bei NewsBlur der `story_hash`).
    pub id: String,
    pub feed_id: String,
    pub title: String,
    pub author: String,
    pub url: String,
    /// Inhalt als HTML.
    pub content: String,
    pub tags: Vec<String>,
    /// Veröffentlichungszeit (Unix-Sekunden).
    pub published: i64,
    /// Bewertung aus dem Training: 1 = Fokus, 0 = neutral, -1 = ausgeblendet.
    pub score: i32,
    /// Gelesen-Status. Beim Backend-Abruf: Status laut Backend,
    /// im Cache: lokaler Status.
    pub read: bool,
    pub starred: bool,
    /// Bis wann der Artikel aufgeschoben ist (nur lokal).
    pub snoozed_until: Option<i64>,
}
