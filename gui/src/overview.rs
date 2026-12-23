//! Tagesüberblick: Zeiträume und die Frage, was „seit zuletzt“ heißt.

use reader_core::Db;

const PERIOD_KEY: &str = "gui_overview_period";
const EXPANDED_KEY: &str = "gui_overview_expanded";
const LAST_OPEN_KEY: &str = "gui_last_open";
const SINCE_KEY: &str = "gui_since";
/// Wer die App so schnell wieder öffnet, hat sie nicht wirklich verlassen.
const SAME_VISIT: i64 = 3600;
const DAY: i64 = 86_400;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Period {
    Today,
    Yesterday,
    ThreeDays,
    Week,
    SinceLast,
}

impl Period {
    pub const ALL: [Period; 5] =
        [Period::Today, Period::Yesterday, Period::ThreeDays, Period::Week, Period::SinceLast];

    pub fn label(self) -> &'static str {
        match self {
            Period::Today => "Heute",
            Period::Yesterday => "Gestern",
            Period::ThreeDays => "3 Tage",
            Period::Week => "Woche",
            Period::SinceLast => "Zuletzt",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Period::Today => "today",
            Period::Yesterday => "yesterday",
            Period::ThreeDays => "3days",
            Period::Week => "week",
            Period::SinceLast => "since",
        }
    }

    pub fn load(db: &Db) -> Self {
        let key = db.get_kv(PERIOD_KEY).ok().flatten();
        Self::ALL.into_iter().find(|p| Some(p.key()) == key.as_deref()).unwrap_or(Period::Today)
    }

    pub fn save(self, db: &Db) {
        let _ = db.set_kv(PERIOD_KEY, self.key());
    }

    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    /// Beginn und Ende (ausschließlich) in Unix-Sekunden, Tage nach Ortszeit.
    pub fn range(self, db: &Db, last_visit: i64) -> anyhow::Result<(i64, Option<i64>)> {
        Ok(match self {
            Period::Today => (db.day_start(0)?, None),
            Period::Yesterday => (db.day_start(1)?, Some(db.day_start(0)?)),
            // Heute zählt mit.
            Period::ThreeDays => (db.day_start(2)?, None),
            Period::Week => (db.day_start(6)?, None),
            Period::SinceLast => (last_visit, None),
        })
    }
}

/// Ob der Überblick alle Berichte ausgeklappt zeigt.
pub fn load_expanded(db: &Db) -> bool {
    db.get_kv(EXPANDED_KEY).ok().flatten().as_deref() == Some("1")
}

pub fn save_expanded(db: &Db, on: bool) {
    let _ = db.set_kv(EXPANDED_KEY, if on { "1" } else { "0" });
}

/// Merkt sich den Programmstart und gibt zurück, ab wann „seit zuletzt“ zählt.
pub fn start_visit(db: &Db, now: i64) -> i64 {
    let time = |key| db.get_kv(key).ok().flatten().and_then(|s| s.parse().ok());
    let (last_open, since) = visit(time(LAST_OPEN_KEY), time(SINCE_KEY), now);
    let _ = db.set_kv(LAST_OPEN_KEY, &last_open.to_string());
    let _ = db.set_kv(SINCE_KEY, &since.to_string());
    since
}

/// (Beginn dieses Besuchs, Beginn des vorigen)
fn visit(last_open: Option<i64>, since: Option<i64>, now: i64) -> (i64, i64) {
    match last_open {
        None => (now, now - DAY),
        Some(last) if now - last < SAME_VISIT => (last, since.unwrap_or(last - DAY)),
        Some(last) => (now, last),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_restart_is_the_same_visit() {
        let t = 1_000_000;
        assert_eq!(visit(None, None, t), (t, t - DAY));
        let (open, since) = visit(Some(t), Some(t - DAY), t + 600);
        assert_eq!((open, since), (t, t - DAY));
        assert_eq!(visit(Some(open), Some(since), t + 2 * SAME_VISIT), (t + 2 * SAME_VISIT, t));
    }

    #[test]
    fn days_follow_each_other() {
        let db = Db::open_in_memory().unwrap();
        let now = reader_core::now();
        let (today, end) = Period::Today.range(&db, 0).unwrap();
        assert!(today <= now && now - today <= 25 * 3600 && end.is_none());
        let (yesterday, end) = Period::Yesterday.range(&db, 0).unwrap();
        assert_eq!(end, Some(today));
        // Bei der Zeitumstellung hat ein Tag 23 oder 25 Stunden.
        assert!((23 * 3600..=25 * 3600).contains(&(today - yesterday)));
        let week = Period::Week.range(&db, 0).unwrap().0;
        assert!((6 * DAY - 3600..=6 * DAY + 3600).contains(&(today - week)));
        assert_eq!(Period::SinceLast.range(&db, 5).unwrap(), (5, None));
    }
}
