# Deployment mit Docker und rootless Podman

::: info Version 1
Diese Seite beschreibt Version 1. Die Installation von YTMDL 2 steht unter [Getting Started](/getting-started).
:::

## Zielarchitektur

```text
Browser
   │
   ▼
ytmdl-frontend        Nginx Alpine
   │  /       → statisches Webfrontend
   │  /api/*  → backend:8080
   ▼
ytmdl-backend         Go-Backend, REST API, SSE, Job Queue, Worker,
   │                  yt-dlp, ffmpeg, ffprobe
   ▼
ytmdl-db              PostgreSQL 18 (postgres:18-alpine)
```

Alle drei Container liegen im dedizierten Bridge-Netz `ytmdl-net` und sprechen
sich ausschließlich über ihre Compose-Service-Namen (`db`, `backend`, `frontend`)
an — nie über IP-Adressen. Nach außen ist ausschließlich Port 8080 am Frontend
veröffentlicht.

Der Worker ist Teil desselben Go-Prozesses wie die API; es gibt bewusst keinen
eigenen Worker-Container und keine zusätzliche Queue-Infrastruktur.

> [!NOTE]
> Für NAS-Apps und Hosts, die nur ein Image referenzieren wollen, gibt es
> zusätzlich das Einzel-Image `ghcr.io/der-felix/ytmdl` mit
> `compose.all-in-one.yaml`: Das Backend liefert das Webfrontend selbst aus,
> neben PostgreSQL läuft nur ein Container. `ytmdlctl update` verwaltet nur das
> hier beschriebene Zwei-Image-Layout. Siehe [Single image](/single-image).

Das Backend-Image besteht aus einem Go-Builder auf `golang:alpine` und einem
separaten Alpine-Runtime-Image. Die Runtime enthält nur die statische
Backend-Binary sowie `yt-dlp`, `ffmpeg`, `ffprobe` und CA-Zertifikate — keinen
Go-Compiler. `yt-dlp` wird in einer fest gepinnten Version aus PyPI installiert
(Wheel-Hash geprüft), nicht aus dem Alpine-Paket, und löst YouTubes
Player-Challenges mit `deno` und `yt-dlp-ejs` aus Alpine. Der Backend-Prozess und alle gestarteten Werkzeuge laufen als
UID/GID `10001`, nicht als root.

`/app` und die Binary bleiben root-owned und für den Dienstbenutzer nur
les-/ausführbar. Flüchtige Tool-Caches liegen unter `/tmp/musicdl`; persistent
beschreibbar sind ausschließlich `/data` und `/music`. Der Katalog liegt
vollständig in PostgreSQL.

## Voraussetzungen

* Podman 5 oder neuer, rootless (oder Docker Compose V2)
* Ein Compose-Provider: Empfohlen wird der native Compose V2-Provider (`podman-compose-subcommand` / Docker Compose Plugin).
  > [!NOTE]
  > Die Python-Implementierung `podman-compose` (Version 1.3.x oder älter) ist mit den Compose v2-Optionen und User-Namespace-Mappings (`keep-id`) von YTMDL teilweise inkompatibel. Der Host-Updater `ytmdlctl` erkennt diesen Provider im Preflight und blockiert Änderungen zum Schutz der Installation.
* Ausgehende Netzverbindung für die Provider-APIs und die Downloads

## Installation der offiziellen Images

