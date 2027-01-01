# Homeserver (optional)
Ohne Homeserver synchronisiert der Desktop direkt mit NewsBlur. Mit Homeserver
holt dieser rund um die Uhr Artikel, solange er läuft. Der Desktop holt sich
dann alles vom Server, auch wenn er selbst wochenlang aus war.

## Installation auf Proxmox (LXC mit Docker)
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

## Seite fürs Handy
Der Homeserver liefert auch eine Webseite zum Lesen am Handy: Überblick, alle Artikel, Gemerktes, Blogs und Suche.
Artikel lassen sich dort merken und als gelesen oder ungelesen markieren, das landet auf allen Geräten und bei NewsBlur.
Regeln für Wörter wirken mit, angelegt werden sie in der App.

In den Listen geht das auch per Wischen: nach rechts gelesen oder ungelesen, nach links merken. Bei einem
zugeklappten Thema gilt „gelesen“ für alle Berichte dazu. Ist „Ungelesen“ an, verschwindet Gelesenes sofort, „Rückgängig“
holt es zurück. Hat ein Thema noch ungelesene Berichte, steht dort einer davon vorne.

Neue Artikel lädt der Homeserver nach jedem Sync vorab komplett, einen nach dem anderen (ungelesene der letzten drei
Tage). Abschalten lässt sich das je Blog über „Vorab laden“ in der Liste des Blogs. Fehlt ein Text noch, erscheint
beim Öffnen der Anriss, und der Server lädt ihn nach. Gespeicherte Texte findet auch die Suche. Verlangt ein Blog
erst eine Zustimmung zu Cookies oder Geld, steht ein Hinweis über dem Artikel. Solche Artikel kann die App am
Rechner laden und an den Server geben, siehe [Bedienung](bedienung.md#seiten-mit-cookie-abfrage). Adressen im Heimnetz ruft der Server
dabei nicht auf.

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

## Ohne Docker
```
cargo build --release -p reader
./target/release/reader login
./target/release/reader serve     # lauscht auf 0.0.0.0:7070, Sync alle 30 Min.
```
`serve` gibt beim Start den passenden Config-Block samt Token aus
(später erneut mit `reader token`). Optionen: `--listen 0.0.0.0:7070`, `--every 30`.

Den Block wie in Schritt 5 in die `config.toml` des Desktops eintragen.

## Verhalten beim Sync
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
