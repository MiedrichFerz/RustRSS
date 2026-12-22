use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Pfad zur Cache-Datenbank. Leer = Standardpfad im Datenverzeichnis.
    pub database: Option<PathBuf>,
    pub retention: Retention,
    pub sync: SyncConfig,
    /// Optional: eigener Homeserver (`reader serve`). Ist er erreichbar, wird
    /// über ihn synchronisiert, sonst direkt über NewsBlur.
    pub homeserver: Option<HomeServer>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HomeServer {
    /// z. B. "http://192.168.1.20:7070"
    pub url: String,
    /// Zugangsschlüssel, den `reader serve` beim Start ausgibt.
    pub token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Retention {
    /// Ungelesene Artikel bleiben so viele Tage im Cache.
    pub unread_days: i64,
    /// Gelesene Artikel werden nach so vielen Tagen (ab Lesezeitpunkt) entfernt.
    pub read_days: i64,
    /// Gemerkte Artikel nie löschen.
    pub keep_starred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    /// Beim allerersten Sync so viele Tage zurückholen.
    pub initial_days: i64,
    /// Nach so vielen Tagen markiert das Backend Artikel von selbst als
    /// gelesen (NewsBlur gratis: ca. 14). Ältere Artikel, die das Backend
    /// als gelesen meldet, gelten lokal trotzdem als ungelesen.
    pub backend_unread_cutoff_days: i64,
    /// Überlappung beim Nachholen, damit nichts durchrutscht.
    pub overlap_hours: i64,
    /// Automatischer Sync in der GUI alle X Minuten (0 = aus).
    pub interval_minutes: u64,
    /// „Aufschieben“ (Taste z) verschiebt um so viele Tage.
    pub snooze_days: i64,
}

impl Default for Retention {
    fn default() -> Self {
        Self { unread_days: 90, read_days: 14, keep_starred: true }
    }
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            initial_days: 14,
            backend_unread_cutoff_days: 14,
            overlap_hours: 24,
            interval_minutes: 30,
            snooze_days: 3,
        }
    }
}

fn dirs() -> Result<directories::ProjectDirs> {
    directories::ProjectDirs::from("", "", "rss-reader")
        .context("Kein Benutzerverzeichnis gefunden")
}

impl Config {
    /// Pfad der Config; mit der Umgebungsvariable `READER_CONFIG` überschreibbar.
    pub fn path() -> Result<PathBuf> {
        if let Some(p) = std::env::var_os("READER_CONFIG") {
            return Ok(PathBuf::from(p));
        }
        Ok(dirs()?.config_dir().join("config.toml"))
    }

    /// Lädt die Config; legt beim ersten Start eine Datei mit Standardwerten an.
    pub fn load() -> Result<Self> {
        let path = Self::path()?;
        if !path.exists() {
            let cfg = Self::default();
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(&path, toml::to_string_pretty(&cfg)?)?;
            return Ok(cfg);
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("Config {} nicht lesbar", path.display()))?;
        toml::from_str(&text).with_context(|| format!("Config {} fehlerhaft", path.display()))
    }

    /// Schreibt die Config zurück, erst daneben und dann in einem Schritt an ihren Platz.
    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, &path).with_context(|| format!("Config {} nicht speicherbar", path.display()))
    }

    pub fn database_path(&self) -> Result<PathBuf> {
        match &self.database {
            Some(p) => Ok(p.clone()),
            // Mit READER_CONFIG (z. B. im Docker-Container) liegt die
            // Datenbank neben der Config, also im selben Volume.
            None if std::env::var_os("READER_CONFIG").is_some() => {
                Ok(Self::path()?.with_file_name("cache.sqlite"))
            }
            None => Ok(dirs()?.data_dir().join("cache.sqlite")),
        }
    }
}
