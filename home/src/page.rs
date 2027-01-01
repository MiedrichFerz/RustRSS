//! Lädt den kompletten Artikel von der Webseite des Blogs, für die Vorschau in der App und die
//! Seite fürs Handy. Die Auswertung steckt in `reader_core::fulltext`.

use reader_core::fulltext::{self, Known, More, Problem, MAX_PAGES};
use reqwest::redirect::Policy;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::net::IpAddr;
use std::time::Duration;
use url::{Host, Url};

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;

/// Meldung, wenn die Seite erst eine Entscheidung zu Cookies verlangt.
pub const CONSENT: &str = "Die Seite verlangt erst eine Zustimmung zu Cookies und Werbung.";

/// Ergebnis des Ladens: bereinigtes HTML und ein Hinweis, falls etwas fehlt.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Loaded {
    pub html: String,
    pub note: Option<String>,
}

/// Welche Adressen geladen werden dürfen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reach {
    Anywhere,
    /// Nur öffentliche. Der Homeserver steht neben Router und anderen Diensten, ein Link aus
    /// einem Feed soll dort nichts aufrufen.
    Public,
}

fn is_public(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            // 100.64.0.0/10 nutzt auch Tailscale.
            !(a == 0 || a >= 224 || (a == 100 && (64..128).contains(&b)))
                && !ip.is_private()
                && !ip.is_loopback()
                && !ip.is_link_local()
        }
        IpAddr::V6(ip) => {
            !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || ip.is_unique_local() || ip.is_unicast_link_local())
        }
    }
}

/// Sperrt Adressen, die schon ohne Namensauflösung als intern zu erkennen sind.
fn literal_ok(url: &Url, reach: Reach) -> bool {
    matches!(url.scheme(), "http" | "https")
        && match url.host() {
            _ if reach == Reach::Anywhere => true,
            Some(Host::Ipv4(ip)) => is_public(ip.into()),
            Some(Host::Ipv6(ip)) => is_public(ip.into()),
            Some(Host::Domain(_)) => true,
            None => false,
        }
}

fn redirects(reach: Reach) -> Policy {
    Policy::custom(move |attempt| {
        if attempt.previous().len() > MAX_REDIRECTS {
            attempt.error("zu viele Weiterleitungen")
        } else if literal_ok(attempt.url(), reach) {
            attempt.follow()
        } else {
            attempt.error("Weiterleitung ins interne Netz")
        }
    })
}

/// Löst Namen auf und lässt nur öffentliche Adressen übrig, auch nach Weiterleitungen.
struct PublicDns;

