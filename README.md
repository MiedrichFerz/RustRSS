# RSS-Reader (Rust + iced, NewsBlur)

## Aufbau
| Crate | Inhalt |
|---|---|
| `core` | Datenmodell, SQLite-Cache mit FTS5-Volltextsuche, Aufbewahrung, Outbox, Sync-Logik, `trait FeedSource` |
| `newsblur` | NewsBlur-API-Client (`impl FeedSource`) |
| `home` | optionaler Homeserver: `reader serve` + Client + Quellenauswahl mit Rückfall |
| `cli` | Programm `reader`: Login, Sync, Homeserver, Status, Suche |
| `gui` | iced-Oberfläche |

## Starten
Alle `cargo`-Befehle im Ordner `reader` (dort liegt die `Cargo.toml`):
```
cd reader
cargo run --release -p reader-gui          # GUI (fragt beim ersten Start nach dem NewsBlur-Login)
cargo run --release -p reader -- login     # oder per Kommandozeile anmelden
cargo run --release -p reader -- sync
cargo run --release -p reader -- status
cargo run --release -p reader -- doctor      # Cache prüfen (--repair baut den Suchindex neu)
```
Gespeichert wird nur das NewsBlur-Session-Cookie (in der Cache-Datenbank), nie das Passwort.

## Anmeldung mit Google-Konto
NewsBlur bietet Drittprogrammen keine Google-Anmeldung an. Wer sich per Google
registriert hat, setzt in den NewsBlur-Einstellungen ein Passwort und meldet
sich dann ganz normal mit Benutzername und Passwort an.