Der geprüfte Einstieg ist das versionierte Paket aus dem
[v1.15.0 Release](https://github.com/Der-Felix/ytmdl/releases/tag/v1.15.0).
Die [Schnellstartanleitung](/getting-started) beschreibt Download, Prüfsumme und
`python3 scripts/install.py --engine docker` beziehungsweise `--engine podman`.
Der Installer bereitet ausschließlich neue Verzeichnisse vor. Vorhandene
Installationen werden mit dem verifizierten v1-CLI [aktualisiert](/updates).

Manuelle Befehle für die offiziellen Images wählen die Dateien ausdrücklich:

```sh
docker compose -f compose.ghcr.yaml ps
podman compose -f compose.ghcr.yaml -f compose.ghcr.podman.yaml ps
```

`compose.ghcr.podman.yaml` ergänzt ausschließlich das rootless UID-Mapping.
Host-spezifische Overrides werden als letzte Datei angegeben. `ytmdlctl` wählt
beide Dateien bei Podman und vorhandene Host-Overrides automatisch.

Compose startet zuerst `ytmdl-db`, wartet auf dessen Healthcheck und startet
danach `ytmdl-backend`. Zusätzlich wartet das Backend beim Start selbst noch bis
zu `MUSICDL_DB_STARTUP_TIMEOUT` (Standard 90s) mit exponentiellem Backoff auf die
Datenbank. `depends_on` ist also nur eine Beschleunigung — die Anwendung
verlässt sich nicht darauf und startet auch dann korrekt, wenn die Datenbank
erst Sekunden später bereit ist.

## Netzwerk

```yaml
networks:
  ytmdl-net:
    name: ytmdl-net
    driver: bridge
    ipam:
      config:
        - subnet: 172.31.250.0/28
```

| Eigenschaft | Wert |
| --- | --- |
| Name | `ytmdl-net` |
| Treiber | `bridge` |
| Subnetz | `172.31.250.0/28` (16 Adressen, Gateway `172.31.250.1`) |
| `internal` | **nein** |

Ein `/28` reicht für diesen Stack und reserviert nicht unnötig ein ganzes `/24`.
Das Netz ist bewusst **nicht** `internal: true`: das Backend braucht ausgehenden
HTTPS-Zugriff für YouTube, YouTube Music, die Spotify-API, `yt-dlp` und die
Cover-Downloads.

Container erhalten ihre Adressen dynamisch aus diesem Subnetz. Es sind keine
statischen IPs konfiguriert, und keine Konfiguration verweist auf eine
IP-Adresse — die Auflösung läuft über die Service-Namen:

```sh
podman exec ytmdl-backend getent hosts db
# 172.31.250.2   db.dns.podman  db.dns.podman db
```

### Subnetz-Kollision

`172.31.250.0/28` liegt in einem privaten RFC1918-Bereich und kann theoretisch
mit einem vorhandenen LAN-, VPN- oder anderen Container-Netz kollidieren.
Falls das passiert, kann für den offiziellen Stack `YTMDL_NETWORK_SUBNET`
in `.env` auf ein freies Subnetz gesetzt werden. Es ist keine Anpassung
an anderer Stelle nötig, weil die Container über DNS-Service-Namen und nicht
über fest codierte IP-Adressen kommunizieren. Eine automatische
Netzwerkerkennung gibt es bewusst nicht.

## Ports

| Container | Host-Port | Begründung |
| --- | --- | --- |
| `ytmdl-frontend` | `8080:8080` | Webfrontend & API-Reverse-Proxy |
| `ytmdl-backend` | — | nur über `ytmdl-net` erreichbar |
| `ytmdl-db` | — | nur über `ytmdl-net` erreichbar |

PostgreSQL und Backend veröffentlichen bewusst keinen direkten Host-Port. Der
Frontend-Nginx nimmt Anfragen entgegen, liefert statische Assets aus und leitet
`/api/*` über `ytmdl-net` an `backend:8080` weiter.

## Environment

Alle Werte kommen aus `.env`. Secrets gehören ausschließlich dorthin;
`.env.example` enthält nur Beispielwerte und `.env` ist von Git ausgeschlossen.

Die Backend-Variablen behalten das Präfix `MUSICDL_*`; das ist der bestehende,
getestete Vertrag des Backends und wurde nicht aus kosmetischen Gründen auf
`YTMDL_*` umbenannt. `YTMDL_*` benennt nur die reinen Compose-/Build-Werte.

| Variable | Bedeutung |
| --- | --- |
| `POSTGRES_DB`, `POSTGRES_USER`, `POSTGRES_PASSWORD` | Initialisierung von `ytmdl-db` |
| `MUSICDL_DATABASE_URL` | Verbindungs-URL des Backends, z. B. `postgres://ytmdl:pw@db:5432/ytmdl?sslmode=disable` |
| `MUSICDL_LISTEN_ADDR` | HTTP-Listener, Standard `0.0.0.0:8080` |
| `MUSICDL_LIBRARY` | Bibliothekspfad im Container, Standard `/music` |
| `MUSICDL_CONCURRENT_DOWNLOADS` | Start-Wert der parallel verarbeiteten Tracks (1–16); in den Einstellungen auch automatisch pro YouTube-Account |
| `MUSICDL_YTDLP`, `MUSICDL_FFMPEG`, `MUSICDL_FFPROBE` | Pfade der Werkzeuge |
| `MUSICDL_DB_MAX_CONNS`, `MUSICDL_DB_MIN_CONNS` | Grenzen des Connection Pools (Standard 24/2) |
| `MUSICDL_DB_MAX_CONN_LIFETIME`, `MUSICDL_DB_MAX_CONN_IDLE_TIME` | Lebensdauer und Leerlauf einer Verbindung (Standard 30m/5m) |
| `MUSICDL_DB_CONNECT_TIMEOUT` | Timeout eines einzelnen Verbindungsversuchs (Standard 10s) |
| `MUSICDL_DB_STARTUP_TIMEOUT`, `MUSICDL_DB_STARTUP_BACKOFF` | Gesamtbudget und erster Backoff beim Warten auf PostgreSQL |
| `MUSICDL_DEEZER_REQUESTS_PER_SECOND`, `MUSICDL_DEEZER_BURST` | Deezer-Drosselung (Standard 8/s, Burst 5) |
| `MUSICDL_DEEZER_MAX_RETRIES`, `MUSICDL_DEEZER_RETRY_BACKOFF`, `MUSICDL_DEEZER_MAX_RETRY_BACKOFF` | Deezer-Retry-Grenzen (Standard 3, 500ms, 8s) |
| `MUSICDL_SUBSCRIPTIONS_ENABLED`, `MUSICDL_SUBSCRIPTION_SYNC_INTERVAL` | Künstler-Abonnements und Sync-Intervall (Standard true, 24h) |
| `MUSICDL_SUBSCRIPTION_CHECK_INTERVAL`, `MUSICDL_SUBSCRIPTION_RETRY_INTERVAL` | Scheduler-Prüfintervall und Retry-Intervall (Standard 15m, 1h) |
| `MUSICDL_SUBSCRIPTION_SYNC_TIMEOUT`, `MUSICDL_SUBSCRIPTION_BATCH_SIZE` | Sync-Timeout und Batch-Größe (Standard 30m, 25) |
| `YTDM_SPOTIFY_CLIENT_ID`, `YTDM_SPOTIFY_CLIENT_SECRET` | Optionaler Spotify-Metadatenprovider |
| `YTDM_COOKIEFILE` | Optionale `cookies.txt`, z. B. `/data/cookies.txt` |
| `YTMDL_VERSION`, `YTMDL_HOST_PORT`, `YTMDL_DATA_PATH`, `YTMDL_MUSIC_PATH` | nur von Compose gelesen |

Das Backend loggt die Verbindungs-URL nur ohne Passwort und schreibt Credentials
in keine Log- oder Fehlermeldung.

Die alten Variablen `MUSICDL_DATABASE` und `YTDM_DATABASE_PATH` zeigten auf eine
SQLite-Datei. Sie werden bewusst nicht mehr ignoriert, sondern führen zu einem
klaren Startfehler mit dem Hinweis auf `MUSICDL_DATABASE_URL`.

## Volumes

| Ziel | Inhalt | Typ |
| --- | --- | --- |
| `ytmdl-postgres-data` → `/var/lib/postgresql` | PostgreSQL-Cluster | Named Volume |
| `./music` → `/music` | Musikbibliothek | Bind-Mount |
| `./data` → `/data` | optionale Laufzeitdateien wie `cookies.txt` | Bind-Mount |

Es liegt kein PostgreSQL-Datenverzeichnis im Projektrepository; der Cluster lebt
ausschließlich im Named Volume.

Das Image `postgres:18-alpine` legt seinen Cluster unter
`$PGDATA=/var/lib/postgresql/18/docker` an und deklariert sein Volume eine Ebene
darüber. Ein Mount auf das ältere `/var/lib/postgresql/data` lässt das Image mit
einer ausführlichen Fehlermeldung abbrechen; der Mount muss deshalb auf
`/var/lib/postgresql` liegen.

## Rootless Podman und Bind-Mounts

Die gemeinsame `compose.ghcr.yaml` funktioniert mit Docker. Podman ergänzt
`compose.ghcr.podman.yaml` mit `keep-id:uid=10001,gid=10001`, sodass der
rootless Container-Benutzer dem Backend-Benutzer entspricht. Der frische
Installer bereitet nur die neuen Verzeichnisse und den Guard-Marker vor und
prüft Schreibzugriff als Dienstbenutzer. Bestehende Daten werden nicht rekursiv
umgeschrieben.

`ytmdl-db` braucht kein `keep-id`: sein Cluster liegt in einem Named Volume,
dessen Eigentümer Podman im Benutzer-Namespace verwaltet. Für vorhandene
NAS-Mounts gelten die [Storage-Anleitungen](/storage/). Prüfe Rechte und Marker
im tatsächlichen Container-Mount, bevor du ein Update startest.

## Container-Härtung

Ab dieser Version härten die mitgelieferten Compose-Dateien (`compose.yaml`,
`compose.ghcr.yaml`, `compose.all-in-one.yaml`) und das TrueNAS-Beispiel in
[Ein Image](/single-image) jeden Dienst:

| Dienst | Root-Dateisystem | Capabilities | Beschreibbar (tmpfs) |
| --- | --- | --- | --- |
| `backend` / `ytmdl` | nur lesbar | keine | `/tmp` (256 MiB) |
| `frontend` | nur lesbar | `CHOWN`, `SETGID`, `SETUID` | `/etc/nginx/conf.d`, `/etc/nginx/ytmdl` (je 1 MiB), `/var/cache/nginx` (128 MiB), `/run` (1 MiB), `/tmp` (16 MiB) |
| `db` | nur lesbar | `CHOWN`, `DAC_READ_SEARCH`, `FOWNER`, `SETGID`, `SETUID` | `/var/run/postgresql` (1 MiB), `/tmp` (64 MiB) |

Alle Dienste laufen mit `cap_drop: [ALL]` und
`security_opt: [no-new-privileges:true]`; ein Prozess kann sich also auch über
ein setuid-Programm keine Rechte verschaffen. Daneben bleiben nur die Volumes
und Bind-Mounts beschreibbar: `/data` und `/music` beim Backend, das
Datenbank-Volume bei PostgreSQL.

- **Backend:** läuft als UID 10001 und braucht keine Capability. In `/tmp`
  liegen `HOME`, der yt-dlp-Cache und der Deno-Cache (`/tmp/musicdl`), zusammen
  wenige MB. Downloads, Umwandlung und Tagging arbeiten im Staging unter
  `/data/staging`, nie in `/tmp` — auch mit 16 Workern landet dort keine
  Audiodatei. Ein tmpfs belegt RAM nur für seinen Inhalt; die Grenze von
  256 MiB ist eine Obergrenze, keine Reservierung. Wer `MUSICDL_STAGING_DIR`
  oder `YTDM_TEMP_DIR` auf einen Pfad unter `/tmp` gesetzt hat, muss sie auf
  einen Pfad unter `/data` umstellen, sonst bricht der Download am Limit ab.
- **Frontend:** Der nginx-Masterprozess startet als root, übergibt seine
  Temp-Verzeichnisse dem Benutzer `nginx` und startet die Worker als dieser
  Benutzer; dafür braucht er genau `CHOWN`, `SETGID` und `SETUID`. Ohne sie
  bricht nginx beim Start ab. `/var/cache/nginx` nimmt gepufferte Uploads auf
  (bis 26 MiB je Anfrage); die API-Antworten puffert nginx nicht.
- **PostgreSQL:** Der Entrypoint des offiziellen Images läuft als root, legt
  `/var/run/postgresql` an, übergibt Datenverzeichnis und Socket-Verzeichnis
  dem Benutzer `postgres` und wechselt dann mit `su-exec` zu ihm. Dafür
  braucht er die fünf genannten Capabilities; der Datenbankserver selbst läuft
  danach ohne jede Capability. Ein neues leeres Bind-Mount-Verzeichnis für
  `/var/lib/postgresql` muss root gehören (so legt es Docker oder TrueNAS
  an); ein bestehender Cluster funktioniert unverändert.

`ytmdlctl backup`, Restore mit `pg_restore`/`psql` über `compose exec`, die
Healthchecks und `userns_mode: keep-id` unter rootless Podman funktionieren mit
der Härtung wie zuvor.

### Härtung für bestehende Installationen übernehmen

Bestehende Installationen behalten ihre eigenen Compose-Dateien:
`ytmdlctl update` schreibt sie nie um und erstellt `db` nie neu. Solange die
eigenen Dateien bleiben, ändert sich deshalb nichts. Wer beim Update die
`compose.ghcr.yaml` des neuen Releases übernimmt, bekommt die Härtung für
`backend` und `frontend` mit dem nächsten `ytmdlctl update`, das diese beiden
Container neu erstellt; `db` läuft weiter wie bisher, bis Schritt 3 ihn einmal
neu erstellt. Vollständig übernehmen lässt sich die Härtung so:

1. Ein Backup anlegen: `ytmdlctl backup`.
2. Die Einstellungen ergänzen, entweder durch die `compose.ghcr.yaml` dieses
   Releases (eigene Änderungen daran vorher übertragen) oder, ohne die Datei
   anzufassen, mit einer `compose.ghcr.override.yaml` (siehe unten), die
   `ytmdlctl` automatisch einbindet:

   ```yaml
   services:
     db:
       read_only: true
       cap_drop: [ALL]
       cap_add: [CHOWN, DAC_READ_SEARCH, FOWNER, SETGID, SETUID]
       security_opt: [no-new-privileges:true]
       tmpfs:
         - /var/run/postgresql:size=1m,mode=1777
         - /tmp:size=64m,mode=1777
     backend:
       read_only: true
       cap_drop: [ALL]
       security_opt: [no-new-privileges:true]
       tmpfs:
         - /tmp:size=256m,mode=1777
     frontend:
       read_only: true
       cap_drop: [ALL]
       cap_add: [CHOWN, SETGID, SETUID]
       security_opt: [no-new-privileges:true]
       tmpfs:
         - /etc/nginx/conf.d:size=1m,mode=1777
         - /etc/nginx/ytmdl:size=1m,mode=1777
         - /var/cache/nginx:size=128m,mode=1777
         - /run:size=1m,mode=1777
         - /tmp:size=16m,mode=1777
   ```

3. Alle drei Container einmal neu erstellen; das Datenbank-Volume bleibt dabei
   erhalten:

   ```sh
   podman compose -f compose.ghcr.yaml -f compose.ghcr.podman.yaml -f compose.ghcr.override.yaml up -d
   # oder: docker compose -f compose.ghcr.yaml -f compose.ghcr.override.yaml up -d
   ```

4. Prüfen, dass alle Dienste `healthy` sind, und die Capabilities ansehen:

   ```sh
   podman exec ytmdl-backend grep -E 'CapEff|NoNewPrivs' /proc/1/status
   # CapEff: 0000000000000000, NoNewPrivs: 1
   ```

Für das Einzel-Image gelten dieselben Blöcke für `db` und `ytmdl` (Dienst
`ytmdl` statt `backend`, ohne `frontend`) in `compose.all-in-one.yaml`; die
TrueNAS-App wird mit dem vollständigen YAML aus [Ein Image](/single-image)
neu bereitgestellt. Wer eine Einstellung zurücknehmen muss, entfernt den
Block wieder und erstellt die Container erneut.

## Healthchecks

```sh
podman compose -f compose.ghcr.yaml -f compose.ghcr.podman.yaml ps
curl -fsS 'http://127.0.0.1:8080/api/v1/health?scope=essential'
```

`ytmdl-db` prüft sich mit `pg_isready`. Der Containercheck des Backends mit
`scope=essential` prüft nur, ob der Prozess antwortet und ob die
PostgreSQL-Verbindung funktioniert. Externe Dienste wie Spotify oder
YouTube Music werden dabei nie angefragt. Die Containerchecks werten nur den
HTTP-Status aus.

`GET /api/v1/health` ohne `scope` ergänzt lokale Diagnosen für `yt-dlp`,
`ffmpeg` und `ffprobe`. Ein fehlendes Werkzeug ergibt den Status `degraded`,
aber weiterhin HTTP 200. Nur eine nicht erreichbare Datenbank macht den Check
mit HTTP 503 ungesund.

Ohne Anmeldung nennt die Antwort nur den Gesamtstatus und ob die Datenbank
antwortet. Version, Laufzeit, die einzelnen Prüfungen mit ihren Texten und die
Funktionen des Servers sieht nur, wer angemeldet ist (jede Rolle). Die laufende
Version zeigt auch das Backend selbst, ohne Konfiguration und Datenbank:

```sh
podman compose -f compose.ghcr.yaml -f compose.ghcr.podman.yaml exec -T backend /app/musicdl -version
```

## Frontend-Proxy und DNS

`ytmdl-frontend` liefert `/` statisch aus und reicht `/api/*` an `backend:8080`
weiter. Der Upstream steht dabei bewusst in einer nginx-Variablen:

```nginx
set $ytmdl_backend http://backend:8080;
proxy_pass $ytmdl_backend;
```

Mit einem literalen Host löst nginx den Namen einmalig beim Start auf und behält
die Adresse für die gesamte Laufzeit. Nach `podman compose up -d
--force-recreate backend` hat der Backend-Container eine andere IP, und der
Proxy antwortet dann dauerhaft mit `502`. Über eine Variable findet die
Auflösung pro Anfrage statt.

Dafür braucht nginx einen expliziten `resolver`. Dessen Adresse hängt vom
Subnetz von `ytmdl-net` ab, weshalb sie nicht fest in der Konfiguration steht:
`docker-entrypoint.d/15-resolver.envsh` liest beim Start den ersten
`nameserver` aus `/etc/resolv.conf` des Containers und setzt ihn in die Vorlage
ein. Ein geändertes Subnetz erfordert deshalb keine Anpassung am Frontend.

Steht ein eigener Reverse-Proxy vor `ytmdl-frontend`, sieht nginx für jeden
Browser dessen Adresse. `NGINX_TRUSTED_PROXIES` in `.env` nennt diesen Proxy
(Adresse oder CIDR-Bereich, mehrere durch Komma getrennt).
`docker-entrypoint.d/18-trusted-proxies.sh` schreibt daraus beim Start zwei
Listen, die die Konfiguration einbindet: Nur von diesen Gegenstellen übernimmt
nginx die Browser-Adresse aus `X-Forwarded-For` und das Schema aus
`X-Forwarded-Proto`. Ohne Eintrag bleibt es beim bisherigen Verhalten, und alle
Anmeldeversuche zählen gegen die Adresse des Proxys. Ein Eintrag, der keine
Adresse ist, beendet den Container beim Start.

Jede Antwort trägt genau eine `Content-Security-Policy`, `X-Frame-Options` und
`X-Content-Type-Options`. Die Header stehen in einer gemeinsamen Datei
(`/etc/nginx/ytmdl-security-headers.conf`), die jeder `location`-Block
einbindet, weil ein `add_header` in einem Block die geerbten verwirft. Für
`/api/` verwirft nginx die gleichnamigen Header des Backends. Die Richtlinie
selbst steht in `nginx.conf` (`map $uri $ytmdl_csp`) und muss mit der des
Backends übereinstimmen; ein Test prüft das. `NGINX_HSTS_MAX_AGE` schaltet
`Strict-Transport-Security` für Anfragen ein, die über HTTPS über einen Proxy
aus `NGINX_TRUSTED_PROXIES` kamen; `docker-entrypoint.d/19-hsts.sh` prüft den
Wert beim Start. Lies vorher [Sicherheit → HSTS](/security#hsts).

`index.html` wird mit `Cache-Control: no-cache, must-revalidate` ausgeliefert,
die Dateien unter `/assets/` mit `immutable`. Nur die Assets tragen einen
Inhalts-Hash im Namen; eine gecachte `index.html` würde nach einem Update
weiterhin auf die Bundles der vorherigen Version zeigen.

Der SSE-Strom `/api/v1/events` läuft durch denselben `location`-Block mit
`proxy_buffering off`, damit Ereignisse den Browser sofort erreichen.

## CI und Release über GitHub Actions

Die Entwicklung findet ausschließlich in
[Der-Felix/ytmdl auf GitHub](https://github.com/Der-Felix/ytmdl) statt.
Pull Requests integrieren Änderungen nach `dev`; `main` bleibt der geprüfte
stabile Stand. Promotion nach `main`, Release und Deployment sind separate Schritte.

Workflows unter `.github/workflows/`:

| Workflow | Auslöser | Aufgabe |
| --- | --- | --- |
| `ci.yml` | PR gegen `dev`/`main`, Push auf `dev` | Tests und Builds; veröffentlicht nichts |
| `release.yml` | Tag `v*`, manueller Qualifikationslauf | Release-Qualifikation; Veröffentlichung nur bei Release-Tag |
| `upgrade-qualification.yml` | Manueller Lauf | Upgrade-Qualifikation gegen veröffentlichte Images; veröffentlicht nichts |
| `qualify-upgrades.yml` | Aufruf durch `release.yml` und `upgrade-qualification.yml` | Ein paralleler Upgrade-Lauf je Quellversion aus `scripts/upgrade-sources.json` |
| `pages.yml` | Push auf `main`, manueller Lauf | Dokumentations-Deployment |
| `govulncheck.yml` | Wöchentlich (vom Standard-Branch), manueller Lauf | `govulncheck` gegen das Backend, wie der gleichnamige Job in `ci.yml` |

Der `GITHUB_TOKEN` jedes Workflows ist standardmäßig nur lesend
(`contents: read`). Schreibrechte bekommt nur der Job, der sie braucht: in
`release.yml` `images` (Kandidaten-Images pushen), `publish` (Release anlegen,
Version und `latest` taggen) und `cleanup` (Kandidaten löschen); `version`
hat `contents: write` nur, weil GitHub Entwurfs-Releases nur Tokens mit
Schreibrecht zeigt. In `pages.yml` darf nur der Deploy-Job Pages schreiben.
Checkouts behalten keine Git-Zugangsdaten, außer wo ein Schritt danach
`git fetch` ausführt. Dependabot und `govulncheck` beschreibt
[Development](/development#dependencies-dependabot-and-govulncheck).

CI und Release-Qualifikation starten PostgreSQL 18 als isolierten Test-Service
und setzen `MUSICDL_TEST_DATABASE_URL`. Die Test-Zugangsdaten gelten ausschließlich
für den kurzlebigen Dienst. Sie werden nicht für Deployments verwendet.

### Versionierung und Registry

Der Release-Workflow prüft den Versions-Tag gegen `.release-version`, qualifiziert
die Artefakte und veröffentlicht freigegebene Images unter
`ghcr.io/der-felix/ytmdl-backend:<version>`,
`ghcr.io/der-felix/ytmdl-frontend:<version>` und dem Einzel-Image
`ghcr.io/der-felix/ytmdl:<version>`. Erst nach erfolgreicher Qualifikation
werden bei stabilen Releases `latest`, `X.Y` und `X` auf die geprüften Digests
gesetzt, jeweils nur, wenn das Release das neueste stabile seiner Linie ist;
Release Candidates verschieben keinen dieser Tags. Die Registry-Anmeldung im
GitHub-Workflow verwendet den kurzlebigen `GITHUB_TOKEN`.

Entwicklungs-PRs ändern weder Release-Tags noch Production. `compose.yaml`
baut lokal; `compose.ghcr.yaml` beschreibt den offiziellen veröffentlichten Stack.
Für einen tatsächlichen Release oder Rollout gilt der separat freigegebene Ablauf.

## Lokale Anpassungen mit `compose.ghcr.override.yaml`

Für host-spezifische Ergänzungen zum offiziellen GHCR-Stack gibt es eine
optionale Override-Datei `compose.ghcr.override.yaml` im Projektverzeichnis
(neben `compose.ghcr.yaml`). Sie ist in `.gitignore` eingetragen und bleibt
damit lokal — Updates überschreiben sie nie.

`ytmdlctl` bindet diese Datei automatisch ein. Bei Podman folgt sie nach
`compose.ghcr.podman.yaml`, damit die lokalen Einstellungen zuletzt gelten.

Typischer Einsatz: einen zusätzlichen Bind-Mount oder eine Umgebungsvariable
ergänzen, ohne die versionierte `compose.ghcr.yaml` zu verändern. Beispiel
(mappt eine Host-Cookie-Datei in den Backend-Container; Pfad kommt aus `.env`):

```yaml
services:
  backend:
    volumes:
      - ${YTMDL_YOUTUBE_COOKIE_PATH:?YTMDL_YOUTUBE_COOKIE_PATH must be set in .env}:/run/secrets/ytmdl-youtube.cookies.txt:rw,Z
```

Compose führt die beiden Dateien nach den üblichen Override-Regeln zusammen
(zuletzt genannte Datei gewinnt bei gleichem Schlüssel; Listen wie `volumes`
werden ergänzt).

### Automatische Einbindung durch `ytmdlctl`

`ytmdlctl` (in der Version mit dieser Funktion) hängt `-f
compose.ghcr.override.yaml` automatisch an **jeden** Compose-Aufruf an, sobald

* die aufgelöste Compose-Datei `compose.ghcr.yaml` heißt **und**
* `compose.ghcr.override.yaml` im selben Verzeichnis existiert.

Das gilt für alle intern ausgeführten Compose-Operationen (`ps`, `port`,
`pull`, `up`, `stop`, `exec`, `config` …), also auch für `ytmdlctl update`,
`ytmdlctl backup` und `ytmdlctl rollback`. Es ist keine zusätzliche Option
nötig; fehlt die Datei, verhält sich `ytmdlctl` unverändert.

### Manueller Aufruf mit beiden Dateien

Ohne `ytmdlctl` beide `-f`-Dateien in fester Reihenfolge angeben:

```sh
podman compose -f compose.ghcr.yaml -f compose.ghcr.podman.yaml -f compose.ghcr.override.yaml up -d
# oder: docker compose -f compose.ghcr.yaml -f compose.ghcr.override.yaml up -d
```

### Ältere `ytmdlctl`-Versionen

`ytmdlctl`-Versionen ohne diese Funktion binden die Override-Datei **nicht**
automatisch ein und akzeptieren pro Aufruf nur ein einziges `-f`/`--file`.
In dem Fall:

* `ytmdlctl` auf eine Version mit Override-Unterstützung aktualisieren, **oder**
* die Lifecycle-Schritte übergangsweise direkt über `podman compose` /
  `docker compose` mit beiden `-f`-Dateien ausführen. Dabei entfallen die
  transaktionalen Schutzmechanismen von `ytmdlctl` (verifizierter
  Pre-Update-Backup, Digest-Prüfung, Rollback) — nur als kurzfristiger Behelf
  verwenden.

## Stop, Restart und Recovery

```sh
podman compose -f compose.ghcr.yaml -f compose.ghcr.podman.yaml stop
podman compose -f compose.ghcr.yaml -f compose.ghcr.podman.yaml start
```

Podman sendet SIGTERM direkt an `/app/musicdl`. Das Backend sperrt daraufhin
neue Jobs, trennt Event-Streams, fährt HTTP herunter, beendet Worker und die
gesamte `yt-dlp`/`ffmpeg`-Prozessgruppe, setzt unterbrochene Arbeit zurück,
schließt den Datenbankpool und beendet sich mit Exit-Code 0. Die
`stop_grace_period` von 40s ist dafür großzügig bemessen; im Test dauert der
Shutdown ein bis zwei Sekunden.

Das Recovery-Verhalten ist deterministisch und gilt gleichermaßen für einen
sauberen SIGTERM, einen Absturz und einen Host-Neustart. Beim Herunterfahren und
noch einmal beim Start gilt:

```text
Job nicht terminal        → queued
JobItem in matching /
downloading / tagging     → pending (startet erneut bei matching)
Bereits fertige JobItems  → bleiben completed / failed / skipped
```

Damit bleibt kein Job dauerhaft in `downloading` stehen, kein Track wird doppelt
heruntergeladen und keine Datei doppelt zugeordnet.

## Backup und Restore

> [!TIP]
> Für Installationen mit den offiziellen GHCR-Images ist `ytmdlctl backup`
> (verifizierter `pg_dump -Fc` inkl. `pg_restore --list`-Prüfung) der empfohlene
> Weg. Details, Umfang und Grenzen: [Updates & Wartung → Datenbank-Backups](/updates#database-backups).
> Die folgenden Compose-Befehle sind der manuelle Unterbau und funktionieren mit
> jeder Variante.

Sichern lassen sich Katalog und Bibliothek getrennt. Der Datenbank-Dump enthält
**nur** den Katalog (Nutzer, Künstler, Alben, Tracks, Jobs, Playlists, Audits) —
die Audiodateien unter `./music` und optionale Dateien unter `./data`
(z. B. `cookies.txt`, hochgeladene Session-Cookies) müssen separat gesichert
werden. `./data/cache` braucht keine Sicherung: Dort liegen nur verkleinerte
Cover, die der Server bei Bedarf neu erzeugt.

```sh
# Datenbank sichern
podman compose exec -T db \
  pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" -Fc --no-owner > ytmdl.dump

# Bibliothek sichern
tar -czf music.tar.gz music
```

Zurückspielen:

```sh
podman compose up -d db
podman compose exec -T db \
  pg_restore -U "$POSTGRES_USER" -d "$POSTGRES_DB" --clean --if-exists --no-owner < ytmdl.dump
podman compose up -d
```

Ein Klartext-Dump funktioniert genauso:

```sh
podman compose exec -T db pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" > ytmdl.sql
podman compose exec -T db psql -U "$POSTGRES_USER" -d "$POSTGRES_DB" < ytmdl.sql
```

Ein normales `podman compose down` entfernt Container und Netz, aber keine
Daten: das Volume `ytmdl-postgres-data` und `./music` bleiben erhalten, und
`ytmdl-net` wird beim nächsten `up` mit demselben Subnetz neu angelegt. Nur
`podman compose down -v` löscht das Volume und damit den Katalog.

## Update

**Offizielle Images (`compose.ghcr.yaml`):** `YTMDL_VERSION` in `.env` anheben
und `ytmdlctl update` ausführen — transaktional, mit verifiziertem
Pre-Update-Backup, Digest-Prüfung und Rollback. Siehe
[Updates & Wartung mit `ytmdlctl`](/updates).

**Lokaler Build (`compose.yaml`):**

```sh
git pull
podman compose down
podman compose build --no-cache
podman compose up -d
```

Migrationen laufen in beiden Fällen automatisch beim Start und sind gegen
parallele Starts durch einen Advisory Lock abgesichert. Updates von Alpine,
`yt-dlp`, `ffmpeg` oder PostgreSQL erfolgen reproduzierbar über ein neues Image
bzw. einen neuen Build, nicht durch Änderungen im laufenden Container.

## Logs

```sh
podman compose logs -f backend
podman compose logs -f db
```

Das Backend schreibt strukturiertes JSON auf stdout (`YTDM_LOG_FORMAT=text` für
lesbare Zeilen). Query-Strings, Credentials und Datenbankpasswörter erscheinen
nicht im Log.

## Direkter Podman-Betrieb ohne Compose

```sh
podman network create --subnet 172.31.250.0/28 ytmdl-net
podman volume create ytmdl-postgres-data

podman run -d --name ytmdl-db \
  --network ytmdl-net --network-alias db \
  -e POSTGRES_DB=ytmdl -e POSTGRES_USER=ytmdl -e POSTGRES_PASSWORD=... \
  -v ytmdl-postgres-data:/var/lib/postgresql \
  docker.io/library/postgres:18-alpine

podman build -t ytmdl-backend -f Containerfile .
mkdir -p data music
podman run -d --name ytmdl-backend \
  --network ytmdl-net --network-alias backend \
  --userns=keep-id:uid=10001,gid=10001 \
  --env-file .env \
  -p 8080:8080 \
  -v "$(pwd)/data:/data:Z" \
  -v "$(pwd)/music:/music:Z" \
  ytmdl-backend
```

Die in `.release-version` abgelegte Version wird beim Build eingebettet. Ein
expliziter Buildwert ist ebenfalls möglich:

```sh
podman build --build-arg VERSION=0.4.0 -t ytmdl-backend:0.4.0 .
```

Podmans standardmäßiges OCI-Imageformat ignoriert Healthcheck-Metadaten aus
einem Containerfile. `compose.yaml` setzt den identischen Check deshalb
zusätzlich beim Erzeugen des Containers. Wer das Image direkt mit eingebettetem
Healthcheck verwenden möchte, baut es im Docker-v2-Imageformat:

```sh
podman build --format=docker -t ytmdl-backend .
```

## Frontend-Container: ytmdl-frontend

Der Frontend-Container wird als Multi-Stage-Build gebaut:

```text
Bun (Stage 1)  →  Frontend-Build  →  dist/  →  nginx:alpine (Stage 2)
```

Bun bleibt dabei reines Build-Werkzeug und läuft nicht als Produktions-Webserver.
Nginx liefert die kompilierten statischen Assets aus, fängt SPA-Routen ab und
leitet `/api/*` unbuffered (SSE-fähig) an das Backend weiter:

```yaml
  frontend:
    build:
      context: ./frontend
      dockerfile: Containerfile
    image: ytmdl-frontend:${YTMDL_VERSION:-local}
    container_name: ytmdl-frontend
    depends_on:
      backend:
        condition: service_healthy
    ports:
      - "${YTMDL_HOST_PORT:-8080}:8080"
    networks:
      - ytmdl-net
    healthcheck:
      test:
        - CMD
        - wget
        - -q
        - -O
        - /dev/null
        - http://127.0.0.1:8080/
      interval: 15s
      timeout: 5s
      start_period: 5s
      retries: 3
    restart: unless-stopped
```
