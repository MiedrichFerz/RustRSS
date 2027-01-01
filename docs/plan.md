# Offene Punkte und Ideen

Was schon geht, steht in der [README](../README.md) und der [Bedienung](bedienung.md).

## Grundsatz
Bündeln und Tagesüberblick rechnet der gemeinsame Kern (`core`), die App kann damit alles auch ohne Homeserver. Der
Server übernimmt, was rund um die Uhr laufen soll, und liefert die Seite fürs Handy. „Alles gelesen“ gibt es am Handy
bewusst nicht, das wäre dort zu leicht versehentlich ausgelöst.

## Homeserver
- [ ] Prüfen: Server ausschalten, der Desktop synchronisiert direkt weiter
- [ ] Backup des LXC einrichten
- [ ] Zugriff von unterwegs über Tailscale prüfen

## Im Alltag beobachten
- [ ] Ähnliche Artikel: bei Bedarf die Schwelle anpassen
- [ ] Vorschau: Reste von Werbung oder fehlenden Text als Regel ergänzen
- [ ] Wischen am Handy: löst es zu leicht oder zu schwer aus?

## Verbessern
- [ ] Golem.de: Vorschau zeigt nur den Anriss, weil die Seite eine Zustimmung zu Cookies verlangt. Ein Versuch auf dem
  Mac hat geklappt: Der Nutzer beantwortet die Abfrage selbst in einem eigenen Browserfenster, danach lädt es die
  Artikel. Windows ist noch ungeprüft
- [ ] Tastenbelegung überarbeiten, eventuell einstellbar machen
- [ ] Training (Like/Dislike für Autor, Tag, Titel) aus der App an NewsBlur senden
- [ ] Bilder dauerhaft zwischenspeichern, bisher nur für die laufende Sitzung
- [ ] Homeserver in den Einstellungen eintragen statt in der `config.toml`
- [ ] GameStar-Videos: Reste wie „251 Aufrufe“ aus der Vorschau entfernen
- [ ] Fertige Programme zum Herunterladen (Windows-Installer, Mac-App) statt `cargo run`

## Ideen
- [ ] Rückgängig für „alles gelesen“ und „bis hier gelesen“
- [ ] Gespeicherte Suchen
- [ ] Benachrichtigung als weitere Wirkung einer Regel, vom Homeserver über ntfy
- [ ] Feeds in der App hinzufügen und abbestellen, OPML-Import und -Export
- [ ] Seite fürs Handy auch ohne Verbindung lesen
- [ ] Ein Satz per KI statt des Anrisses, zuerst nur für gebündelte Themen, nachts auf dem Server. Vorher Qualität und
  Rechenzeit eines kleinen Modells an echten Themen testen, mit Obergrenze pro Nacht

## Aufwand
Gemessen auf dem Entwicklungs-PC mit einem echten Cache (1.490 Artikel, rund 140 neue am Tag):

| Schritt | Aufwand |
|---|---|
| Doppelte und ähnliche Artikel suchen | 0,05 s je Sync, bei zehnfacher Menge 0,5 s |
| Stummschalten anwenden | 0,007 s je Sync |
| Arbeitsspeicher | unter 100 MB, auch bei zehnfacher Menge |
| Datenbank | 5 MB ohne Volltexte |
| 189 Volltexte auf dem Homeserver vorab laden | rund 7 Minuten, rund 20 MB Arbeitsspeicher |

Geschätzt: Eine KI-Zusammenfassung mit lokalem Modell bräuchte 3–6 GB Arbeitsspeicher und ohne Grafikkarte einige
Minuten Volllast am Tag.

Alles außer der KI läuft auf einem LXC mit 1 Kern und 512 MB. Nur das Bauen des Images braucht mehr
(etwa 2 GB), es kann auch auf einem anderen Rechner passieren.
