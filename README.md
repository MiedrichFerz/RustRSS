# RSS-Reader

Schneller RSS-Reader für Windows und Mac, geschrieben in Rust mit [iced](https://iced.rs). Die Feeds verwaltet
[NewsBlur](https://newsblur.com) (kostenlos bis 64 Seiten), gelesen wird aus einem lokalen Cache.

![Die App mit Blogs, gebündelten Themen und geöffnetem Artikel (Beispieldaten)](docs/bilder/app.png)

- komplett per Tastatur bedienbar, Volltextsuche über alle Artikel
- Artikel mit Formatierung und Bildern, auf Leertaste als bereinigter Volltext
- fasst aktualisierte Artikel zusammen und zeigt ähnliche Artikel anderer Blogs
- Tagesüberblick: worüber mehrere Blogs berichten
- Regeln für Wörter: Artikel ausblenden, hervorheben oder automatisch merken
- merken, aufschieben, teilen, sortieren, Gelesenes ausblenden
- ungelesene Artikel bleiben 90 Tage lokal erhalten, auch ohne Internet lesbar
- optionaler Homeserver, der rund um die Uhr sammelt, mit einer Seite zum Lesen am Handy

## Mehr dazu
- [Bedienung](docs/bedienung.md): Tasten, Vorschau, Überblick, Regeln, Aufbewahrung
- [Homeserver](docs/homeserver.md): Einrichtung mit Docker, Seite fürs Handy, HTTPS über Tailscale
- [Offene Punkte und Ideen](docs/plan.md)

## Starten
[Rust](https://rustup.rs) installieren, das Repo klonen und in dessen Ordner:
```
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

## Auf dem Mac
Zusätzlich zu Rust braucht es einmalig die Apple-Entwicklerwerkzeuge (`xcode-select --install`). Mit eigenem Icon im
Dock startet die App als App-Paket, ein nacktes `cargo run` zeigt nur das Standardsymbol:
```
./mac-app.sh        # baut target/RSS-Reader.app, danach in den Ordner „Programme“ ziehen
```

Login, Config und Cache liegen außerhalb des Repos und werden nicht mit
übertragen. Auf jedem Gerät also einmal bei NewsBlur anmelden.

## Aufbau
| Crate | Inhalt |
|---|---|
| `core` | Datenmodell, SQLite-Cache mit FTS5-Volltextsuche, Aufbewahrung, Outbox, Sync-Logik, `trait FeedSource` |
| `newsblur` | NewsBlur-API-Client (`impl FeedSource`) |
| `home` | optionaler Homeserver: `reader serve` + Seite fürs Handy + Client + Quellenauswahl mit Rückfall |
| `cli` | Programm `reader`: Login, Sync, Homeserver, Status, Suche |
| `gui` | iced-Oberfläche |