impl reqwest::dns::Resolve for PublicDns {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found: Vec<_> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.filter(|a| is_public(a.ip())).collect();
            if found.is_empty() {
                return Err("keine öffentliche Adresse".into());
            }
            Ok(Box::new(found.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

/// Lädt den Artikel samt Folgeseiten.
pub async fn load(url: String, known: Known, reach: Reach) -> Result<Loaded, String> {
    let mut client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (compatible; rss-reader)")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(25))
        .redirect(redirects(reach));
    if reach == Reach::Public {
        client = client.dns_resolver(std::sync::Arc::new(PublicDns)).no_proxy();
    }
    let client = client.build().map_err(|e| e.to_string())?;
    join(url, known, move |url, known| {
        let client = client.clone();
        async move { fetch(&client, &url, reach, known).await }
    })
    .await
}

/// Setzt einen Artikel aus seinen Seiten zusammen, `fetch` lädt eine davon.
pub async fn join<F>(url: String, known: Known, fetch: impl Fn(String, Option<Known>) -> F) -> Result<Loaded, String>
where
    F: Future<Output = Result<fulltext::Page, String>>,
{
    let mut page = fetch(url.clone(), Some(known.clone())).await?;
    let mut note = None;
    if let More::Complete(all) = &page.more {
        // Klappt das nicht, bleibt es bei der ersten Seite.
        match fetch(all.clone(), Some(known)).await {
            Ok(complete) => page = fulltext::Page { more: More::None, ..complete },
            Err(_) => note = Some("Weitere Seiten des Artikels gibt es nur im Browser.".into()),
        }
    }
    let mut html = page.html;
    let mut paywalled = page.paywalled;
    let mut seen = HashSet::from([url]);
    let mut more = page.more;
    while let More::Next(next) = more {
        if !seen.insert(next.clone()) {
            break;
        }
        if seen.len() > MAX_PAGES {
            note = Some(format!("Der Artikel hat mehr als {MAX_PAGES} Seiten, der Rest steht im Browser."));
            break;
        }
        match fetch(next, None).await {
            Ok(page) => {
                html.push_str("<hr>");
                html.push_str(&page.html);
                paywalled |= page.paywalled;
                more = page.more;
            }
            Err(_) => {
                note = Some("Weitere Seiten ließen sich nicht laden, sie stehen im Browser.".into());
                break;
            }
        }
    }
    if paywalled {
        note = Some("Bezahlartikel: Hier steht nur der frei lesbare Teil.".into());
    }
    Ok(Loaded { html, note })
}

async fn fetch(client: &reqwest::Client, url: &str, reach: Reach, known: Option<Known>) -> Result<fulltext::Page, String> {
    let failed = |e: reqwest::Error| {
        if let Some(status) = e.status() {
            format!("Die Seite antwortet mit Fehler {}.", status.as_u16())
        } else if e.is_timeout() {
            "Die Seite antwortet nicht rechtzeitig.".into()
        } else {
            "Die Seite ist nicht erreichbar.".to_string()
        }
    };
    if !Url::parse(url).is_ok_and(|u| literal_ok(&u, reach)) {
        return Err("Die Seite liegt nicht im öffentlichen Netz.".into());
    }
    let mut response = client.get(url).send().await.and_then(|r| r.error_for_status()).map_err(failed)?;
    let url = response.url().to_string();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(failed)? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err("Die Seite ist zu groß.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    let parsed = tokio::task::spawn_blocking(move || {
        // Ältere Seiten sind nicht UTF-8, sondern Latin-1.
        let page = String::from_utf8(bytes).unwrap_or_else(|e| e.as_bytes().iter().map(|&b| char::from(b)).collect());
        fulltext::extract(&page, &url, known.as_ref())
    })
    .await
    .map_err(|_| "Die Seite ließ sich nicht auswerten.".to_string())?;
    parsed.map_err(|p| match p {
        Problem::Consent => CONSENT.into(),
        Problem::NotFound => "Auf der Seite ließ sich kein Artikeltext finden.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiny_http::{Header, Response, Server};

    fn block_on<T>(work: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(work)
    }

    #[test]
    fn knows_internal_addresses() {
        for ip in ["127.0.0.1", "192.168.0.1", "10.1.2.3", "172.17.0.1", "100.100.1.1", "169.254.1.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:192.168.0.1"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "100.10.1.1", "2606:4700::1111"] {
            assert!(is_public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn joins_pages_and_stays_out_of_the_home_network() {
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        std::thread::spawn(move || {
            for req in server.incoming_requests() {
                let text = |word: &str| format!("<p>Der neue Akku hält doppelt so lange, sagt der Hersteller, und {word} kostet er gleich viel.</p>").repeat(8);
                let page = match req.url() {
                    "/alt" => {
                        let to = Header::from_bytes("Location", "/akku").unwrap();
                        let _ = req.respond(Response::empty(302).with_header(to));
                        continue;
                    }
                    "/akku" => format!("<html><head><link rel=next href=\"/akku/seite-2\"></head><body><article>{}</article></body></html>", text("vorne")),
                    _ => format!("<html><body><article>{}</article></body></html>", text("hinten")),
                };
                let kind = Header::from_bytes("Content-Type", "text/html; charset=utf-8").unwrap();
                let _ = req.respond(Response::from_string(page).with_header(kind));
            }
        });
        let known = || Known { title: "Neuer Akku hält doppelt".into(), teaser: String::new() };
        let got = |host: &str, reach| block_on(load(format!("http://{host}:{port}/alt"), known(), reach));
        let page = got("127.0.0.1", Reach::Anywhere).unwrap();
        assert!(page.html.contains("vorne") && page.html.contains("hinten"));
        assert_eq!(page.note, None);
        assert!(got("127.0.0.1", Reach::Public).is_err());
        assert!(got("localhost", Reach::Public).is_err());
    }
}
