# RSS-Reader

Schneller RSS-Reader für Windows und Mac, geschrieben in Rust mit [iced](https://iced.rs). Die Feeds verwaltet
[NewsBlur](https://newsblur.com) (kostenlos bis 64 Seiten), gelesen wird aus einem lokalen Cache.

- komplett per Tastatur bedienbar, Volltextsuche über alle Artikel
- Artikel mit Formatierung und Bildern, auf Leertaste als bereinigter Volltext
- fasst aktualisierte Artikel zusammen und zeigt ähnliche Artikel anderer Blogs
- Tagesüberblick: worüber mehrere Blogs berichten
- merken, aufschieben, teilen, sortieren, Gelesenes ausblenden
- ungelesene Artikel bleiben 90 Tage lokal erhalten, auch ohne Internet lesbar
- optionaler Homeserver, der rund um die Uhr sammelt

Was noch fehlt, steht unter [Offene Punkte](#offene-punkte).

## Aufbau
| Crate | Inhalt |
|---|---|
| `core` | Datenmodell, SQLite-Cache mit FTS5-Volltextsuche, Aufbewahrung, Outbox, Sync-Logik, `trait FeedSource` |
| `newsblur` | NewsBlur-API-Client (`impl FeedSource`) |
| `home` | optionaler Homeserver: `reader serve` + Seite fürs Handy + Client + Quellenauswahl mit Rückfall |
| `cli` | Programm `reader`: Login, Sync, Homeserver, Status, Suche |
| `gui` | iced-Oberfläche |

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

## Auf dem Mac entwickeln
Einmalig die Apple-Entwicklerwerkzeuge (`xcode-select --install`) und Rust
(https://rustup.rs) installieren, dann das Repo klonen und in dessen Ordner:
```
cargo run --release -p reader-gui
```
Mit eigenem Icon im Dock startet sie als App-Paket, ein nacktes `cargo run` zeigt nur das Standardsymbol:
```
./mac-app.sh        # baut target/RSS-Reader.app, danach in den Ordner „Programme“ ziehen
```

Login, Config und Cache liegen außerhalb des Repos und werden nicht mit
übertragen. Auf jedem Gerät also einmal bei NewsBlur anmelden.

## Homeserver (optional)
Ohne Homeserver synchronisiert der Desktop direkt mit NewsBlur. Mit Homeserver
holt dieser rund um die Uhr Artikel, solange er läuft. Der Desktop holt sich
dann alles vom Server, auch wenn er selbst wochenlang aus war.

### Installation auf Proxmox (LXC mit Docker)
**1. LXC vorbereiten.** Ein Container mit Debian 12 genügt. In Proxmox unter *Optionen → Features* `nesting` und
`keyctl` einschalten, sonst startet Docker nicht. Für den ersten Build sind 2 GB RAM und 10 GB Platte ein guter
Richtwert, danach reicht deutlich weniger. Am besten eine feste IP vergeben (*Netzwerk*).

**2. Docker und Git installieren** (im LXC als root, falls noch nicht vorhanden):
```
apt update && apt install -y git curl
curl -fsSL https://get.docker.com | sh
```

**3. Projekt holen, bauen und starten:**
```
git clone https://github.com/MiedrichFerz/RustRSS.git /opt/rss-reader
cd /opt/rss-reader
docker compose up -d --build        # erster Build dauert einige Minuten
```

**4. Bei NewsBlur anmelden** (Benutzername und Passwort, gespeichert wird nur die Sitzung):
```
docker compose exec -it reader reader login
docker compose restart reader       # danach sofort synchronisieren
docker compose logs -f reader       # „Sync fertig“ abwarten, Strg+C beendet die Anzeige
```

**5. Token anzeigen und auf jedem Desktop eintragen:**
```
docker compose exec reader reader token
```
In die `config.toml` des Desktops (Pfad steht unten in den Einstellungen der App), danach die App neu starten:
```toml
[homeserver]
url = "http://192.168.1.20:7070"    # IP des LXC
token = "…"
```

**6. Prüfen.** Nach dem Sync steht unten in der App, worüber synchronisiert wurde. Alternativ in PowerShell, ohne
gültigen Token muss `401` kommen (heißt: Server erreichbar, Zugang geschützt):
```
curl.exe -s -o NUL -w "%{http_code}" http://192.168.1.20:7070/api/health
```

**Aktualisieren:**
```
cd /opt/rss-reader && git pull && docker compose up -d --build
```

**Sichern:** Config, Datenbank und Token liegen im Docker-Volume `reader-data` und überstehen Updates. Ein
Proxmox-Backup des LXC enthält sie mit. `docker compose down -v` löscht sie.

Dank `restart: unless-stopped` startet der Container nach einem Neustart des LXC von selbst. Der Abstand der
Synchronisierung steht als `--every 30` (Minuten) im `Dockerfile`.

### Seite fürs Handy
Der Homeserver liefert auch eine Webseite zum Lesen am Handy: Überblick, alle Artikel, Gemerktes, Blogs und Suche.
Artikel lassen sich dort merken und als gelesen oder ungelesen markieren, das landet auf allen Geräten und bei NewsBlur.
Regeln für Wörter wirken mit, angelegt werden sie in der App.

In den Listen geht das auch per Wischen: nach rechts gelesen oder ungelesen, nach links merken. Bei einem
zugeklappten Thema gilt „gelesen“ für alle Berichte dazu. Ist „Ungelesen“ an, verschwindet Gelesenes sofort, „Rückgängig“
holt es zurück. Hat ein Thema noch ungelesene Berichte, steht dort einer davon vorne.

Neue Artikel lädt der Homeserver nach jedem Sync vorab komplett, einen nach dem anderen (ungelesene der letzten drei
Tage). Abschalten lässt sich das je Blog über „Vorab laden“ in der Liste des Blogs. Fehlt ein Text noch, erscheint
beim Öffnen der Anriss, und der Server lädt ihn nach. Gespeicherte Texte findet auch die Suche. Verlangt ein Blog erst eine Zustimmung zu Cookies oder Geld,
steht ein Hinweis über dem Artikel. Adressen im Heimnetz ruft der Server dabei nicht auf.

1. Einmal-Code auf dem Server anzeigen, er gilt 10 Minuten und für ein Gerät:
   ```
   docker compose exec reader reader pair
   ```
2. Am Handy `http://192.168.1.20:7070` öffnen (IP des LXC) und den Code eingeben. Danach bleibt das Gerät angemeldet.
3. Im Teilen-Menü des Browsers „Zum Home-Bildschirm“ wählen, dann liegt die Seite wie eine App auf dem Handy.

Unterwegs geht das über Tailscale. Den Port nicht im Router freigeben, die Verbindung ist ohne weiteren Dienst davor
nicht verschlüsselt. Bilder lädt das Handy direkt von den Blogs. Der Knopf „Teilen“ erscheint nur über HTTPS.

**HTTPS über Tailscale:** auf einem Gerät im Tailnet, das den Homeserver erreicht (HTTPS-Zertifikate müssen im
Tailnet eingeschaltet sein):
```
tailscale serve --bg --https=443 http://192.168.1.20:7070
tailscale serve status              # zeigt die Adresse https://….ts.net
tailscale serve --https=443 off     # wieder abschalten
```
Die Seite ist dann nur im eigenen Tailnet erreichbar, am Handy muss Tailscale verbunden sein. Für die neue Adresse
einmal neu anmelden.

### Ohne Docker
```
cargo build --release -p reader
./target/release/reader login
./target/release/reader serve     # lauscht auf 0.0.0.0:7070, Sync alle 30 Min.
```
`serve` gibt beim Start den passenden Config-Block samt Token aus
(später erneut mit `reader token`). Optionen: `--listen 0.0.0.0:7070`, `--every 30`.

Den Block wie in Schritt 5 in die `config.toml` des Desktops eintragen.

### Verhalten beim Sync
- Homeserver erreichbar → Sync über den Homeserver. Gelesen/gemerkt geht an den
  Server, der es an NewsBlur weitergibt.
- Homeserver aus → Rückfall auf NewsBlur direkt, falls auf dem Desktop
  angemeldet. Sonst liest du einfach aus dem lokalen Cache weiter.
- „Gelesen“ und „gemerkt“ gleichen sich zwischen allen Geräten ab, egal wie alt der Artikel ist, auch wenn du etwas
  wieder auf ungelesen setzt. Dafür muss auf dem Server und den Geräten die aktuelle Version laufen.
- Ohne Homeserver geht der Abgleich über NewsBlur und deckt knapp die letzten 14 Tage ab. Danach markiert NewsBlur
  von selbst alles als gelesen. „Wieder ungelesen“ und „nicht mehr gemerkt“ kommen dort nur bei neuen Artikeln an.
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
| `M` | alle Artikel des gebündelten Themas als gelesen |
| `g` | gebündeltes Thema auf-/zuklappen (auch über „+2“ in der Zeile) |
| `G` | im Überblick alle Berichte auf-/zuklappen |
| `s` | merken |
| `z` | aufschieben (Standard 3 Tage) |
| `x` | Regeln für Wörter: ausblenden, hervorheben, merken (auch über „Regeln“ über dem Artikel) |
| `c` | Link des Artikels kopieren (weitere Ziele unter „Teilen“ über dem Artikel) |
| `+` / `-` | Schrift im Artikel größer / kleiner |
| `Strg` / `Cmd` mit `+`, `-`, `0` | ganze Oberfläche größer / kleiner / 100 % (auch in den Einstellungen, gilt je Gerät) |
| `b` | Bilder ein-/ausschalten (ausgeschaltet wird nichts von fremden Servern geladen) |
| `e` | ähnliche Artikel anderer Blogs auf-/zuklappen |
| `t` | Sortierung wechseln: neueste, älteste, nach Blog; im Überblick den Zeitraum |
| `/` | Suche, Enter springt zum ersten Treffer, Esc oder das × im Feld leert die Suche |
| `u` | gelesene Artikel und Blogs ohne neue Artikel aus-/einblenden (auch als Schieberegler unten links) |
| `h` | negativ trainierte und per Regel ausgeblendete Artikel ein-/ausblenden |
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
- **Gebündelte Themen:** Sind mehrere dieser Berichte in der Liste, steht dort nur der erste, mit dem Thema in Orange
  und „+2“ für die weiteren. Beim Suchen, in „Gemerkt“ und bei der Sortierung „Nach Blog“ wird nicht gebündelt.

Alles drei lässt sich in den Einstellungen abschalten. Die Schwelle steht als `SIMILAR` in `core/src/related.rs`.

## Überblick

Der Eintrag „Überblick“ ganz oben in der Seitenleiste zeigt die Themen, über die mindestens zwei Blogs berichten, die mit
den meisten Blogs zuerst. Je Thema stehen dort Überschrift, Anriss und Quellen. `M` markiert das ganze Thema als gelesen.

Der Knopf „+ Berichte“ neben dem Titel (Taste `G`) klappt bei allen Themen die weiteren Berichte auf, nur mit
Überschrift, damit sie sich vergleichen lassen. Die App merkt sich das. `g` oder „+2“ klappt ein einzelnes Thema auf.

- Zeitraum: heute, gestern, 3 Tage oder eine Woche (jeweils mit heute, nach Ortszeit) oder „Zuletzt“, also seit dem
  vorigen Programmstart. Wer die App innerhalb einer Stunde neu startet, bleibt beim bisherigen Zeitpunkt.
- Berichte bis drei Tage vor dem Zeitraum zählen zum Thema dazu, wenn mindestens einer aus dem Zeitraum stammt. Dieser
  steht dann vorne.
- Mit „Gelesenes ausblenden“ verschwindet ein Thema erst, wenn alle Berichte dazu gelesen sind. Ist die Überschrift
  grau, ist nur dieser eine Bericht gelesen.
- Der Überblick bündelt immer, auch wenn „Themen bündeln“ in den Einstellungen aus ist.

## Regeln für Wörter

`x` öffnet das Fenster für Regeln. Es schlägt Wörter aus dem offenen Artikel vor und zeigt vorab, welche Artikel die
Regel trifft. Verwalten lassen sich die Regeln dort oder über die Einstellungen. Eine Regel kann passende Artikel

- **ausblenden:** Sie verschwinden nur aus den Listen und bleiben ungelesen. Ohne die Regel sind sie wieder da.
  Gemerkte Artikel bleiben sichtbar.
- **hervorheben:** Die Überschrift steht in Gold. Bei zugeklappten Themen reicht ein passender Bericht darunter.
- **merken:** Neue Artikel werden automatisch gemerkt, auch bei NewsBlur. Vorhandene ändert die Regel nicht, und ein
  entfernter Stern kommt nicht wieder. Mit Homeserver merkt der Server, sonst das Gerät beim Sync. Gemerktes bleibt
  dauerhaft gespeichert, solange „Gemerktes nie löschen“ an ist.

Für alle Regeln gilt:

- Gesucht wird in Titel und Schlagwörtern, wahlweise in allen Blogs oder nur in einem.
- Ein Wort trifft auch längere Wörter, die damit anfangen („Auto“ → „Autos“). Bis drei Zeichen zählt nur das ganze
  Wort („KI“ trifft „KI-Modell“, aber nicht „Kino“).
- Mit Homeserver gelten die Regeln auf allen Geräten, jeweils nach dem nächsten Sync. Hatten mehrere Geräte schon
  Regeln, werden sie zusammengelegt. Gelöschte Regeln verschwinden überall. Ohne Homeserver gelten sie je Gerät.

## Cache und Aufbewahrung
Der lokale Cache entscheidet über „gelesen“. Artikel, die NewsBlur nach ~14 Tagen
von selbst als gelesen markiert, bleiben lokal ungelesen. Die meisten Werte
lassen sich in den Einstellungen der App ändern, alle stehen in der `config.toml`
(Pfad: unten in den Einstellungen oder `reader` ohne Argumente):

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

## Offene Punkte

### Homeserver in Betrieb nehmen
- [ ] LXC auf Proxmox vorbereiten (`nesting`, `keyctl`, feste IP)
- [x] Docker-Image bauen und starten (auf einem Mac mit ARM getestet: 166 MB groß, rund 10 MB Arbeitsspeicher)
- [ ] Docker-Image auf dem LXC bauen und starten
- [x] „Gelesen“ zwischen Geräten auch bei älteren Artikeln abgleichen
- [ ] Auf dem Server bei NewsBlur anmelden und den ersten Sync abwarten
- [ ] Token auf Windows-PC und Mac eintragen
- [ ] Prüfen: Artikel kommen an, „gelesen“ und „gemerkt“ landen bei NewsBlur
- [ ] Prüfen: Server ausschalten, der Desktop synchronisiert direkt weiter
- [ ] Backup des LXC einrichten
- [ ] Zugriff von unterwegs über Tailscale prüfen

### Testen
- [ ] App auf dem Mac bauen und durchprobieren
- [ ] Ähnliche Artikel im Alltag beobachten und bei Bedarf die Schwelle anpassen
- [ ] Vorschau im Alltag beobachten: Reste von Werbung oder fehlenden Text als Regel ergänzen

### Verbessern
- [ ] Tastenbelegung überarbeiten, eventuell einstellbar machen
- [ ] Training (Like/Dislike für Autor, Tag, Titel) aus der App an NewsBlur senden
- [ ] Bilder dauerhaft zwischenspeichern, bisher nur für die laufende Sitzung
- [ ] Homeserver in den Einstellungen eintragen statt in der `config.toml`
- [ ] GameStar-Videos: Reste wie „251 Aufrufe“ aus der Vorschau entfernen
- [ ] Golem.de: Vorschau zeigt nur den Anriss, weil die Seite eine Zustimmung zu Cookies verlangt
- [ ] Fertige Programme zum Herunterladen (Windows-Installer, Mac-App) statt `cargo run`

### Ideen
- [ ] Rückgängig für „alles gelesen“ und „bis hier gelesen“
- [ ] Gespeicherte Suchen
- [ ] Benachrichtigung als weitere Wirkung einer Regel, vom Homeserver über ntfy
- [ ] Feeds in der App hinzufügen und abbestellen, OPML-Import und -Export
- [ ] Seite fürs Handy auch ohne Verbindung lesen