## Auf dem Mac entwickeln
Einmalig die Apple-Entwicklerwerkzeuge (`xcode-select --install`) und Rust
(https://rustup.rs) installieren, dann das Repo klonen und in dessen Ordner:
```
cargo run --release -p reader-gui
```
Login, Config und Cache liegen außerhalb des Repos und werden nicht mit
übertragen. Auf jedem Gerät also einmal bei NewsBlur anmelden.

## Homeserver (optional)
Ohne Homeserver synchronisiert der Desktop direkt mit NewsBlur. Mit Homeserver
holt dieser rund um die Uhr Artikel, solange er läuft. Der Desktop holt sich
dann alles vom Server, auch wenn er selbst wochenlang aus war.

### Proxmox-LXC mit Docker (empfohlen)
**1. Projekt auf den LXC kopieren** (in PowerShell auf dem Windows-PC, ohne den
großen `target`-Ordner; IP und Benutzer anpassen):
```
cd ..   # in den Ordner, der `reader` enthält
tar --exclude=target -czf reader.tar.gz reader
scp reader.tar.gz root@192.168.1.20:/opt/
```

**2. Im LXC bauen und starten:**
```
cd /opt && tar -xzf reader.tar.gz && cd reader
docker compose up -d --build        # erster Build dauert einige Minuten
```

**3. Bei NewsBlur anmelden:**
```
docker compose exec -it reader reader login
docker compose restart reader       # danach sofort synchronisieren
```

**4. Token für den Desktop holen:**
```
docker compose exec reader reader token
docker compose logs -f reader       # Sync-Meldungen ansehen
```

Daten (Config, Datenbank) liegen im Docker-Volume `reader-data` und überleben
Updates. Dank `restart: unless-stopped` startet der Container nach einem
Neustart des LXC von selbst. Für Updates: neues Archiv kopieren, entpacken,
`docker compose up -d --build`.

Die IP des LXC zeigt `ip -4 addr` im Container oder die Proxmox-Oberfläche
(Container → Übersicht/Netzwerk). Am besten in Proxmox eine feste IP vergeben.

### Ohne Docker
```
cargo build --release -p reader
./target/release/reader login
./target/release/reader serve     # lauscht auf 0.0.0.0:7070, Sync alle 30 Min.
```
`serve` gibt beim Start den passenden Config-Block samt Token aus
(später erneut mit `reader token`). Optionen: `--listen 0.0.0.0:7070`, `--every 30`.

**Auf dem Desktop** in die `config.toml` (Pfad zeigt `reader status`):
```toml
[homeserver]
url = "http://192.168.1.20:7070"
token = "…"
```

Verhalten beim Sync:
- Homeserver erreichbar → Sync über den Homeserver. Gelesen/gemerkt geht an den
  Server, der es an NewsBlur weitergibt.
- Homeserver aus → Rückfall auf NewsBlur direkt, falls auf dem Desktop
  angemeldet. Sonst liest du einfach aus dem lokalen Cache weiter.
- Ist der Server mal ein paar Tage aus, holt er beim nächsten Start nach, was
  NewsBlur noch anbietet.

Die Verbindung ist unverschlüsseltes HTTP mit Token. Gedacht ist das fürs
Heimnetz. Von unterwegs besser per VPN (z. B. WireGuard/Tailscale) statt
den Port ins Internet freizugeben.

## Tasten (GUI)
| Taste | Aktion |
|---|---|
| `j` / `k`, Pfeiltasten | nächster / vorheriger Artikel (markiert als gelesen) |
| `J` / `K` | nächster / vorheriger Feed bzw. Ordner |
| `o`, Enter | im Browser öffnen (oder auf die Überschrift klicken) |
| Leertaste | Vorschau mit dem kompletten Artikel öffnen / schließen |
| Bild ↓ / Bild ↑ | im Artikel blättern |
| `m` | gelesen / ungelesen umschalten |
| `s` | merken |
| `z` | aufschieben (Standard 3 Tage) |
| `c` | Link des Artikels kopieren (weitere Ziele unter „Teilen“ über dem Artikel) |
| `+` / `-` | Schrift im Artikel größer / kleiner |
| `b` | Bilder ein-/ausschalten (ausgeschaltet wird nichts von fremden Servern geladen) |
| `e` | ähnliche Artikel anderer Blogs auf-/zuklappen |
| `t` | Sortierung wechseln: neueste, älteste, nach Blog |
| `/` | Suche, Enter springt zum ersten Treffer, Esc leert die Suche |
| `u` | gelesene Artikel und Blogs ohne neue Artikel aus-/einblenden (auch als Schieberegler unten links) |
| `h` | negativ trainierte Artikel ein-/ausblenden |
| `A` `A` | alles in der Ansicht als gelesen (zweimal drücken) |
| `r` | jetzt synchronisieren |
| `,` | Einstellungen (auch über das Zahnrad unten rechts) |
| `?`, F1 | Übersicht der Tastenkürzel |

## Vorschau mit dem kompletten Artikel

Viele Feeds liefern nur einen Anriss. Die Leertaste lädt den ganzen Artikel von der Webseite und zeigt ihn ohne
Menüs, Werbung und Empfehlungen. In der Vorschau wechseln `←` / `→` (oder `j` / `k`) den
Artikel, `↑` / `↓` scrollen, Leertaste oder Esc schließen.

- Mehrseitige Artikel werden zusammengesetzt (bis 12 Seiten).
- Der Text bleibt im Cache, ist also offline lesbar und durchsuchbar, bis der Artikel sich ändert oder aufgeräumt wird.
- Geladen wird nur beim Öffnen der Vorschau, Skripte der Webseite laufen nie.
- Bezahlartikel zeigen nur den freien Teil. Seiten, die erst eine Zustimmung zu Cookies verlangen (z. B. Golem.de),
  bleiben beim Anriss.

Die Regeln zum Bereinigen stehen oben in `core/src/fulltext.rs`.

## Doppelte und ähnliche Artikel

Nach jedem Sync vergleicht die App alle Artikel im Cache. Das läuft komplett lokal.

- **Aktualisierte Artikel:** Veröffentlicht ein Blog einen Artikel erneut (gleiche Adresse und verwandter Titel,
  oder gleicher Titel auf derselben Seite), bleibt nur die neueste Fassung sichtbar, mit der Marke „Update“. Wer sie
  liest, hat auch die früheren gelesen. Gemerkte Fassungen bleiben immer sichtbar.
- **Ähnliche Artikel:** Berichten andere Blogs innerhalb von drei Tagen über dasselbe Thema, zeigt die Liste „≈ 2“.
  Über dem Artikel lassen sie sich aufklappen, öffnen und zusammen als gelesen markieren. Verglichen werden Wörter,
  nicht Bedeutungen: Einzelne falsche oder fehlende Treffer sind normal.

Beides lässt sich in den Einstellungen abschalten. Die Schwelle steht als `SIMILAR` in `core/src/related.rs`.

## Cache und Aufbewahrung
Der lokale Cache entscheidet über „gelesen“. Artikel, die NewsBlur nach ~14 Tagen
von selbst als gelesen markiert, bleiben lokal ungelesen. Einstellungen in
`config.toml` (Pfad zeigt `reader` ohne Argumente):

```toml
[retention]
unread_days = 90
read_days = 14
keep_starred = true

[sync]
initial_days = 14
backend_unread_cutoff_days = 14
overlap_hours = 24
interval_minutes = 30
snooze_days = 3
```

## Noch offen

- Training (Like/Dislike für Autor, Tag, Titel) aus der GUI an NewsBlur senden
- Bilder dauerhaft zwischenspeichern (bisher nur für die laufende Sitzung)
