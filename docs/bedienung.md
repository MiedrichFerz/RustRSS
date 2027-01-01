# Bedienung

## Tasten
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
- Geladen wird nur beim Öffnen der Vorschau, Skripte der Webseite laufen dabei nicht. Ausnahme sind Seiten mit
  Cookie-Abfrage, siehe unten.
- Bezahlartikel zeigen nur den freien Teil.

### Seiten mit Cookie-Abfrage
Manche Seiten (z. B. Golem.de) zeigen Artikel erst, wenn man Cookies und Werbung zustimmt oder ein Abo hat. Auf dem Mac
und unter Windows steht dann in der Vorschau der Knopf „Abfrage öffnen“:

1. Ein eigenes Browserfenster zeigt die echte Abfrage. Die App klickt dort nichts an, du entscheidest selbst.
2. Nach der Zustimmung oder Anmeldung lädt der Artikel in der Vorschau. Weitere Artikel der Seite holt das Fenster
   unsichtbar.

Wer zustimmt, erlaubt der Seite und ihren Werbepartnern das Tracking in diesem Fenster. Die Cookies liegen getrennt von
anderen Browsern und lassen sich in den Einstellungen löschen, danach fragt die Seite wieder. Mit Homeserver landet der
Text auch dort und ist am Handy lesbar.

„Neue Artikel vorab laden“ in den Einstellungen holt nach jedem Sync ungelesene Artikel der letzten drei Tage, aber nur
von freigegebenen Seiten und solange die App läuft. Anfangs ist das aus. Linux zeigt bei solchen Seiten nur den Anriss.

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
