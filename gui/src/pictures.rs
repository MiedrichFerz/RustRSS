//! Lädt Artikelbilder im Hintergrund und hält sie für die laufende Sitzung im Speicher.

use iced::widget::image::Handle;
use iced::{task, Task};
use reader_core::article::{Block, Kind, PIXEL_SIZE};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

const PARALLEL: usize = 6;
const MAX_BYTES: usize = 15 * 1024 * 1024;
/// Größere Bilder werden verkleinert, die Lese-Ansicht ist höchstens 760 Pixel breit.
const MAX_SIZE: (u32, u32) = (1520, 4000);
/// Sehr lange Artikel laden nur ihre ersten Bilder, die übrigen stehen als Link da.
const MAX_PER_ARTICLE: usize = 40;
/// So viele Bilder bleiben für schnelles Zurückblättern im Speicher.
const KEEP: usize = 60;

#[derive(Debug, Clone)]
pub enum Picture {
    Loading,
    Ready(Handle),
    /// Zählpixel, wird nicht angezeigt.
    Hidden,
    Failed,
}

pub struct Pictures {
    client: Option<reqwest::Client>,
    limit: Arc<Semaphore>,
    loaded: HashMap<String, Picture>,
    /// Laufende Downloads, beim Wechsel des Artikels werden sie abgebrochen.
    running: Option<task::Handle>,
}

impl Pictures {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (compatible; rss-reader)")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(40))
            .build()
            .ok();
        Self { client, limit: Arc::new(Semaphore::new(PARALLEL)), loaded: HashMap::new(), running: None }
    }

    pub fn get(&self, url: &str) -> &Picture {
        self.loaded.get(url).unwrap_or(&Picture::Failed)
    }

    /// Bricht laufende Downloads ab.
    pub fn stop(&mut self) {
        self.running = None;
    }

    pub fn insert(&mut self, url: String, picture: Picture) {
        self.loaded.insert(url, picture);
    }

    /// Bricht alte Downloads ab und lädt die noch fehlenden Bilder des Artikels.
    pub fn load(&mut self, article: &[Block]) -> Task<(String, Picture)> {
        self.running = None;
        let wanted: HashSet<&str> = article
            .iter()
            .filter_map(|b| match &b.kind {
                Kind::Image { url, .. } => Some(url.as_str()),
                _ => None,
            })
            .take(MAX_PER_ARTICLE)
            .collect();
        // Fehlgeschlagene beim nächsten Öffnen erneut versuchen.
        self.loaded.retain(|_, p| matches!(p, Picture::Ready(_) | Picture::Hidden));
        if self.loaded.len() > KEEP {
            self.loaded.retain(|url, _| wanted.contains(url.as_str()));
        }
        let Some(client) = &self.client else { return Task::none() };
        let mut tasks = Vec::new();
        for url in wanted {
            if self.loaded.contains_key(url) {
                continue;
            }
            self.loaded.insert(url.into(), Picture::Loading);
            let (client, limit, url) = (client.clone(), self.limit.clone(), url.to_string());
            tasks.push(Task::future(async move {
                let _permit = limit.acquire_owned().await;
                let picture = fetch(&client, &url).await.unwrap_or(Picture::Failed);
                (url, picture)
            }));
        }
        let (task, handle) = Task::batch(tasks).abortable();
        self.running = Some(handle.abort_on_drop());
        task
    }
}

async fn fetch(client: &reqwest::Client, url: &str) -> Option<Picture> {
    let mut response = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || decode(&bytes)).await.ok()?
}

/// Dekodiert und verkleinert ein Bild, damit die Oberfläche flüssig bleibt.
fn decode(bytes: &[u8]) -> Option<Picture> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_000);
    limits.max_image_height = Some(16_000);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut img = reader.decode().ok()?;
    if img.width().min(img.height()) <= PIXEL_SIZE {
        return Some(Picture::Hidden);
    }
    if img.width() > MAX_SIZE.0 || img.height() > MAX_SIZE.1 {
        img = img.resize(MAX_SIZE.0, MAX_SIZE.1, image::imageops::FilterType::CatmullRom);
    }
    let rgba = img.into_rgba8();
    Some(Picture::Ready(Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(w, h).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn decodes_and_shrinks() {
        let Some(Picture::Ready(Handle::Rgba { width, height, .. })) = decode(&png(3040, 1000)) else { panic!() };
        assert_eq!((width, height), (1520, 500));
        assert!(matches!(decode(&png(1, 1)), Some(Picture::Hidden)));
        assert!(decode(b"<html>kein Bild</html>").is_none());
    }
}
