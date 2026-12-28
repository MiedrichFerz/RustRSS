# Plan: Themen bündeln, Tagesüberblick, Lesen am Handy

## Grundsatz
Bündeln und Tagesüberblick rechnet der gemeinsame Kern (`core`). Die App kann damit alles auch ohne
Homeserver. Der Server übernimmt, was rund um die Uhr laufen soll, und liefert die Seite fürs Handy.

## Aufwand
Gemessen auf dem Entwicklungs-PC mit einem echten Cache (1.490 Artikel, rund 140 neue am Tag):

| Schritt | Aufwand |
|---|---|
| Doppelte und ähnliche Artikel suchen | 0,05 s je Sync, bei zehnfacher Menge 0,5 s |
| Stummschalten anwenden | 0,007 s je Sync |
| Arbeitsspeicher | unter 100 MB, auch bei zehnfacher Menge |
| Datenbank | 5 MB |

Geschätzt, noch nicht gemessen:

| Schritt | Aufwand |
|---|---|
| Volltexte vorab laden | rund 140 Seitenaufrufe am Tag, über den Tag verteilt; Datenbank bis etwa 150 MB |
| KI-Zusammenfassung mit lokalem Modell | 3–6 GB Arbeitsspeicher, ohne Grafikkarte einige Minuten Volllast am Tag |

Alles außer der KI läuft auf einem LXC mit 1 Kern und 512 MB. Nur das Bauen des Images braucht mehr
(etwa 2 GB), es kann auch auf einem anderen Rechner passieren.

## Schritte

### 1. Bündeln in der Liste
- [x] Ähnliche Artikel zu einem Eintrag zusammenfassen, mit Thema und Zahl der weiteren Berichte
- [x] Aufklappen per Klick und Taste, das ganze Thema auf einmal als gelesen markieren
- [x] Kurzname des Blogs links, Anriss als Mini-Zusammenfassung unter dem Titel
- [x] In den Einstellungen abschaltbar
- [x] Keine Ketten: Alle Artikel müssen dem ersten direkt ähneln

### 2. Tagesüberblick
- [x] Neuer Eintrag „Überblick“ in der Seitenleiste, für heute, gestern oder seit dem letzten Öffnen
- [x] Sortiert danach, wie viele Blogs berichten
- [x] Je Thema Überschrift, Anriss und Quellen, ohne KI
- [x] Zusätzliche Zeiträume „3 Tage“ und „Woche“, etwa nach dem Urlaub
- [x] Ältere Berichte zum selben Thema mitzählen (bis drei Tage vor dem Zeitraum). Sonst fehlte „Heute“ ein Thema,
  wenn der zweite Blog schon gestern berichtet hat

### 3. Homeserver in Betrieb nehmen
- [ ] Schritte aus der README, danach laufen Sync und Aufbereitung im Hintergrund
- [ ] Erreichbar nur im Heimnetz und über Tailscale, keine Portfreigabe im Router
- [x] Regeln für Wörter über den Server zwischen allen Geräten abgleichen

### 4. Seite fürs Handy
- [x] Der Server liefert eine schlanke Webseite: Überblick, Liste, Artikel, Blogs, Suche, gelesen und merken
- [x] Einmalige Anmeldung mit Einmal-Code (`reader pair`) oder Server-Token, danach per Cookie
- [x] Zum Startbildschirm hinzufügbar
- [x] HTTPS über `tailscale serve`
- [x] Kompletter Artikel statt Anriss: Der Server lädt ihn beim Öffnen und speichert ihn

### 5. Danach
- [x] Volltexte auf dem Server vorab laden, je Blog abschaltbar
- [x] Wischgesten am Handy: gelesen und merken. Kein „alles gelesen“, das wäre dort zu leicht versehentlich ausgelöst
- [ ] Optional: ein Satz per KI statt des Anrisses, zuerst nur für gebündelte Themen, nachts auf dem Server
- [ ] Vorher testen: Qualität und Rechenzeit eines kleinen Modells an echten Themen, mit Obergrenze pro Nacht
