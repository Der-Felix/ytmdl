# Changelog

## Unreleased

- The standalone Rust server prepares personal mixes in the background. New selections include daily and weekly mixes, recent releases from subscriptions, energy and calm mixes, and language mixes.
- Smart playlists can combine multiple artists, genres, song languages and a range of release years. Favorites appear as a permanent playlist with play, shuffle and queue controls.
- The full player puts artwork and playback first. Lyrics, queue, equalizer and audio settings open on demand. Web Audio supports a gain of up to 200% with the limiter active above 100%.
- The web interface keeps the subdued background when transparency is reduced, rounds the settings tabs and uses matching controls, confirmation dialogs and error screens.

Back up the database before applying schema 31. See the [smart playlist compatibility notes](docs/features/library-tools.md#intelligent-playlists) before reverting to 2.0.1.

## 2.0.1 — 2027-01-02

### Changes

- Home now requests the first four personal mixes. The server calculates artist preferences once for the whole selection.
- Downloads combine live updates and use indexed history counts. Playlist tiles load cover references without downloading entire playlists.
- A paused player docks in the desktop sidebar or occupies one row on phones. Mobile shortcuts and filters keep more space available for the library.
- Improved navigation, favorites sorting and cleanup when leaving the player and offline views. The new web suite checks 40 views with synthetic data.
- The [visual tour](https://github.com/Der-Felix/ytmdl/blob/v2.0.1/README.md#see-it-in-action) includes two silent demos and desktop and mobile screenshots.

### Upgrade

- Back up PostgreSQL and persistent volumes before updating from 2.0.0. Keep your existing configuration and volumes. Custom deployments need `YTMDL_RUST_MIGRATE=1` on the server for this upgrade. The migration to schema 30 adds two indexes on download items. Allow extra startup time for large queues.
- For v1 installations, follow the [offline import guide](https://github.com/Der-Felix/ytmdl/blob/v2.0.1/rust/README.md) and copy media separately. Apple apps are unchanged.

## 2.0.0 — 2027-01-02

### Changes

- YTMDL 2.0.0 brings a standalone Rust server, a Rust host CLI and a Rust/WebAssembly web player. The redesigned subscription page renders a window of rows for large collections. Switch between active and paused artists, search and apply batch actions, or open extra filters on narrow screens.

- **Breaking installation change.** Start a separate PostgreSQL 18 stack using the [v2 setup guide](https://github.com/Der-Felix/ytmdl/blob/v2.0.0/README.md#install-ytmdl-200). Keep your v1 database, media and configuration intact. The v1 installer and automatic updater cannot perform this migration. For existing accounts, playlists, subscriptions and jobs, see the [offline import instructions](https://github.com/Der-Felix/ytmdl/blob/v2.0.0/rust/README.md). Media files need a separate copy.

- Assets include Linux amd64 and arm64 container archives, Compose files, host CLIs for Linux and macOS (unsigned), checksums, scan results and software bills of materials. Apple apps are outside this release.

## 1.15.0 — 2026-12-19

Stable release of what v1.15.0-rc.1 to v1.15.0-rc.3 brought: hardening of sign-in, roles, HTTP answers, containers and the build; a library of 250,000 tracks that opens, sorts and searches without waiting; and the web app on phones, tablets and with large text, with one set of words for downloads, albums and lyrics. The code is that of v1.15.0-rc.3; only the version number changed.

### Changes

- **Hardening (v1.15.0-rc.1):** the first administrator needs the setup token from the server log (`ytmdlctl setup-token`). Plain users change only their own download jobs and may have at most 50 waiting ones (*Wartende Aufträge pro Benutzer*). Device sign-ins are limited per source and are confirmed with the last four characters of the code. The web app and the API are served with an enforced Content Security Policy, HSTS can be switched on, and `/api/v1/health` names version and checks only with a session. The shipped Compose files run every container read-only, without capabilities they do not need and with `no-new-privileges`. Go 1.26.12 and golang.org/x/net 0.64.0 fix 19 known vulnerabilities; govulncheck and Dependabot run regularly.
- **Large libraries (v1.15.0-rc.2):** lists, sorting and search read index tables, so 250,000 tracks, 30,000 albums and 2,500 artists open and search without waiting. Small covers are kept on the server. Case, accents, a leading “The” and, for artists, an article such as “Die” no longer count in the order.
- **Web app (v1.15.0-rc.3):** phones, narrow track lists, tablets and 125 percent text size keep every control reachable; the library search is readable; *Für dich* is grouped. The interface says *Download*, *Auftrag*, *Titel*, *Album* and *Songtext* consistently. The backend image installs Alpine's security updates when it is built.

The details of each step are in the sections of the three release candidates below.

### Before you update from v1.14.1

- The update migrates the database from schema 25 to schema 29 at the first start. Keep a verified backup: going back to v1.14.1 needs it. The first start takes longer than usual while the index tables are filled (about 15 seconds with 250,000 tracks on the test machine); do not stop the container meanwhile.
- An instance without an account needs the setup token from the server log for its first administrator. Scripts that call `POST /api/v1/auth/setup` must send it as `setup_token`.
- Jobs that plain users queued before the update have no owner, so only administrators can change them.
- Behind a reverse proxy, `MUSICDL_TRUSTED_PROXIES` (two-image layout: `NGINX_TRUSTED_PROXIES`) must name that proxy.
- Monitors that read `version` from `/api/v1/health` without signing in get only `status` and `checks.database`; container health checks keep working.
- If you take the new Compose files and `MUSICDL_STAGING_DIR` or `YTDM_TEMP_DIR` points below `/tmp`, move it below `/data` first; `/tmp` becomes a 256 MiB tmpfs.
- Lists and search results come in a new order, also in existing clients.

The complete notes are under *Before you update* of v1.15.0-rc.1 and v1.15.0-rc.2.

### Upgrade from v1.14.1 or a release candidate

Use the checksum-verified v1.15.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.15.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.15.0`; an installation on the
development channel names the stable channel for this step. With the single image,
take a database backup, set the image tag to `1.15.0` (or keep `latest`, `1.15` or
`1`) and recreate the stack. Coming from v1.15.0-rc.2 or v1.15.0-rc.3 the database
is already at schema 29 and no migration runs; from v1.15.0-rc.1 the step to
schema 29 needs a verified backup. The release qualifies
v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1, v1.5.0, v1.6.0,
v1.6.1, v1.7.0, v1.7.1, v1.7.2, v1.8.0, v1.9.0, v1.10.0, v1.10.1, v1.11.0, v1.11.1,
v1.11.2, v1.11.3, v1.11.4, v1.12.0, v1.12.1, v1.12.2, v1.13.0, v1.13.1, v1.14.0 and v1.14.1
sources with Docker and rootless Podman. Protect the media separately; the database
dump does not contain music files.

## 1.15.0-rc.3 — 2026-12-19

Third release candidate for the development channel: the web app on phones, tablets and with large text, and one set of words for downloads, albums and lyrics. The server's code and the database are unchanged; the backend image gets Alpine's security updates.

### Changes

- **Clear words in the web app:** a *Download* is the activity, the area and a single file; an *Auftrag* is a queued request that can hold several tracks (*Deine Aufträge*, *offene Aufträge*); a *Titel* is a single track. Single works are called *Album* and *Alben* everywhere, including page titles, download actions, job states and subscription messages; *Release-Typen* and *Release-Filter* in settings and subscriptions and the program versions keep their names. *Lyrics* and *Liedtext* became *Songtext* and *Songtexte*, and *Warteschlange* now means only the player's queue. The download area's start page is *Übersicht*, the search for new music *Suche*, and the listening start page *Start*; on phones the bottom bar says *Abos*.
- **Settings say what they do:** *Parallele Verarbeitung* with *Automatisch nach Kapazität* (at least 2 and at most 16, after the downloads the sessions can serve at once) and the current limit; *Bandbreite pro Titel*, which applies to each yt-dlp call for one track (`--limit-rate`), so parallel downloads can use more together. A failed track reads *Titel konnte nicht heruntergeladen werden*, a track over its time limit *Zeitlimit für diesen Titel überschritten*. The notices of a provider pause say whether the check on a single track is pending or running.
- **Phones:** *Abmelden* stays clickable above the mini player (#170). Title and actions of the player's queue stay visible at 320 pixels (#172). A playback error leaves room for its description and puts *Erneut versuchen* below it (#173). The downloads page shows the first job before the statistics, which open under *Details* (#180). The library shows music before its tools: *Verwalten* gathers scan, compatibility, missing lyrics, tools and maintenance, the filter button counts active filters and *Filter zurücksetzen* stays visible (#175).
- **Narrow track lists:** on narrow screens the track table arranges its cells in two rows, keeps selection, playback and actions reachable, and gives each of the six cells its column header for screen readers (#176).
- **Tablets and large text:** mix cards on the start page and *Für dich* come two to a row on tablets, and the mini player keeps room for the title and the favourite heart (#174). At 125 percent text size, navigation, *Weiterhören* and the mini player stay inside the screen (#182).
- **Readable library search:** the active track and *Alle Ergebnisse in Titeln anzeigen* have a contrast of 9.88 to 1 instead of 1.21 to 1 (#171); the browser check measures every background layer down to an opaque surface (#183).
- **Für dich in groups:** personal mixes are grouped by the server's `group` into discovery and looking back, genre mixes first in each group; mixes without a known group stay under *Weitere Mixe* (#179).
- **Unknown jobs and unavailable storage:** a queued job without a name reads *Unbekannter Auftrag* instead of *Unbekanntes Album*, on the downloads start page and in *Als Nächstes*, because a job can be an artist, a playlist or a single track. When the library storage cannot be written, the notice says that tracks wait until it is back and that tracks already downloaded are then moved into the library; before, it said only the latter, although without offline staging a track waits before its download.
- **Release qualification:** the browser test of the release workflow clicks *Album herunterladen*, the button's name since #178; with the old name the first two runs for this release candidate stopped before anything was published.
- **Alpine security updates in the backend image:** like the frontend and the single image, the backend image of the two-image layout installs the security updates Alpine has published for its pinned base when it is built (#187). With trivy 0.75.0 it has no critical finding, 7 instead of 14 high, 7 instead of 18 medium and 3 instead of 13 low; the rest has no newer package in Alpine 3.24 yet.

### Apple app (native preview, independent version)

- **Lists of the whole library (0.7.0, build 48):** artists, albums and tracks are one list each from the first to the last entry, read from the copy on the device while scrolling. Letters beside the lists jump anywhere; the order is the server's. Mac and Apple TV get a page *Titel*; the album page there can be sorted like on iPhone. Apple TV and filters the copy does not know read the same lists in windows from the server (`library.windows`). With 250,000 tracks, lists open in 24 to 97 ms (median) instead of 77 to 242 ms. Numbers and symbols now stand first. Older servers keep the lists in pages.
- **The library on the device (0.7.0, build 47):** with a server that reports `library.changes`, iPhone, iPad and Mac fetch the names of all artists, albums and tracks once and after that only what changed. The app can be used meanwhile; in Low Data Mode the first copy waits for another network or for *Jetzt laden*. *Einstellungen → Bibliothek auf diesem Gerät* shows state, size and duration; signing out deletes the copy. 250,000 tracks take 13 seconds in the simulator and 134 MB. Build 48 uses it for the lists. Older servers and Apple TV work as before.
- **Sorting all tracks on iPhone and iPad:** the order sits beside *Abspielen* and *Zufall*, as on the album page, instead of in the navigation bar, where its opening animation kept the view from coming to rest on slower devices (#186).
- **Measuring with a large library:** `apple/Scripts/library-server.py` runs the server of this checkout with the synthetic library of 250,000 tracks and covers on loopback, directly and as if it were 60 ms away. `apple/Scripts/measure.py` opens the app's lists and searches against it and prints times and memory (apple/README.md, "Measuring with a large library"). Only Debug builds can be measured; released builds do not change.

### Upgrade from v1.15.0-rc.2, v1.15.0-rc.1 or v1.14.1

This is a release candidate. It never becomes `latest`, and no stable
installation is offered it. The database stays at schema 29; coming from
v1.15.0-rc.2 there is no migration. With the two-image layout, use the
checksum-verified v1.15.0-rc.3 CLI from this release and run
`ytmdlctl update --channel development --target 1.15.0-rc.3 --dry-run` before
`ytmdlctl update --channel development --target 1.15.0-rc.3`. With the single
image, take a database backup, set the image tag to `1.15.0-rc.3` and recreate the
stack. Coming from v1.15.0-rc.1 or v1.14.1, read the notes of
[v1.15.0-rc.2](https://github.com/Der-Felix/ytmdl/releases/tag/v1.15.0-rc.2) and
[v1.15.0-rc.1](https://github.com/Der-Felix/ytmdl/releases/tag/v1.15.0-rc.1) as well:
the step to schema 29 needs a verified backup. Preserve private configuration,
proxy settings, mounts, cookies and the database volume, and protect the media
separately; the database dump does not contain music files.

## 1.15.0-rc.2 — 2026-12-16

Second release candidate for the development channel: a library of 250,000 tracks, 30,000 albums and 2,500 artists opens, sorts and searches without waiting.

### Changes

- **Database Schema:** The database moves to schema 29. Migrations 27 to 29 add tables, triggers, indexes and the extension `pg_trgm`; no existing row is rewritten. Keep a verified backup before the update.
- **One command for the full test run:** `python3 scripts/full-test.py` runs every web app and backend check with a throwaway PostgreSQL, in a container with exactly the Go version of `backend/go.mod`. It fails when a part did not run at all, when a Go package has no result, or when a test skips itself that is not listed as doing so (docs/development.md, "The full test run").
- **Response times at the target size:** a test builds a synthetic library of 250,000 tracks, 30,000 releases and 2,500 artists, sends the requests of the library pages to the real handlers and prints the server time of each. The ordinary test run uses the same test with 10,000 tracks (docs/development.md, "Measuring response times").
- **Small covers:** `GET /api/v1/library/{artists|releases}/{id}/cover/{size}` serves a cover in 128, 384 or 800 pixels. A size is made when it is first asked for, as many at a time as half the processors, at most four, and kept under `/data/cache/covers` (`MUSICDL_COVER_CACHE_DIR`), about 60 KiB per album with all three sizes. Artists, releases and tracks in library answers carry `cover_hash`; an address with that hash is cached by the browser for good, and an album has one address however many tracks show it. Replaced covers and deleted albums are cleaned up at once, changes made by other programs once a day. The web app uses the small covers everywhere; `/artwork` still serves the original. `/health` reports `library.covers`.
- The database moves to schema 27: migration 27 adds the table `library_covers` with the hash of every cover shown so far. It starts empty; no existing row is rewritten.
- **Faster library search that ignores accents:** `beyonce` finds “Beyoncé”, `motorhead` “Motörhead”, `strasse` “Straße”, and a typographic apostrophe equals a plain one, in the search and in the `q` filter of the lists. This concerns only searching in the library; matching and downloads compare names as before. Searches read narrow tables with a trigram index and no longer count all hits: `/library/search` answers with `has_more` for each group instead (`search.more` in `/health`), and the web app shows “5+” when there are more.
- The database moves to schema 28: migration 28 adds the tables `artist_index`, `release_index` and `track_index` with folded names and sort keys, kept by triggers, and the extension `pg_trgm`, which belongs to PostgreSQL. Where a foreign database server does not offer it, searches work the same without its index. No existing row is rewritten.
- **Lists that cost the same on every page:** `/library/artists`, `/library/releases` and `/library/tracks` take a position (`after`) instead of an offset and answer with `next` and `has_more`. `/library/index/{artists|releases|tracks}` gives the length of a whole list, its letters and positions to open it anywhere (`library.windows` in `/health`, docs/api.md, "Lists"). `limit` and `offset` with `meta.total` work as before, and faster.
- **Names are sorted the way people expect,** for existing clients too: case, accents and punctuation at the beginning do not matter, “The Beatles” stand under B and “Die Ärzte” under A, “Vol. 2” comes before “Vol. 10”, digits and symbols come first and other scripts last (docs/api.md, "Sort order"). Lists by album no longer mix the tracks of albums with the same title.
- **A copy of the library for clients:** `GET /api/v1/library/changes` gives all artists, releases and tracks in pages of up to 5,000 short rows with their sort keys, and after that only what changed or was deleted since the last answer (`library.changes` in `/health`, docs/api.md, "Keeping a copy"). Changes are kept for 90 days with one entry for each artist, release and track. After a restored backup, clients that know more than the backup are told to start over.
- The database moves to schema 29: migration 29 adds `library_changes`, `library_sync_state` and `library_sync_starts`, filled by triggers from now on. They start empty.
- **Library without pages:** artists, albums and tracks in the web app are one continuous list each that loads further entries while scrolling and stays fluid with 250,000 tracks. Lists sorted by a name get a letter bar to jump to `#`, A to Z and `…`, by mouse, touch or keyboard. Each list is one Tab stop with arrow keys, Home, End and Page keys. Back and reloading return to the same place, also deep in a list. Old links with `page=N` open at the first entry of that page. Playing from a row plays up to 500 tracks of the current filter and order, starting at once with what is loaded; the selection keeps tracks that scroll out of view. Tracks can be sorted by album (docs/features/library.md, "Browsing long lists").

### Before you update

- The update migrates the database to schema 29 at the first start. Keep a verified backup: going back to v1.15.0-rc.1 (schema 26) or v1.14.1 (schema 25) needs it.
- The first start takes longer than usual, because migration 28 fills the index tables once and migration 29 rebuilds some indexes: about 15 seconds with 250,000 tracks on the test machine, longer on slow disks. The server answers only when they are done; do not stop the container meanwhile. `ytmdlctl update` waits 60 seconds for the new backend and then stops it; `ytmdlctl recover restore` brings back the previous version with its database in that case.
- The database grows by the index tables and their indexes.
- Small covers are kept under `/data/cache/covers`, about 60 KiB per album. The directory needs no backup and can be emptied at any time.
- Lists and search results come in a new order, also in existing clients: case and accents no longer count, nor does “The” at the beginning or, for artists, an article such as “Die”.

### Upgrade from v1.15.0-rc.1 or v1.14.1

This is a release candidate. It never becomes `latest`, and no stable
installation is offered it. With the two-image layout, use the checksum-verified
v1.15.0-rc.2 CLI from this release and run
`ytmdlctl update --channel development --target 1.15.0-rc.2 --dry-run` before
`ytmdlctl update --channel development --target 1.15.0-rc.2`. With the single
image, take a database backup, set the image tag to `1.15.0-rc.2` and recreate the
stack. Coming from v1.14.1, read the notes of
[v1.15.0-rc.1](https://github.com/Der-Felix/ytmdl/releases/tag/v1.15.0-rc.1) as well.
Preserve private configuration, proxy settings, mounts, cookies and the database
volume, and protect the media separately; the database dump does not contain
music files.

## 1.15.0-rc.1 — 2026-12-16

Release candidate for the development channel: hardening of sign-in, roles, HTTP answers, containers and the build.

### Changes

- Until the first administrator exists, whoever reached the instance first could create that account. Now the server writes a setup token to its log at every start without an account, whatever log level is set, and the setup page asks for it. A missing or wrong token is refused before any password is hashed (`SETUP_TOKEN_INVALID`) and counts towards the per-address setup limit; the token is kept only as a hash in memory, is never returned by the API and is gone after setup. Instances that already have an account notice nothing.
- `ytmdlctl setup-token` prints the setup token of the current backend start from the container log, with Docker and Podman, and says when the instance is already set up, the backend is not running or the log holds no token. The installer says how to get the token after a fresh install.
- Plain users may change only their own download jobs. Pause, resume, priority, retry and cancel of another user's job, or of a job without an owner (subscription jobs, the backfill of incomplete releases, every job queued before this update), answer `403 FORBIDDEN`; administrators may change every job. Global pause, history cleanup, *Blockierte wiederholen* and the provider probe stay administrator-only. The check reads the job's creator and the account's current role from the database for every change.
- Everybody still sees every job. Job answers carry `can_manage` and `own`; administrators also get `created_by_name`. The web app shows no change buttons on a job the user may not change, only the note *Gehört jemand anderem – nur zur Ansicht.*, and shows administrators who created a job. Neither the API nor the live events tell a plain user who created another person's job.
- A plain user may have at most 50 waiting jobs: every unfinished job no worker is processing a track of right now, and every paused unfinished job. A job whose tracks only wait, for a retry, for storage, for space or in the queue, counts. An artist download counts as one job; administrators are exempt; resuming and retrying existing jobs is never refused. Beyond the limit a new download is refused with `409 JOB_LIMIT_REACHED` and a message that names the limit and what frees a place; every download button shows it. The limit is set under **Settings → Downloads** (*Wartende Aufträge pro Benutzer*, 0–1000, 0 = no limit) or with `MUSICDL_MAX_WAITING_JOBS_PER_USER`. Concurrent requests of one user are counted in one transaction, so they cannot pass the limit together; requests of different users do not wait for each other.
- The database moves to schema 26: migration 26 adds the nullable column `jobs.created_by` (references the account, set to empty when the account is deleted) and a partial index for the per-user count. No existing row is rewritten; existing jobs have no owner.
- The pool of pending device sign-ins can no longer be filled from one address or one IPv6 network. At most five sign-ins may be pending per address or IPv6 /64, 16 per IPv6 /48 and 128 in total, next to ten starts per source in five minutes. An attacker with many unrelated addresses can still fill the pool and make new sign-ins wait for up to five minutes; pending sign-ins are never thrown out. The source is the client address resolved with the trusted-proxy setting, so a forged `X-Forwarded-For` from an untrusted peer creates no new sources. Pending sign-ins are counted from the pool itself and never dropped to make room; a refused start gets 429 with a `Retry-After` header until the first slot frees. A collected, denied or expired sign-in frees its slot at once.
- A device code from a QR link no longer leads straight to the approval. The web page removes it from the address bar, shows only its first half and asks for the last four characters from the device; a mismatch sends nothing. Then it shows the device name (chosen by the device), request time, source address and remaining validity, a notice to confirm only a sign-in you just started yourself, and separate buttons to confirm or deny.
- New route `POST /api/v1/auth/device/deny` removes a pending device sign-in; the device gets the answer it already treats as the end of the sign-in. The preview additionally returns `requested_at` and `source_address`. Preview and confirmation now have separate budgets of ten per account in five minutes, so checking a code no longer uses up approvals.
- **Content Security Policy:** the web application and the API are served with an enforced `Content-Security-Policy`, the same in the single image and the frontend image: scripts, styles, fonts, the service worker and every request only from the instance itself, images also from `https:` and `blob:`, audio also from `blob:`, no inline or evaluated script, no plugins, no foreign frames. The only inline styles allowed are the three fixed rules of the queue's drag and drop, by hash. API answers get `default-src 'none'`, with only images and audio from the instance allowed so that a stream or cover opened directly in a tab still plays or shows. Every response carries each security header exactly once; before, API answers through the frontend image carried `X-Content-Type-Options` twice.
- **HSTS, off by default:** `MUSICDL_HSTS_MAX_AGE` (single image) and `NGINX_HSTS_MAX_AGE` (frontend image) send `Strict-Transport-Security: max-age=<seconds>`, only on requests that really came over HTTPS (TLS, or `X-Forwarded-Proto: https` from a trusted proxy; `MUSICDL_COOKIE_SECURE` does not count). `0` sends nothing; values below 0 or above two years stop the container at start. `docs/security.md` explains how to start small, the lock-out risk and how to withdraw it.
- **Health without a session:** `GET /api/v1/health` tells a visitor who is not signed in only the overall status and whether the database answers. Version, uptime, the other checks with their texts and the features need a session (any role). Status codes are unchanged, also for `scope=essential`, and the answer is never cached. A request with a session cookie that is no longer valid gets `401`, like every protected route, so a client notices that its session ended instead of reading the signed-out answer as "this server offers nothing" (the Apple app keeps what it knew); with the database down it stays the signed-out answer with `503`.
- The backend binary prints its version with `musicdl version` (as with `-version`), without configuration or database. `ytmdlctl` asks the running backend container this way when health names no version, before an update, after it and after a rollback. If the version still cannot be learnt, the update is refused before anything changes, and `ytmdlctl status` says the running version is unknown.
- The web app's offline files (`/offline-shell.json`, `/offline-sw.js`) name the build only by its hash, no longer by the release version. An existing offline installation updates as usual.
- **Container hardening:** `compose.yaml`, `compose.ghcr.yaml`, `compose.all-in-one.yaml` and the TrueNAS YAML in the single-image guide run every container with a read-only root file system, `cap_drop: [ALL]` and `no-new-privileges`. The backend and the single image need no capability and write only `/data`, `/music` and a 256 MiB `/tmp` tmpfs (HOME and the yt-dlp and Deno caches; downloads stay in `/data/staging`). nginx keeps `CHOWN`, `SETGID` and `SETUID` to start its workers as the `nginx` user; the PostgreSQL entrypoint keeps `CHOWN`, `DAC_READ_SEARCH`, `FOWNER`, `SETGID` and `SETUID` to hand its directories to `postgres`, and the server runs without any. A test fails when a service in a shipped Compose file loses these settings. Existing installations do not change until they adopt the new files: `ytmdlctl update` never rewrites Compose files and never recreates the database container (docs/deployment.md, "Container-Härtung").
- **New minimum Go version 1.26.12:** building or testing the backend and `ytmdlctl` from source needs Go 1.26.12 or newer (before: 1.26.6), because `backend/go.mod` requires it. Go downloads that version by itself unless `GOTOOLCHAIN=local` is set, as it is in the official `golang` images; an older Go then stops with `go.mod requires go >= 1.26.12`. Nothing changes for installations that run the published images.
- **Go 1.26.12 and golang.org/x/net 0.64.0:** fixes the 19 known vulnerabilities `govulncheck` found in code the backend calls (net/http, mime/multipart, net/textproto, crypto/tls, crypto/x509, os and x/net). `golang.org/x/crypto`, `x/sync`, `x/sys` and `x/text` move up with x/net. The images were already built with the `golang:1.26-alpine` digest of 1.26.12.
- **govulncheck in CI:** a `govulncheck` job runs with every backend change, and `govulncheck.yml` runs the same scan every week.
- **Dependabot:** weekly grouped update pull requests against `dev` for Go modules, Bun, GitHub Actions, the Containerfile base images and the PostgreSQL image in the Compose files (major 18 only). yt-dlp stays pinned by hand.
- **CI token permissions:** workflow tokens are read-only by default. In `release.yml` only `images` and `cleanup` may write packages and only `publish` may write packages and contents; `version` keeps `contents: write` because GitHub shows draft releases only to tokens with push access. In `pages.yml` only the deploy job may write Pages. Checkouts no longer keep Git credentials where no later step fetches, values from tags and inputs reach shell steps through environment variables, and CI, release and upgrade qualification install the Go version named in `backend/go.mod`. The push trigger of `upgrade-qualification.yml` for a branch that no longer exists is gone.

### Before you update

- Only matters for an instance without an account yet: the setup page now needs the setup token from the server log (`ytmdlctl setup-token`, or the line with `setup_token` in the container log). Scripts that call `POST /api/v1/auth/setup` must send it as `setup_token`.
- After the update, jobs that plain users queued earlier have no owner, so only administrators can pause, retry or cancel them. Tell your users, or handle the open jobs as an administrator.
- The update migrates the database to schema 26. Keep a verified backup: going back to the previous version needs it, like every schema change.
- Behind a reverse proxy, `MUSICDL_TRUSTED_PROXIES` (two-image layout: `NGINX_TRUSTED_PROXIES`) must name that proxy. Otherwise all users share one source address and therefore one device sign-in limit: five pending sign-ins from anyone block device sign-in for everyone for up to five minutes.
- Scripts and monitors that read `version` or the tool checks from `/api/v1/health` without signing in get only `status` and `checks.database`. Container health checks look only at the status code and keep working. Read the version with `compose exec -T backend /app/musicdl -version`.
- `ytmdlctl` 1.14 and older can still update to this release and roll back from it. They check the version in the health answer without signing in, so for now a signed-out request with their User-Agent (`ytmdlctl/<word>`) from a loopback, private or link-local address still gets `version`, and nothing more, in the two-image layout only. Anyone in the private network can read the version this way, and so can every visitor if a reverse proxy in front of the frontend is not named in `NGINX_TRUSTED_PROXIES` (name it to hide the version). The exception will be removed in a later release. Old `ytmdlctl` asks `http://127.0.0.1:<port>` on the host by default. If you gave it `--base-url`, or saved a base URL, that goes through a reverse proxy which sees your host by a public address, pass `--base-url http://127.0.0.1:<port>` for the update, or update `ytmdlctl` first.
- A browser extension that injects scripts or styles into the page may now be blocked; the browser console names what was blocked.
- If you take the new `compose.ghcr.yaml` and `MUSICDL_STAGING_DIR` or `YTDM_TEMP_DIR` points below `/tmp`, move it below `/data` first; `/tmp` becomes a 256 MiB tmpfs. `ytmdlctl update` then recreates `backend` and `frontend` hardened; recreate `db` once by hand to harden it as well (docs/updates.md).

### Upgrade from v1.14.1

This is a release candidate. It never becomes `latest`, and no stable
installation is offered it. With the two-image layout, use the checksum-verified
v1.15.0-rc.1 CLI from this release and run
`ytmdlctl update --channel development --target 1.15.0-rc.1 --dry-run` before
`ytmdlctl update --channel development --target 1.15.0-rc.1`. With the single
image, take a database backup, set the image tag to `1.15.0-rc.1` and recreate the
stack. The migration to schema 26 runs at the first start. Going back to v1.14.1
means restoring that backup. Preserve private configuration, proxy settings,
mounts, cookies and the database volume, and protect the media separately; the
database dump does not contain music files.

## 1.14.1 — 2026-12-14

Free workers get new work within seconds, also with a queue of thousands of jobs.

### Changes

- A worker that finished a track waited until the dispatcher had read every unfinished job and, job by job, its items. With many artist subscriptions that is thousands of jobs and as many database queries each time, so of the workers the settings allowed only some were busy. The dispatcher now reads the items of 200 jobs per query and stops as soon as it holds enough ready work for the free workers, in priority order. Once a minute it still reads the whole queue, so finished jobs further down are completed.

### Upgrade from v1.14.0

Use the checksum-verified v1.14.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.14.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.14.1`. The database stays at schema 25;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.14.0 — 2026-12-14

Every YouTube account makes the queue faster: the download workers follow the media sessions.

### Changes

- **Workers per account:** *Einstellungen → Downloads → Parallele Download-Worker* offers *Automatisch (1 je YouTube-Account)*. The queue then runs one worker for every download the usable YouTube sessions can serve at once, at least 2 and at most 16; a session in cooldown or without a valid sign-in drops out of the count until it recovers. Before, the queue never ran more than four workers, however many accounts were stored. The settings report the running count as `effective_workers`; the mode is `auto_workers`.
- A fixed worker count can be set from 1 to 16 (before 1 to 4).
- A server that never saved a worker mode starts in the automatic mode, and so does one that had saved four workers, the old maximum. A server where fewer workers were saved keeps that fixed count.
- The default database pool grows from 10 to 24 connections (`MUSICDL_DB_MAX_CONNS`) for the larger worker count.
- `MUSICDL_CONCURRENT_DOWNLOADS` is documented as what it is: the worker count a server starts with until one is saved in the settings. Its second use, a download limit, never took effect and is removed.
- The images are built with the current `golang:1.26-alpine` digest and with `nginx:1.30.9-alpine`.

### Upgrade from v1.13.1

Use the checksum-verified v1.14.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.14.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.14.0`. The database stays at schema 25;
there is no migration. A server that set `MUSICDL_DB_MAX_CONNS` itself keeps its value;
with many accounts raise it to the worker count plus eight. Keep a verified backup.
Protect the media separately; the database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.13.1 — 2026-12-11

A skipped download names the library track that already holds the song.

### Fixes

- A download skipped because the library already holds the recording now names that library track: the job item's `track_id` points at it, as for a completed download. Before, a skipped item had no `track_id`, and a client building a playlist from the downloads had to guess the track from its title, which could pick a live or remix version.

### Changes

- The backend and single images are built with the current `golang:1.26-alpine` digest.

### Upgrade from v1.13.0

Use the checksum-verified v1.13.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.13.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.13.1`. The database stays at schema 25;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.13.0 — 2026-12-04

Fill the subscriptions with an AI assistant, and a subscriptions page that shows more than 500 subscriptions.

### Changes

- **Fill the subscriptions with an AI assistant:** *Abonnements* → *Mit KI ergänzen* (administrators only) copies a prompt with every subscribed artist for ChatGPT, Claude or another assistant and takes its answer back. Each suggested name is looked up on Deezer and shown before anything is subscribed: found, to choose from, already subscribed or not found. The selected artists are subscribed with the defaults for new subscriptions. YTMDL does not contact an AI service itself. The lookup is the new endpoint `POST /api/v1/subscriptions/match`.
- Deezer artists in search results carry their fan count (`fans`).

### Fixes

- *Abonnements* showed at most 500 subscriptions; it now reads every page.

### Upgrade from v1.12.2

Use the checksum-verified v1.13.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.13.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.13.0`. The database stays at schema 25;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.12.2 — 2026-12-04

Only administrators change subscriptions.

### Security

- **Only administrators change subscriptions:** subscriptions are shared by every account and decide what the server downloads, but any signed-in user could subscribe, change, pause, remove, check and import them. Creating, changing, removing, checking and importing subscriptions now needs the Administrator role (`POST /subscriptions`, `PATCH` and `DELETE /subscriptions/{id}`, `POST /subscriptions/{id}/sync`, `POST /subscriptions/import/preview` and `/import/apply`); a user gets `403 FORBIDDEN`. Reading and exporting the list stays open to every account. In the web app a user sees *Abonnements* without the selection, the actions and *Importieren*, and on an artist page only whether the artist is watched. Existing subscriptions are unchanged.

### Changes

- The backend and single images are built on the current `alpine:3.24` and `golang:1.26-alpine` digests.

### Upgrade from v1.12.1

Use the checksum-verified v1.12.2 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.12.2 --dry-run` before
`ytmdlctl update --channel stable --target 1.12.2`. The database stays at schema 25;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

After the update, accounts with the User role can no longer subscribe, change,
remove, check or import subscriptions; give an account the Administrator role
if it needs to. Clients that change subscriptions with a user's session get
`403 FORBIDDEN`.

## 1.12.1 — 2026-12-01

Three security fixes from a code review, and a session list that shows a session's real last success.

### Security

- **First-administrator setup no longer hashes passwords for nothing:** `POST /api/v1/auth/setup` needs no sign-in and hashed the submitted password (Argon2id, 64 MiB each) before it checked whether an account already exists, with no limit on attempts. Parallel requests could exhaust the server's memory on any instance, long after setup. The request is now refused with `SETUP_COMPLETED` before anything is hashed; on an instance that still waits for its first account, attempts are limited to five per address in five minutes (`RATE_LIMITED`) and one password is hashed at a time.
- **A crafted Opus file can no longer end the server:** the number of comments in an Ogg Opus comment header was taken from the file and used to reserve memory before it was compared with the header's size, so a file claiming four billion comments made a library scan or audit request tens of gigabytes. The count is now checked against what the header can hold, and a comment header above 64 MiB is refused as invalid audio.
- **Sign-in limits and `Secure` cookies behind your own reverse proxy (two-image layout):** the frontend container saw the proxy's address for every browser, so all sign-in attempts counted against one address (five wrong passwords from anywhere locked everyone out for five minutes), and it reported plain HTTP to the backend. The new `NGINX_TRUSTED_PROXIES` in `.env` names that proxy (addresses or CIDR ranges, comma-separated). From these peers only, the frontend takes the browser's address from `X-Forwarded-For` and the scheme from `X-Forwarded-Proto`. Empty, the default, keeps the previous behaviour. `compose.yaml` and `compose.ghcr.yaml` pass the variable to the frontend; the single image is unchanged and keeps using `MUSICDL_TRUSTED_PROXIES`.

### Changes

- **Real last success in the session list:** *Medienquellen & Sessions* showed the time of the last status change as "Zuletzt erfolgreich" (for example "vor 24 Stunden" on a session that finishes a download every half minute), because the database row is only written when the status changes. The list now takes the newer of the stored value and the one the running server holds, and the server refreshes the stored value at most once per minute per session, so a restart does not fall back to an old one. No schema change.
- **Clearer result of "Session testen":** a test that finds metadata and audio tracks now says `Session-Test für "…" bestanden` and shows the badge *Test bestanden* instead of *Ungeprüft*. The session still only counts as *Bereit* after its first successful download; how health is decided is unchanged. The media session API gets `last_probe_ok` (process memory, like `last_probe_failure`).
- **Cookie export extension 1.2.0:** the popup has the project logo and the web app's colours and shows the export as five steps. It ticks off the steps it can observe (Incognito window, signed in to YouTube, `robots.txt` open in the tab) and can open `robots.txt` in the current tab. No new permission.

### Upgrade from v1.12.0

Use the checksum-verified v1.12.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.12.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.12.1`. The database stays at schema 25;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

Behind your own reverse proxy with the two-image layout, set `NGINX_TRUSTED_PROXIES`
in `.env` to that proxy's address or range after the update and recreate the
frontend container; the sign-in limit and `Secure` cookies only work per browser
once it is set. The Compose files of this release pass the variable to the
frontend; a Compose file you maintain by hand needs the same line.

## 1.12.0 — 2026-11-28

Media sessions show and edit the account they belong to.

### Changes

- **Which account a media session belongs to:** a session can carry an account label, usually the e-mail address of its Google account (`account` in the media session API). It is shown under the session name in *Servereinstellungen → Provider → Medienquellen & Sessions*. The pencil button of a session row now changes its name and label. The cookies do not contain the address, and the server never asks Google or YouTube for it: the label is what the administrator enters, it is never verified and never logged.
- *Session hinzufügen* and *Cookies ersetzen* have an optional field **Konto (E-Mail)**. When the chosen `cookies.txt` has a comment line `# YTMDL-Account: …` in its header, the field is filled from it; the server also reads that line when an upload sends no `account` field. Clearing the field wins over the line: the upload then sends an empty `account`, which clears the label. yt-dlp skips the line; files with and without it work the same.
- **Cookie export extension 1.1.0:** an optional field *Konto (E-Mail), optional* writes that comment line into the exported file. No new permission, no network request, nothing stored.
- The database moves to schema 25: migration 25 adds the column `media_sessions.account` (empty for existing sessions); no existing row is rewritten.
- `PATCH /media-sessions/{id}` now refuses an empty `name` with `400` instead of ignoring it.

### Upgrade from v1.11.4

Use the checksum-verified v1.12.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.12.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.12.0`. The database moves to schema 25
(migration 0025): one new column, `media_sessions.account`, empty for existing sessions;
no existing row is rewritten. The migration runs automatically at start. Keep a
verified backup; going back below this version needs it. Protect the media
separately; the database dump does not contain music files. With the single image,
pull the image and recreate the stack instead.

## 1.11.4 — 2026-11-28

The queue pauses instead of draining when YouTube yields no audio for any track.

### Changes

- **The queue pauses instead of draining when no track gets audio:** when the server's yt-dlp could not solve YouTube's player challenges, every track ended with "Requested format is not available", failed for good as `TRACK_NOT_FOUND`, and each probe after a pause handed over to the next track, one failed track every 20 s. yt-dlp's own statement ("n challenge solving failed", "Signature solving failed", "Only images are available") now reaches the server (`--no-warnings` is no longer passed) and is answered as `TOOL_EXTRACTION_BROKEN`, which pauses the provider at once. Without that statement, three tracks in a row ending without a usable audio format and no download in between pause it too (`EXTRACTION_FAILING`). The tracks that tripped it wait without spending an attempt, a probe that ends the same way pauses again instead of handing over, and a track without audio in a healthy queue still fails after one held attempt. "No usable format" answers are no longer reused from the query cache.
- The Downloads card says so: *YouTube liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen). Downloads pausieren bis …, dann wird erneut geprüft. Hilft meist ein Update des Servers.*
- **Pause times in local time:** the web app shows the resume time of a provider pause in the browser's time zone; the server words it in its own zone (UTC in the container), which read one hour early in Germany.
- **The session test reports "Keine Tonspuren":** a session probe that reaches YouTube but gets no audio format now returns the metadata (`--ignore-no-formats-error`) and reports `NO_USABLE_AUDIO_FORMATS`; the session row shows it instead of *Ungeprüft*.
- **Lost tracks can be requeued:** `POST /api/v1/jobs/retry-blocked` and **Wieder einreihen** also take `TOOL_EXTRACTION_BROKEN` failures. The `TRACK_NOT_FOUND` failures of 2026-11-27 cannot be told apart from tracks without audio, so they are requeued only on request with `{"include_no_audio_formats": true}` (see [Troubleshooting](docs/troubleshooting.md)).

### Upgrade from v1.11.3

Use the checksum-verified v1.11.4 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.11.4 --dry-run` before
`ytmdlctl update --channel stable --target 1.11.4`. The database stays at schema 24;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.11.3 — 2026-11-28

Logged-in media sessions download audio again: the images ship yt-dlp 2026.11.23.

### Changes

- **Logged-in media sessions get audio formats again:** the images now ship yt-dlp 2026.11.23, installed from PyPI with a pinned version and wheel hash, instead of the Alpine package. The Alpine-packaged yt-dlp 2026.10.21 can no longer solve YouTube's player challenges, which left logged-in media sessions with "Requested format is not available" for every track. Deno and the EJS challenge solver (`yt-dlp-ejs` 0.8.0) stay as before, and the release smoke test now fails an image whose yt-dlp is older than 2026.11.23 or lacks either of them.

### Upgrade from v1.11.2

Use the checksum-verified v1.11.3 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.11.3 --dry-run` before
`ytmdlctl update --channel stable --target 1.11.3`. The database stays at schema 24;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.11.2 — 2026-11-27

The server settings page opens again when no media session is configured.

### Changes

- **The server settings open again without a media session:** with no managed session configured, the session list was answered as `null` instead of an empty list, and the web app's settings page went blank on it. The server now answers an empty list and the page also accepts the old answer.
- The Downloads page drops the "Pause beendet …" line once the probe it announced has paused the provider again.

### Upgrade from v1.11.1

Use the checksum-verified v1.11.2 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.11.2 --dry-run` before
`ytmdlctl update --channel stable --target 1.11.2`. The database stays at schema 24;
there is no migration. Keep a verified backup. Protect the media separately; the
database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.11.1 — 2026-11-27

A YouTube block now pauses the provider instead of failing tracks, and the Downloads page explains the pause.

### Changes

- **A provider block pauses the provider instead of failing tracks:** when YouTube answers with a bot challenge, a sign-in demand or a rate limit, the queue pauses YouTube for every worker instead of charging the block to the track. Tracks go back to waiting without spending an attempt (a sign-in demand still spends one, since it can belong to a single track), no further YouTube request is started during the pause, and other providers keep downloading. Pauses escalate on consecutive blocks — 5, 15, 30, then 60 minutes for a bot challenge or sign-in demand, 1, 2, then 5 minutes for a rate limit — and after each pause a single track probes; only a successful download reopens YouTube for all workers and resets the escalation. With several managed sessions, a refused session goes into its own cooldown and the track moves to another session without a pause. The log has one line when a pause starts, escalates and ends instead of two lines per track.
- **The queue says why it stands still:** the Downloads page's queue card shows the pause in German ("YouTube verlangt eine Bot-Prüfung. Downloads pausieren bis 14:32, dann wird erneut geprüft.") and the estimate reads "YouTube pausiert bis 14:32" instead of "Berechnung läuft …". Admins can end the pause early with **Jetzt erneut prüfen**, which sends the probe. `GET /api/v1/jobs/summary` adds `provider_pauses` and `blocked_failed_items`; `POST /api/v1/jobs/provider-pause/probe` is the new action.
- **Tracks a block already cost can be requeued:** the queue card counts the tracks that failed for good with a block code and offers **Wieder einreihen** (admins), which puts all of them back with fresh attempts across jobs (`POST /api/v1/jobs/retry-blocked`). Nothing is requeued automatically. `MATCH_FAILED` failures with a best score of 0.0 were often the same block seen through the search; they are only requeued on request (`{"include_zero_score_matches": true}`).
- A bot challenge or rate limit while the YouTube search looks up a candidate's runtime is now the search's answer. It used to be swallowed, which left candidates without runtime and artist, scored them 0.0 and failed the track for good with `MATCH_FAILED`.

### Upgrade from v1.11.0

Use the checksum-verified v1.11.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.11.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.11.1`. The database stays at schema 24;
there is no migration. Tracks that failed because the provider blocked requests can be
requeued by an admin with **Wieder einreihen** on the Downloads page. Keep a verified
backup. Protect the media separately; the database dump does not contain music files.
With the single image, pull the image and recreate the stack instead.

## 1.11.0 — 2026-11-26

More mixes, radio stations, listening statistics, lyrics search and "less of this" exclusions on the server, plus the Apple app's listening work.

### Changes

- **More mixes:** up to six **Dein Mix** genre mixes; **Mix: <Künstler>** for up to three of your top artists (the artist and artists of its main genre); **Deine 90er**-style mixes for up to two decades you listen to; **Favoriten-Mix** (favourites not played for a while first); **Vergessene Favoriten** (favourites not played for 90 days); and a mix for the time of day (**Dein Morgen-Mix**, **Nachmittags-**, **Abend-**, **Nacht-Mix**) from what you played at that time in the last 120 days. Every mix gets a `group` (`made_for_you`, `discover`, `rewind`) for clients that lay out sections; `GET /api/v1/library/mixes` accepts `tz` for the user's day and time of day. Existing fields are unchanged.
- **Radio from an artist, album or genre:** `GET /api/v1/library/radio` also takes `artist`, `release`, `limit` and `exclude` (its response is unchanged). The new `GET /api/v1/library/radio/station` returns a titled station ("Radio: …") in batches with a cursor that never repeats a track.
- **Listening statistics:** `GET /api/v1/history/stats?period=week|month|year|all` with totals, estimated listening time, top tracks, artists, albums and genres and plays per day or month, from the timestamped plays the server has recorded since 1.1.0.
- **Lyrics search:** the library search also finds tracks by their stored lyrics, as a separate `lyrics` group with a snippet around the match; case and umlauts do not matter. A background indexer builds the search index from the `.lrc`/`.txt` files, which stay the source of truth.
- **Less of this:** `GET/PUT/DELETE /api/v1/listening-preferences` keeps an artist, a genre or a track ("Weniger davon") out of mixes and radio; playing them yourself stays possible.
- `GET /api/v1/health` lists these capabilities under `features`, so clients can tell a server that has them. The contract is in `docs/features/listening.md`.
- The database moves to schema 24: migration 23 adds `listening_exclusions`, migration 24 adds `track_lyrics_search`. Both only add new tables; no existing row is rewritten.
- The server opens its database sessions with PostgreSQL's JIT compiler turned off. On a large library it spent more time compiling the radio queries than running them; seeded radio on 150,000 tracks now answers in about a third of a second instead of two seconds.

### Apple app (native preview, independent version)

- **Listening like the web's Hören:** Start shows Weiterhören, the personal mixes (with a **Für dich** overview and mix pages), the server's **Zuletzt gehört** and **Neu in der Mediathek**; the artist page shows **Am meisten gehört**. Plays and skips follow the web player's rules and reach `POST /history` and `POST /history/skips`, including those of local files, which are queued until the account is online. The queue shows **Als Nächstes**, **Weiter aus: …** and **Ähnliche Titel**, with **Automatisch weiterspielen** on by default; albums, artists, playlists and mixes can be queued as a whole. No server change.
- **Rest of the listening parity (0.4.1, build 35):** autoplay works like web 1.10.1: at most 12 similar titles per top-up, without titles already in the queue or played earlier in the session (the last 200, per account and server), topped up again at the lookahead; a song radio started by hand keeps its full list. **Letzte Wiedergabe fortsetzen** brings back each entry's section and the started context (older saved queues still restore as before). The mix page can **Als Playlist speichern** with the same calls as the queue (disabled, with a note, without a connection). Apple TV gets a **Start** tab with Weiterhören, mixes, Zuletzt gehört and Neu in der Mediathek as focusable shelves, a mix page with play and shuffle, and queue sections with the autoplay switch in the player. No server change.
- **Apple TV, undo and mix sorting (0.4.2, build 36):** Apple TV gets **Für dich**, a grid of all mixes reached from the end of the first mix row on Start, with the same long-press menu as the Start cards. In the TV player's queue a long press on an upcoming title offers **Als Nächstes abspielen**, **Nach oben**, **Nach unten** and **Aus Warteschlange entfernen**; focus stays on the title or its neighbour; **Warteschlange leeren** and **Als Playlist speichern** sit above the list. On every platform, clearing the queue offers **Rückgängig** for ten seconds, restoring the titles with their sections and context as the web does; the native app also offers it after clearing only the upcoming titles. A mix page sorts its titles by title, artist, album, duration or track number in either direction, like the web's mix page. No server change.
- **Sound and queue filter on Apple TV (0.4.3, build 37):** **Optionen → Klang & Wiedergabe** brings the iPhone's sound settings to Apple TV with the same stored values: sleep timer (all choices, with the time left), tempo, crossfade, album-transition protection, preload, fast start, loudness normalization and the ten-band equalizer with presets, bands, preamp and headroom; tvOS has no slider, so each value opens a list of its choices. The TV player gets sleep timer, tempo and title-action menus (song radio, add to playlist, handoff), repeat cycles like on the iPhone, and its large title no longer overlaps the queue. The TV queue gets the iPhone's filter; editing a filtered row edits that entry, and each row can go to a playlist or the favorites. Optionen also gets the history and handoff settings. Apple TV still has no offline catalogue, since tvOS keeps no guaranteed storage for it. No server change.
- **iPhone first-run fixes (0.4.4, build 38):** the Bibliothek no longer shows "Noch keine Alben" after a restored sign-in: the catalog load belongs to the app, not to the sign-in screen whose closing cancelled it, and albums, artists, playlists, favorites and genres load independently, so one failing answer leaves the others. A failed album load shows the message with **Erneut laden** instead of an empty library, and a refresh requested during a load runs afterwards. Decoding tolerates a missing year, missing playlist counts and smart rules without sort or limit. iPhone layout: Zuletzt gehört puts the time next to the artist so titles get the row, the mix page shows three short action tiles (or one menu with large text), queue titles use the full width with a rounded filter field, the Now Playing title takes at most two lines and the visualizer stays inside the cover, and Start and Bibliothek get a solid edge under the tab bar. No server change.
- **iPhone search, navigation and Start (0.5.0, build 39):** **Suche** has a search field that is always there (it was hidden until pulled down): results appear while typing as Top-Treffer, Titel, Alben, Künstler and Playlists with **Alle anzeigen**; before typing it shows the last ten searches and a genre grid that opens the filtered Bibliothek. The player button at the top right of every tab is gone: the mini player opens the player, also by swiping up, and choosing the shown tab again returns to its first page. Start greets by time of day and starts with a grid of what you most likely want (Weiterhören, Favoriten, mixes, playlists), followed by shelves for mixes, Zuletzt gehört, Neu in der Mediathek and Am meisten gehört, each with loading placeholders and its own retry. No server change.
- **iPhone and iPad player and queue (0.5.1, build 40):** **Jetzt läuft** is calmer and fits the iPhone without scrolling. The large cover steps back while paused and springs forward on play, and the background is tinted from the artwork. The artist opens their page and the album is in the "…" menu. The scrubber grows while you drag and no longer jumps while seeking, and it shows the time left. Shuffle and repeat show clearly when they are on; shuffle now also turns off again and restores the album or playlist order. Volume and AirPlay have their own row, and lyrics, sleep timer, Werkzeuge and the queue are one tap away. There are haptics for play/pause, skip and favourite. The queue opens as its own sheet: shuffle, repeat and autoplay at the top, then **Jetzt läuft**, **Als Nächstes**, **Weiter aus: …** and **Ähnliche Titel**. Drag to reorder, swipe to remove or play next, use **Als Nächstes spielen** in every row's menu, tap to jump, and undo after clearing. The mini player shows a thin progress line, and iPad uses the same mini player. No server change.
- **iPhone and iPad library and collection pages (0.5.2, build 41):** **Bibliothek** opens with tiles for Favoriten, Künstler, Titel, Genres, Offline and Playlists, then the albums: sort by Zuletzt hinzugefügt, Titel, Künstler or Jahr, grid or list (both remembered), a filter field, genre chips and loading placeholders. Album, artist, playlist, favorites and mix pages share one header: a large cover, the title, the artist as a link, a summary line, **Abspielen** and **Zufall**, and one row of actions (Favorit, Offline, Einreihen, Playlist). Album titles are numbered (by disc), the playing title shows the moving indicator, and **Mehr von …** ends the page. The artist page shows **Beliebte Titel**, **Alben** by year with a sort menu and **Singles & EPs** apart. **Künstler** is an A–Z list with the system index and a filter. New **Titel** and **Genres** views. Playlists lose the slogan and show cover mosaics with a subtle sparkle for smart playlists. Every track row swipes for **Als Nächstes** and **Warteschlange** and uses the queue's labels. Relative dates and times are always German. No server change.
- **iPhone and iPad polish (0.5.3, build 42):** Start, Bibliothek and Playlists show their large title right under the status bar instead of below an empty bar, and the Start greeting wraps instead of being cut off at the largest text sizes. The settings moved behind a gear on Start, so the iPhone tab bar has Start, Bibliothek, Playlists and Suche (the iPad sidebar is unchanged). Section titles no longer pin above the tab bar on album, artist and search pages and look the same everywhere (search titles were dimmed). One row size for titles, albums, artists, search results and the queue (whose rows were much taller), one corner radius for tiles, cards and buttons, and the same menu wording ("Als Nächstes spielen", "Zur Warteschlange") everywhere. "Als Nächstes spielen", "Zur Warteschlange" and "Zur Playlist hinzufügen" now confirm with a short banner and a light haptic, favourites tap lightly, buttons and tiles shrink slightly when pressed, and Start's shelves fade in when they finish loading (no motion with Reduce Motion). Loading shows placeholder rows instead of spinners, every failure offers **Erneut laden**, and system texts (back button, empty search results) are German whatever the device language. No server change.
- **Für dich, radio everywhere and Start anpassen (0.6.0, build 43):** **Für dich** on iPhone and iPad shows the day's mixes as **Für dich gemacht** and **Entdecken** (mixes a newer server adds appear by themselves), the first mix large, then **Deine Genres** and **Deine Top-Künstler**, each artist with its own radio; mix pages can also be saved offline. **Radio starten** is in every title's menu, **Radio zu diesem Titel** in the player, and album, artist and genre pages start their own radio: the queue becomes the seed plus similar titles from the library, says "Radio: …" in the queue, player and mini player, keeps going with new titles (also with autoplay off) and never repeats a title of the session. **Start anpassen** (at the end of Start and in Einstellungen) shows, hides and orders Start's sections, including the new optional ones (Entdecken, Deine Top-Künstler, Deine Genres, Favoriten, Playlists); playlists, albums, artists, mixes and genres can be pinned to Start's quick access (**An Start anheften**, up to eight) and **Zurücksetzen** restores the defaults. Start shows **Weiterhören** for a paused or saved queue and **Wieder einsteigen** with the albums, playlists, mixes and radios you started last. The layout is saved per account and server. No server change; artist and album radios are seeded with one of their titles until the server offers such seeds.
- **Server 1.11 listening features (0.6.1, build 44):** the app reads the server's `features` from `/health` when it connects and when it comes back to the foreground, and uses only what the server announces; on 1.10.1 everything stays as in 0.6.0 and Einstellungen says once, quietly, that statistics, lyrics search and recommendation control need server 1.11. **Radio** from a title, artist, album or genre comes from the server's stations in batches without repeats (named by the server, e.g. "Radio: Nordlicht"). **Für dich** shows the new mixes in the server's groups: artist mixes with the artist's picture and a link to the artist, decade and time-of-day mixes, **Favoriten-Mix** and **Vergessene Favoriten**; mixes follow the device's time zone. **Deine Statistik** (from Für dich, Einstellungen, or as a Start section or pin) shows plays, distinct titles and artists and the approximate listening time for Woche, Monat, Jahr or Gesamt, a chart of plays per day or month, and top titles, artists, albums and genres with bars; **Top-Titel abspielen** and **Als Playlist speichern**; it says when the history starts inside the window. **Suche** finds titles by their lyrics in a **Liedtexte** group with the matching words highlighted. **Weniger davon** (title menus and the player, where a mix or radio also skips ahead), **Künstler nicht mehr vorschlagen** and **Genre nicht mehr vorschlagen** take effect at once with **Rückgängig**, remove the affected upcoming mix and radio titles (never ones you queued) and are listed on the new **Empfehlungen** page. iPad shows the top lists side by side.
- **Genre artwork and stability (0.6.2, build 45):** genre tiles in Suche, Für dich, Start, the library's genre list and the statistics show covers of the genre's newest albums (one, two or a 2 × 2 mosaic under a dark scrim, the genre colour while loading and when a genre has no albums), and the genre page has a header with them. Covers load only for tiles on screen, four at a time, and the mapping is remembered per account and server; every cover is now fetched once per session and decoded off the main thread at its shown size. Confirmations appear at the bottom above the mini player instead of over the back button, the secondary buttons on album, artist and playlist pages are visible in light mode, the audio session no longer blocks the main thread and playback resumes after a call. Start and Für dich no longer show "Keine Verbindung" or empty shelves after a cancelled load and refresh the daily mixes when the app returns after a while, statistics no longer stay on the placeholder, radio top-ups no longer double up or land in a newer station, and a lifted exclusion stays lifted.
- **Apple TV now playing and visible playback (0.6.3, build 46):** Apple TV gets a full-screen **Jetzt läuft** for the sofa: a large cover on a blurred copy of itself, the title on up to two lines, the artist and album as links to their pages, a scrubber that seeks with left and right on the remote (further with quick repeated presses), large transport buttons with clear focus, and sleep timer, tempo, radio, **Weniger davon** and more as small buttons beside **Warteschlange** and **Lyrics**, which open as panels next to the cover; the Menu button closes a panel, then the player, and playback continues. After a while without input the controls fade and cover, title and progress stay. Choosing a title, album, playlist, mix or radio opens it by itself (the next title, a continued radio or play/pause do not), and every screen shows a bar at the bottom with what plays that opens it; the playing title has moving bars in lists. The Player and Favoriten tabs are gone (Favoriten are in Bibliothek), the settings are a gear, so no tab label is cut off any more. The remote's play/pause button works wherever the focus is. On every device, a failed connection now says what is wrong: no network, no server at this address, a server that does not answer, a certificate this device does not trust (with how to trust a private certificate authority), an expired certificate, or an answer that is not from YTMDL. Alert buttons on Apple TV show their label again. No server change.

### Upgrade from v1.10.1

Use the checksum-verified v1.11.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.11.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.11.0`. The database moves to schema 24:
two new tables, no existing row is rewritten. Lyrics become searchable once the
background indexer has caught up. Keep a verified backup. Protect the media
separately; the database dump does not contain music files. With the single image,
pull the image and recreate the stack instead.
## 1.10.1 — 2026-11-25

Fixes after 1.10.0: radio and autoplay stay near the seed, the download summary causes less load, the web app gets design fixes, and the access log shows the real client address.

### Changes

- **Web app, queue summary:** the sidebar badge, the download home and the downloads page share one queue summary and one request. While downloads run it is refetched at most every three seconds, with a final refetch once the events stop, and not at all while the page is hidden; it is reloaded once the page is visible again and after the event stream reconnects. Until now every job event cost up to three requests of `GET /api/v1/jobs/summary`, several per second during downloads. Download progress still updates live without a request.
- **Web app, autoplay:** when the queue runs out, autoplay appends 12 similar titles at a time and tops up again two titles before the end, instead of up to 50 at once. Titles already in the queue or played earlier in the session are left out. A song radio started by hand keeps its full list.
- **Web app, design fixes:**
  - Opening another page starts at its top instead of at the scroll position of the previous page; a changed tab or filter on the same page keeps the position.
  - Track tables no longer push duration and the track menu out of view: titles, artists and albums truncate inside their columns, and the format column shows from 1280 px. On phones a hidden column name no longer widens the page sideways.
  - Release and artist pages keep title, artist and listening actions together; the image and delete tools for admins sit below them in one row. In a narrow header **Als Nächstes**, **Zur Warteschlange** and, on phones, **Zufällig** show as icons with a tooltip instead of wrapping one button per line.
  - The command menu offers the track menu on title results, also on right-click; choosing an entry there no longer plays the title.
  - The mini player shows its progress line only on phones; wider screens have the seek bar alone.
  - The player page no longer scrolls by a few pixels from its blurred background, and its tabs keep one height.
  - Downloads: status tabs have one height, the header buttons stay on one line, and the queue figures and the two cards below go side by side only where their titles fit.
  - Small buttons are 40 px tall on touch screens; the mix play button on phones is a 40 px square.
  - Track counts read **Titel** throughout the listening area, library tab counts use thousands separators, the **Werkzeuge** tab has an icon, artist cards break their counts at the dot and name the provider (**Deezer**), and all track table column names share one style.
  - The offline page uses the app background throughout and its link has button height.
- **Radio stays near the seed:** Autoplay and song radio (`GET /api/v1/library/radio?seed=…`) only pick artists close to the seed: the seed's artist, artists with the same main genre and artists that share a release with it; artists that list the seed's main genre only further down follow once those are used up. Sharing a secondary genre alone (a schlager artist also listed as Pop) no longer qualifies, so a small library returns fewer titles instead of unrelated ones. Titles from the seed's era rank higher, at most three titles per artist come before any artist's fourth, and the seed's own other versions are left out. The query expands at most 100 candidate artists instead of scoring every track. The response is unchanged.
- **Access log behind a reverse proxy:** The `http request` log line reports the client resolved through trusted proxies as `remote_ip`, the same address the sign-in rate limits use, and the direct peer as `peer_ip` when it differs.
- **Docs:** `docs/single-image.md` covers a reverse proxy on the same Docker host, which reaches the app from the Docker network's gateway addresses, and how to check the setting in the access log.
- Fix a flaky naming migration test that started a second run before the background run had released its lock.

### Upgrade from v1.10.0

Use the checksum-verified v1.10.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.10.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.10.1`. The database schema stays
at 22 and no migration runs; still keep a verified backup. Protect the media
separately; the database dump does not contain music files. With the single image,
pull the image and recreate the stack instead.

## 1.10.0 — 2026-11-25

The web app is built around listening: two areas for listening and downloading, a queue that keeps playing, a phone layout, and one container image for the whole server.

### Changes

- **Hören and Laden:** A switch at the top centre separates the listening area from the download area. **Hören** has the start page `/listen` with continue listening, mixes, new in the library and recently played. **Laden** is the former dashboard, starting at `/search`. The app opens in the area used last; the first visit lands in Hören.
- **Queue, autoplay and radio:**
  - The queue keeps what the user queued (**Als Nächstes**) apart from the rest of the album, playlist or mix that was started (**Weiter aus: …**) and from similar titles added automatically (**Ähnliche Titel**). **Zur Warteschlange** appends behind earlier queued titles; **Als Nächstes abspielen** goes directly after the current one. Shuffle only shuffles the started context.
  - With two or fewer titles left, similar titles from the library are appended. The switch **Automatisch weiterspielen** in the queue controls this and is on by default. It does nothing while repeat, stop-after or a sleep timer is set, for offline copies, or without a connection.
  - Song radio starts in place from the player. The queue can be saved as a playlist; clearing it can be undone.
- **One track menu, linked names:** Every track row has the same menu (play next, add to queue, song radio, add to playlist, favorite, go to artist, go to album, details), also on right-click. A click on the title plays it; a double-click on the row plays the list from there. Artist and album names are links in lists and in both players. Library tracks carry `artist_id` in the API.
- **Play from cards and pages:** Release and artist cards have a play button. Release and artist pages have **Abspielen**, **Zufällig**, **Als Nächstes** and **Zur Warteschlange**. The artist page shows **Am meisten gehört** (`GET /api/v1/library/artists/{id}/top-tracks`). The library tab Titel has **Alle abspielen** and **Zufällig** for the current filter (the first 500 titles). A mix can be saved as a playlist.
- **Search:** The command menu (Ctrl/Cmd+K) finds titles, artists, albums and playlists of the library from two characters. Enter plays, Shift+Enter adds to the queue.
- **Phone layout and installable app:** Phones get a bottom navigation and a player bar with 44 px controls; the layout respects safe areas, and the bars hide while the on-screen keyboard is open. A web app manifest makes the app installable to the home screen.
- **Player basics:** The arrow keys scroll the page again; the volume is Shift+↑/↓. `?` shows the keyboard shortcuts. The browser tab is named after the playing title or the page. Listening views list only releases that have local tracks. The back button of the player returns to where the user came from. The lock-screen artwork uses the local cover.
- **One container image:**
  - The new image `ghcr.io/der-felix/ytmdl` holds the backend and the web app in one container, which serves both on one port (`compose.all-in-one.yaml`, see `docs/single-image.md`). PostgreSQL stays a separate container, so a deployment is two containers instead of three.
  - The two separate images `ytmdl-backend` and `ytmdl-frontend` stay available and supported. `ytmdlctl update` manages only the two-image layout; with the single image, update by pulling the image and recreating the stack, after a database backup. Both variants read the same `.env` and use the same database volume, network and paths, so an installation can move from one to the other.
  - Images also get the floating tags `X.Y` and `X` next to `X.Y.Z` and `latest`.
- **Release runs:** The upgrade sources are qualified in parallel, one runner per source; a release run takes about 18 minutes instead of about an hour.
- **Reverse proxy:** The client address behind a reverse proxy is read from the right of `X-Forwarded-For`, skipping trusted proxies, so a client can no longer choose the address its rate limits count against by sending its own header through a proxy that appends to it.
- Qualify v1.9.0 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1, v1.5.0, v1.6.0, v1.6.1, v1.7.0, v1.7.1, v1.7.2 and v1.8.0.

### Upgrade from v1.9.0

Use the checksum-verified v1.10.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.10.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.10.0`. The database schema stays
at 22 and no migration runs; still keep a verified backup. Protect the media
separately; the database dump does not contain music files. The single image is
optional and is not needed for this update.

## 1.9.0 — 2026-11-24

The web player suggests what to listen to: a new page with automatic mixes, built for each user from their own listening.

### Changes

- **Für dich:**
  - New page **Für dich** in the web app with automatic mixes of tracks the library holds: up to four genre mixes (**Dein Mix 1–4**, mostly tracks the user likes with rarely heard ones of the same genre in between), **In Dauerschleife** (most played in the last 30 days), **Wiederentdecken** (played at least three times, not in the last 60 days), **Noch nicht gehört** (unplayed tracks by artists the user plays or has favorited) and **Neu in der Mediathek** (added in the last 30 days).
  - A mix holds at most 50 tracks, at most three per artist and one version of a recording; a mix that would hold fewer than ten tracks is left out. Mixes stay the same for a calendar day and change the next. Each user gets their own; one user's listening never shapes another's.
  - A user without listening history gets genre mixes from the library's largest genres. The history-based mixes appear as the history grows.
  - A mix can be played, shuffled or added to the queue. The same data is available under `GET /api/v1/library/mixes` and `GET /api/v1/library/mixes/{id}`.
- **Skipped tracks:** The web player reports a skip when the user moves on to another track after at least two seconds but before the track counted as played (`POST /api/v1/history/skips`). A track that ends, fails, is paused or stopped is not a skip, and offline copies are not counted. Skipped tracks rank lower in the local radio and in the mixes; a skip stops counting after 90 days. Clearing the listening history clears the skips. The Apple app does not report skips yet.
- **Artist genres from Deezer:**
  - Until now only Spotify supplied genres, and a downloaded artist was stored without them, so an instance on Deezer had no genres unless they were set by hand. Genres are now derived from the artist's albums at Deezer: the most frequent ones, at most three.
  - Artists already in the library get their genres in the background: the first pass starts two minutes after the backend, with a pause of two seconds between artists (about 25 minutes for 700 artists), and repeats every six hours for new artists. A subscription sync does the same for its artist. Genres set by hand are never replaced.
  - Deezer is now asked for German names, so a genre is spelled the same wherever the server runs.
- **Database Schema:** Schema 22 adds the tables `skip_events`, `track_skips` and `artist_genre_lookups` and an index on `files(created_at)`; no existing row is rewritten by the schema migration. Keep a verified backup before any update.
- Qualify v1.8.0 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1, v1.5.0, v1.6.0, v1.6.1, v1.7.0, v1.7.1 and v1.7.2.

### Upgrade from v1.8.0

Use the checksum-verified v1.9.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.9.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.9.0`. The update migrates the
database to schema 22; verify a backup first. Protect the media separately;
the database dump does not contain music files.

## 1.8.0 — 2026-11-22

An album, single or compilation in the library now holds all of its tracks, also the ones the library already had on another release.

### Changes

- **Complete releases:**
  - Until now a recording was stored once, in the folder of the release it was first downloaded with. A later release that carries the same recording (the album after its single, a compilation, a box set) skipped it as `ALREADY_EXISTS`, so its folder had gaps and a media server such as Plex showed an incomplete album. Such a track is now placed in the later release's folder as a copy of the file the library already holds, tagged with that release's album and track number, with its lyrics file beside it. Nothing is downloaded a second time.
  - New server-wide setting **Alben vollständig halten** (Settings → Metadaten & Dateiverwaltung, `complete_releases` in `/api/v1/settings`, on by default). It applies to downloads from now on. With it off, a recording the library holds is skipped as before.
  - Releases already in the library are not touched by the update. **Bibliothek → Wartung** has a new card that scans the library without changing it, lists the releases a backfill would complete with the number of copies and their size, and adds the copies only after a confirmation. The scan makes one metadata lookup per stored release. The same steps are available under `/api/v1/library/complete-releases` (`GET`, `POST …/scan`, `DELETE …/scan`, `POST …/apply`).
  - A backfill job is marked **Kopien** in the download view (`copies_only` in the job options). It never downloads, runs ahead of queued downloads, and reports tracks it could not copy as skipped, not failed.
  - A subscription sync queues copies for a release it has not stored yet when the library holds some of its recordings, and counts those releases as `copies_queued`.
  - A copy is a second file and takes its own disk space. The copy is the same recording, so playback in the app, duplicate detection and the library audit keep counting the recording once; the library view and its size total do not list the copies. Deleting a track or a release removes its copies. A copy is not rewritten when the metadata or lyrics of the recording change later.
- **Database Schema:** Schema 21 adds the table `track_placements`, which records each copy with its release, path, size and checksum; no existing row is rewritten by the schema migration. Keep a verified backup before any update.
- Qualify v1.7.2 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1, v1.5.0, v1.6.0, v1.6.1, v1.7.0 and v1.7.1.

### Upgrade from v1.7.2

Use the checksum-verified v1.8.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.8.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.8.0`. The update migrates the
database to schema 21; verify a backup first. Protect the media separately;
the database dump does not contain music files.

## 1.7.2 — 2026-11-21

Tracks whose title consists of symbols only, and songs an artist uploaded as "Title - Artist", are found again.

### Changes

- **Matching:**
  - A title written in symbols only, such as "$$$", "@#!" or "///", is matched to the upload that carries the same symbols. Until now such a title had nothing left to compare after normalising, so the title counted as a mismatch and the album was left out: the exact upload reached 55.6 of the 70 points required and the track failed with `MATCH_FAILED`, while unrelated songs of the same artist and length scored the same. Two symbol titles now match only when they are the same symbols, and a symbol title never matches a worded one. The acceptance threshold is unchanged.
  - An upload on the artist's own channel that is titled "Title - Artist" ("Løve - FiLow") is read that way round. Until now the part before the dash was always taken for the artist. The halves are swapped only when the part after the dash is the name of the uploading channel and the part before it is not. This applies to YouTube and SoundCloud.
  - Of the candidates a YouTube or YouTube Music search returns, only three are looked up for their artist, album and length, and a candidate without an artist is rejected. Those three lookups now go first to the candidates whose title contains the wanted title, then to the others in search order. The right upload no longer goes unmatched because the search listed it fourth; the number of lookups is the same.
- **Subscriptions:** a track that failed for one of these reasons is tried again once its wait from 1.7.1 has passed (up to two weeks after five attempts). Downloading its release by hand fetches it at once.
- **Database Schema:** Remains at schema 20; no database migration is required. Keep a verified backup before any update.
- Qualify v1.7.1 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1, v1.5.0, v1.6.0, v1.6.1 and v1.7.0.

### Upgrade from v1.7.1

Use the checksum-verified v1.7.2 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.7.2 --dry-run` before
`ytmdlctl update --channel stable --target 1.7.2`. Protect the media separately;
the database dump does not contain music files.

## 1.7.1 — 2026-11-21

A subscription no longer tries a track without a media match again on every sync, and a sync report no longer counts releases as new that bring nothing new.

### Changes

- **Subscriptions:** a sync report no longer counts a release as new when the library already holds all of its tracks. Until now a single whose track had arrived with the album was reported under `new_releases` on every sync, although nothing was left to fetch. A release counts as new only if it is not in the library and carries at least one unknown track.
- **Subscriptions:** a track no media was found for is no longer queued again by every sync. Until now each daily sync created a new job for it, which failed with the same `MATCH_FAILED`. A sync now leaves such a track alone for a growing while after each attempt (one day, then two, four and eight, and two weeks from the fifth attempt on) and reports it as `unmatched_tracks` instead of counting it as new. The wait applies only when no media match was the sole reason the last job for that release lost a track, and it is derived from the job history, so deleting that history starts over. Downloading the release by hand is unchanged.
- **Database Schema:** Remains at schema 20; no database migration is required. Keep a verified backup before any update.
- Qualify v1.7.0 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1, v1.5.0, v1.6.0 and v1.6.1.

### Upgrade from v1.7.0

Use the checksum-verified v1.7.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.7.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.7.1`. Protect the media separately;
the database dump does not contain music files.

## 1.7.0 — 2026-11-20

Subscriptions can leave out releases the artist only appears on, and remix singles are recognised by their title.

### Changes

- **Subscriptions:**
  - New server-wide setting **Beteiligungen laden** (Settings → Downloads, `subscription_include_appearances` in `/api/v1/settings`, on by default). When it is off, a sync keeps only the releases whose primary artist is the subscribed artist (joint releases included) and leaves out releases the artist only appears on, such as another artist's single with the artist as a guest. A release whose primary artist cannot be determined is kept. The setting is read when a sync starts, so a change reaches every subscription from its next sync on without editing any of them. Downloading a discography by hand is unchanged.
  - A single subscription can make an exception in its settings dialog: "Wie in den Einstellungen", "Immer laden" or "Nie laden" (`include_appearances` is `null`, `true` or `false`; `null` is the default for new and existing subscriptions, and a `PATCH` with `null` goes back to following the setting). Every subscription also reports `effective_include_appearances`, the value that applies right now. The export writes `include_appearances` only for a subscription with its own choice; on import a missing field or `null` follows the setting. The export format version stays 1.
  - A sync report counts the releases left out this way as `appearances_skipped`.
- **Release types:** a remix or live marker in the title now decides the type of singles and EPs as well, for Deezer, Spotify and YouTube Music alike. "I'm Good (Blue) (Oliver Heldens Remix)" (a Deezer single) and "Say My Name (Remixes)" (a Deezer EP) are remix releases, so a release filter without remixes leaves them out; "Meant To Be (Live From CMA Fest 2018)" is a live release. Only a compilation the provider declared keeps that type. A bare "live" in a title ("Long Live", "Live Your Life") no longer marks a live release, and YouTube Music no longer reads a word that merely contains "remix" ("Premix") as a remix marker. Releases already in the library keep their stored type, folder and files, and nothing is downloaded twice: a sync recognises a stored release by provider and release id and its tracks by ISRC or track identity, and a remix type does not change a track's identity. With remixes excluded, a stored release that now counts as a remix is no longer part of the sync; it is not deleted. Its stored type only changes when the release itself is downloaded again, after which the library audit reports its existing files as lying outside the new "[Remix]" folder.
- **Database Schema:** Schema 20 adds the nullable column `artist_subscriptions.include_appearances` without a default (NULL follows the server-wide setting); no row is rewritten by the schema migration. Keep a verified backup before any update.
- The log line that ends a subscription sync names `appearances_skipped`.
- Qualify v1.6.1 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1, v1.5.0 and v1.6.0.

### Upgrade from v1.6.1

Use the checksum-verified v1.7.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.7.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.7.0`. The update migrates the
database to schema 20; verify a backup first. Protect the media separately;
the database dump does not contain music files.

## 1.6.1 — 2026-11-20

The seek bar and the volume slider of the player no longer show as thick bars in Firefox.

### Changes

- **Web interface:** in Firefox the filled part of the seek bar and of the volume slider covered the whole height of the control, so both looked like thick bars instead of a thin track. The fill is now drawn on the track itself, in the mini player and on the player page. Firefox also shows the slightly taller track on hover that other browsers already had.
- **Database Schema:** Remains at schema 19; no database migration is required. Keep a verified backup before any update.
- Qualify v1.6.0 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0, v1.4.1 and v1.5.0.

### Upgrade from v1.6.0

Use the checksum-verified v1.6.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.6.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.6.1`. Protect the media separately;
the database dump does not contain music files.

## 1.6.0 — 2026-11-17

A download that finished while the library was unreachable is no longer downloaded again, stored track identities can be carried over to a new form, and the remaining views of the web interface follow the theme.

### Highlights

- **A staged download is only moved when the library returns.** A track that was downloaded while the library storage was unreachable (an offline network share, for example) used to be downloaded, tagged and verified once more when the library came back. The backend now keeps the finished file in staging with a record of what it learned (checksum, source, cover, lyrics lookup) and, once the library is writable again, verifies the file against its checksum and moves it: no provider request, no yt-dlp run, no retry attempt spent. This survives a restart. A staged file that is missing or changed is discarded with a warning in the log and downloaded the normal way.
- **Stored track identities can be migrated.** Every track now records the scheme its identity key was built under. About 15 seconds after start, the backend carries keys written by 1.3.0 and earlier (the older reading of an unbracketed remix title) over to the current form, in the background, one track per transaction. A track whose new key another track already carries, or whose stored key no longer follows from its stored title and artists, is never merged or deleted: it keeps its old key, is still found as before, and is listed at `GET /api/v1/library/identity-migration`. To keep the stored keys, set `MUSICDL_LIBRARY_IDENTITY_MIGRATION=false` in `.env`.
- **The mobile navigation behaves like a dialog.** Focus moves into the drawer when it opens and stays there, Escape closes it and returns focus to the button that opened it, and the page behind it is inert for assistive technology.

### Changes

- **Downloads:**
  - An item that waited for free space in the library was downloaded again on every dispatch tick until space was available; it now only re-checks the library.
  - Cancelling or failing a job removes the staging files of its waiting items at once instead of at the next start.
  - Items staged by an earlier version carry no record and are downloaded once more after the update, as before.
- **Matching:** the older remix-title reading is only applied to tracks that have not been migrated. A title such as "Blinding Lights Major Lazer Remix" no longer matches a stored "Blinding (Remix)".
- **Web interface:**
  - Downloads, Subscriptions, Settings and Playlists use the same loading placeholders, empty states and error states as the other views; an empty filtered list offers to reset its filters.
  - Settings: the "Beim Start festgelegt" block shows a loading state and an error with a retry instead of staying absent when the settings cannot be loaded.
  - Subscriptions: the search field, filters and row controls have accessible names; the table hides the provider, next-check and filter columns on narrow widths.
  - Playlists: the loading placeholder has the shape of the grid, dialog fields are labelled, and the space reserved for the player is no longer doubled.
  - Fixed colour values in the download cards, the update panel and the subscription import dialog are replaced by the theme's status colours.
  - The mobile drawer has its own close button and closes when the window grows past the mobile width.
- **Database Schema:** Schema 19 adds the column `tracks.identity_scheme` with a constant default; no row is rewritten by the schema migration. Keep a verified backup before any update.
- Qualify v1.5.0 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0, v1.4.0 and v1.4.1.

### Upgrade from v1.5.0

Use the checksum-verified v1.6.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.6.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.6.0`. The update migrates the
database to schema 19; verify a database backup first. Protect the media
separately; the database dump does not contain music files.

## 1.5.0 — 2026-11-17

A new file naming scheme, with an automatic move of existing libraries to it, and a web interface with toasts, a command menu and a queue that can be dragged on touch screens.

### Highlights

- **New file names.** Characters a filesystem refuses no longer become `-` and `_`; they become their fullwidth look-alikes (`/ \ : * ? " < > |` become `／ ＼ ： ＊ ？ ＂ ＜ ＞ ｜`). `AC/DC` is now the folder `AC／DC` and `Who?` is `Who？`. A multi-disc track is `2-02 - Title` instead of `202 - Title` (track 105 on disc 2 is `2-105 - Title`); it is still one folder per release, and a single-disc release keeps `02 - Title`. Edition notes stay in the name as before.
- **Existing libraries are moved automatically.** About 15 seconds after the new backend starts, it moves an existing library to the new names in the background, once: tracks with their lyrics files, covers and anything else in the release folder. It never overwrites a file, resumes after a restart, and waits while the library storage is unreachable. Its state is at `GET /api/v1/library/naming-migration` and in the library's maintenance tab. To choose the moment yourself, set `MUSICDL_LIBRARY_AUTO_RENAME=false` in `.env` before updating.
- **What media servers will see.** Plex, Jellyfin and Emby find files by path, so their next scan sees the old paths disappear and new ones appear: renamed files show up as new items and the old ones are removed. Albums and artists stay as they were, but depending on the server and its settings, play counts, ratings, playlists and "recently added" dates tied to the old paths may be lost or reset, and Navidrome, which also keys tracks by path, is affected too. On a mount without hard links (some SMB shares) each file is copied and verified against the original's SHA-256 instead, which takes long for a large library.
- **A web interface that answers back.** Results and errors appear as toasts, a command menu opens with Ctrl+K or Cmd+K, and the queue can be reordered by dragging on touch screens as well as with the keyboard.

### Changes

- **File names:** a song in the trash keeps the path it had when it was deleted and is restored under its current name when the library has moved. Two tracks that share a name only under the new rules are told apart with the `[source-…]` suffix a download would use; tracks that carried it only because of the old substitution get their plain name back.
- **Library repair:** the manual "move to canonical path" repair now carries the cover files along and keeps the loudness and fingerprint data of the track, which it used to drop.
- **Web interface:**
  - Toasts report results that had no feedback (added to the queue, play next, added to a playlist), errors that were silent or far from the action, and playback errors with a retry action. Form validation stays at its field.
  - The command menu (Ctrl+K or Cmd+K, or the search button in the sidebar and the mobile header) offers the views, library and catalogue search, player actions, profile and sign-out. Typing "bib" and pressing Enter opens the library view before it runs a search.
  - The queue can be reordered by dragging from the grip with touch, mouse or pen, and with the keyboard (Space, arrow keys, Space or Escape); the up and down buttons stay.
  - Durations, times, counters and badges use a monospaced face with even digit widths.
  - The mini player, the queue and the player page are no longer redrawn on every progress tick while a track plays.
  - Every control that can be focused, not only buttons, shows a visible focus ring.
  - The library's maintenance tab has a card for the naming migration: its state, the counts, and every file left in place with the reason.
  - Small fixes: "1 Künstler" and "12 Künstler" instead of "Künstlers", "EP" instead of "Ep" in the release-type filter, and a console error on the dashboard and the "page not found" view is gone.
- **Database Schema:** Remains at schema 18; no database migration is required. Keep a verified backup before any update.
- Qualify v1.4.1 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0, v1.3.0 and v1.4.0.

### Upgrade from v1.4.1

Use the checksum-verified v1.5.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.5.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.5.0`. Protect the media separately;
the database dump does not contain music files, and the file renaming described
above changes the paths of the music files themselves.

## 1.4.1 — 2026-11-17

Signing in no longer fails right after the page opens, and live albums that the provider does not label as live are recognised.

### Highlights

- **Signing in no longer fails with an error right after opening the page.** A client that opened with several requests at once received a different security (CSRF) token in each response, and the last one to arrive replaced the others, so the sign-in request could be refused with HTTP 403 `CSRF_INVALID`. The web client now retries once with the current token, and the server no longer issues a new token for every request without a cookie: a signed-in session always receives the same token, and a signed-out client receives its token only from `GET /api/v1/auth/status`. Sessions that are already signed in stay signed in; a CSRF cookie issued before the update keeps working.
- **Live albums without "live" in the title are recognised.** An album named after a venue or a tour used to share its tracks' identity with the studio recordings. An album whose own track titles carry a live marker for at least three tracks and three quarters of the list now counts as a live release, so its plainly titled tracks ("Intro", a medley, an unmarked song) are live recordings. Compilations, singles and EPs keep their type, and a deluxe edition with a live bonus disc stays an album. An album recognised this way is filtered like any other live release: the default release filter leaves it out.
- **The audio match takes the release into account.** A plainly titled track of a live album now looks for a live source and no longer downloads the studio recording; a studio track no longer accepts a plainly titled upload of a live album. A live track without a live source fails to match.

### Changes

- **For API clients and scripts:** a signed-out client now receives its CSRF cookie only from `GET /api/v1/auth/status`; other endpoints no longer set one for a request without a cookie. Call the status endpoint first, as the web client and the Apple app already do. Signing in, setting up the server and approving a device sign-in rotate the cookie to the new session's token.
- Release tooling: the Ubuntu runner image is pinned instead of following `ubuntu-latest`. Release images are pushed under a candidate tag and qualified, upgrades included, before they receive the version tag, so a failed qualification no longer uses up a version. A run that fails or is rehearsed deletes its own candidate images.
- Qualify v1.4.0 upgrades as well as v0.28.1, v1.0.0, v1.1.1, v1.2.0 and v1.3.0.
- **Database Schema:** Remains at schema 18; no database migration is required. Tracks stored by earlier versions are still recognised. Keep a verified backup before any update.

### Upgrade from v1.4.0

Use the checksum-verified v1.4.1 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.4.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.4.1`. Protect the media separately;
the database dump does not contain music files.

## 1.4.0 — 2026-11-16

A new look for the web interface, the fixes from a full code review, and a
correction to how live recordings are told apart from studio recordings.

Versions 1.3.1 and 1.3.2 were tagged but never released: both release runs
stopped in the upgrade qualification after the container images had been pushed,
and published image tags are never replaced. The `1.3.1` and `1.3.2` images on
GHCR belong to no release; use 1.4.0.

### Highlights

- **A new theme for the web interface.** The glass look with background glows, blur and heavy shadows is replaced by a flat one: surfaces tinted in the violet of the logo step up in lightness, fine borders separate them, and a wash of the two brand colours sits behind the top of the page. Corners are tighter, colours and motion come from one set of theme tokens, and text contrast was recalculated for every surface. With "reduce motion" enabled, movement is removed while fades and colour changes stay.
- **Studio recordings are no longer skipped because of a live album.** A track that a live album lists under the plain song title used to share its identity with the studio recording, so whichever of the two reached the library second counted as already owned. Tracks of a live release are now live recordings. A studio recording that was skipped for this reason counts as missing again and is picked up by the next subscription sync or download.
- **Library repair cannot quarantine catalogued audio.** A finding without a repair of its own (missing lyrics, a cover problem, an audio file that could not be probed) used to default to quarantine, which moved the registered file away and left its track unplayable. A registered file is now never quarantined, whatever the finding or the requested action.
- **Downloads no longer loop while the library is away.** With offline staging enabled and the library unreachable, a finished track was downloaded again and again. It now waits until the library is back.

### Changes

- **Reorganize requires an administrator.** `POST /library/reorganize` moves files of the shared library and joins the other administrator-only library tools.
- The bundled frontend sends `X-Frame-Options: SAMEORIGIN`, `Content-Security-Policy: frame-ancestors 'self'` and `X-Content-Type-Options: nosniff`. Embedding the web interface in a page of another origin stops working.
- Sign-in attempts are counted before the password is checked, so parallel attempts cannot exceed the limit, and a successful sign-in no longer clears the failures counted for the whole address.
- Deleting a track or release keeps its catalogue entry when the audio cannot be removed from disk and reports the failure. Lyrics sidecars and `cover.png` are removed with it, and releases of more than 500 tracks are deleted completely.
- Retagging keeps embedded PNG covers: it looks for `cover.png` as well as `cover.jpg` and takes the image type from the file.
- Restoring a track from the trash brings back its play counts and playback history. The restore check also covers a reused ISRC and a deleted release or artist.
- "Retry failed" on a cancelled job puts the job back in the queue. A job paused before its tracks were resolved is resolved when it is resumed, also after a restart.
- A media session is released when a download attempt ends between resolving and downloading, replacing a cookie file re-checks that the session is idle, and a cancelled wait gives its rate-limit token back.
- A library file whose catalogue entry could not be written is removed again, so the next attempt does not store a second copy.
- Discography deduplication keeps recordings with different ISRCs apart. An unbracketed remix title ("Song Tiesto Remix") only loses the word before "remix".
- Path components are limited to 240 bytes, which keeps long titles in scripts with multi-byte characters within the filesystem limit. Moves fall back to an exclusive copy on mounts without hard links.
- Artwork uploads of up to 8 MiB are accepted; the general request limit used to refuse them above 1 MiB. Loudness analysis is no longer cut off by the general request timeout. Internal errors are logged with their cause.
- The Deezer client bounds response sizes, rejects unexpected statuses and does not follow pagination outside the API or in a loop.
- `ytmdlctl update` enforces the release's minimum upgrade version like the dry run does, and stops the target backend before it decides whether an automatic rollback is safe. The artist merge of `ytmdlctl` no longer builds its SQL with a fixed quote delimiter.
- Web player: playback stops and the queue is cleared when the signed-in user changes; job progress reconnects after the server closed the stream; signing in keeps the requested page, such as a device pairing link; starting a new queue under shuffle no longer brings the previous queue back.
- Apple app: an unreadable stored session leads to a new sign-in instead of a failed connection; the Keychain entry is keyed by the normalized server address; device sign-in reports a failed session restore and slows down on a rate limit; a resume position survives an unknown track duration.
- The sign-in and first-run forms use the accent button for their action. Errors are shown in orange-red, so they no longer look like the accent.
- Release tooling: the upgrade qualification verifies that a test stack is really gone before the next one starts and can run without a release tag; both qualification scripts print why they stopped. Continuous integration runs only the jobs a change affects and checks the real browser flow on pull requests into `main`.
- Qualify v1.3.0 upgrades as well as v0.28.1, v1.0.0, v1.1.1 and v1.2.0.
- **Database Schema:** Remains at schema 18; no database migration is required. Tracks stored by earlier versions are still recognised. Keep a verified backup before any update.

### Upgrade from v1.3.0

Use the checksum-verified v1.4.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.4.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.4.0`. Protect the media separately;
the database dump does not contain music files.

## 1.3.0 — 2026-10-08

### Highlights

- **Device-code sign-in:** A TV client such as the native Apple TV app requests a short code and receives its own account session after you approve it on a signed-in browser, iPhone, iPad or Mac (**Profile & Security → Apple TV & Devices**). Codes expire after five minutes, work once and are bounded in memory; no password is typed on the remote.
- **Usable web playlists:** Playlists show cover collages and track artwork, with filtering, sorting, pagination and labeled track actions. Removing a playlist track asks for confirmation; the offline-copy controls stay available in a collapsed section.
- **Clearer download failures:** Age gates, subscription requirements and unavailable recordings are no longer shown as the same generic "no audio source" error. Jobs that still contain failures can carry an optional checked release announcement with source and date.

### Changes

- Downloads recover when an already configured session can access a restricted recording: at most five eligible sessions are asked, once each. Bot, authentication and throttling responses stop immediately as before.
- A verified recording that collides with a different file at the conventional library name gets a deterministic source suffix; both files are preserved.
- Matching no longer credits a text hit with direct-source confidence. Known runtime differences above the 15-second verification allowance are rejected, downloaded audio is verified against the requested recording, and a requested performer is checked for fallback performances. Incompatible originals are preserved when a verified correction is published.
- When corrected audio is kept beside an original, library and search rows, track details and playback use one compatible primary file. Playlists and favorites show one row per recording and artist counts no longer count physical copies. Nothing is deleted; originals stay reachable by file ID.
- Cancelling an offline playlist copy stays effective until the new copy is published atomically; the previous complete copy is kept.
- The bundled frontend now overwrites `X-Forwarded-For` with the connecting address instead of appending to it, so a client can no longer forge its address to avoid the login and device-sign-in limits.
- Device sign-in admission is bounded: a refused start keeps the caller's quota, a full address table drops one entry instead of refusing new callers, and a poll no longer holds its lock during database calls.
- Qualify v1.2.0 upgrades as well as v0.28.1, v1.0.0 and v1.1.1.
- **Database Schema:** Remains at schema 18; no database migration is required. Full schema rollback is therefore not needed to return to v1.2.0, but keep a verified backup before any update.

### Upgrade from v1.2.0

Use the checksum-verified v1.3.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.3.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.3.0`. Protect the media separately;
the database dump does not contain music files.

If you run your own reverse proxy in front of the bundled frontend, the backend
now sees the proxy's address for every client, so per-address limits share one
key. See [Tips](docs/tips.md).

### Known Limits

- Pending device codes live in the memory of one backend process. A restart invalidates them; several replicas would need shared storage or sticky routing. An older backend cannot complete device sign-in, so update the server before offering it to a TV client.
- A device approved by an administrator receives administrator permissions too. Revoke it under **Profile → Sessions**.
- A release announcement is an annotation with a source and a check date. It never schedules a retry and does not guarantee that the source becomes available.
- The native Apple apps are not part of this release. They are a separate preview with their own `apple-v…` downloads and version numbers.
- All limits of v1.2.0 still apply.

## 1.2.0 — 2026-10-03

### Highlights

- **Seven-day duplicate trash:** Removed alternative recordings retain audio, lyrics, metadata, favorites and playlist membership for restoration. Default confirmation and the explicit direct-removal setting remain available; permanent purge always requires a separate confirmation.
- **Local audio duplicate detection:** Explicitly run bounded Chromaprint analysis to find similar recordings with different names. Compare and listen before choosing; no automatic deletion or provider requests.
- **Personal song radio:** Preview a varied mix of up to 50 available local songs using your favorites, listening history, current song and optional artist genre. Play it or append without interrupting the current track.
- **Explicit device handoff:** Save up to 500 queued tracks, the current position and repeat mode for 15 minutes. Take over with the same account on another device; local volume and sound settings stay local.
- **Browser-local offline playlists:** Explicitly save a complete playlist copy with local covers, then play, seek and advance without server connectivity. Failed, oversized or canceled refreshes preserve the previous complete copy. Removing a copy affects only this browser.

### Changes

- Protect trash operations with a persistent journal, confined paths, non-overwriting same-filesystem moves and recoverable interruptions. Restore original identities and ordering around surviving neighbors without overwriting newer files or resurrecting deleted accounts/playlists.
- Ship Chromaprint in both backend image architectures. Audio matching is generation-bound, duration-aware and conservative; ambiguous recordings remain eligible for ordinary playback/downloads and never affect provider health.
- Prevent stale device handoffs and asynchronous offline sources from overriding newer queue selections. Pausing while a local source is loading remains paused.
- Cache only the public application shell in the offline service worker; authenticated API replies and credentials are never cached. New application versions do not force a reload during playback.
- Qualify current v1.1.1 upgrades as well as v0.28.1 and v1.0.0 with Docker, rootless Podman and both storage guard modes. Exercise offline copies, cancellation, atomic refresh, real audio and offline restart in Chromium and Firefox.
- **Database Schema:** Additive migrations 0016–0018 reach schema 18. Upgrades from older supported schemas require a verified database backup; full schema rollback requires restoring that backup. Media, configuration and cookies require separate protection. Upgrade itself never removes songs.

### Upgrade from v1.1.1

Use the checksum-verified v1.2.0 CLI and Compose files from this release. Preserve
private configuration, proxy settings, mounts, cookies and the database volume.
Run `ytmdlctl update --channel stable --target 1.2.0 --dry-run` before
`ytmdlctl update --channel stable --target 1.2.0`. The fresh installer is only for
new installations. Protect the media separately; the database dump does not
contain music files. Full schema rollback requires restoring the verified backup.

### Known Limits

- The seven-day trash applies to alternative versions removed by the duplicate review. Other existing delete actions remain permanent. Previously deleted media cannot be recovered. Trash needs hardlink support on the same filesystem and must be excluded from external media-server scans. It is not a media backup.
- Fingerprints inspect at most the first 90 seconds. Short or uniform audio can be inconclusive; versions sharing the same opening can differ later. Audio similarity is a listening aid and never proves an entire recording is identical. Analysis starts only on request; no background library-wide scan is scheduled.
- Radio uses available local music and existing artist genre assignments. Handoff requires both devices to reach the server; it is explicit, expires after 15 minutes and does not monitor or remotely control devices.
- Offline copies are limited to 200 songs, 64 MiB per audio file and 512 MiB per copy. They belong to this browser profile and server address, remain accessible after logout, and can be evicted by the browser. Server favorites, lyrics, radio, listening history and new loudness measurements are unavailable in the offline view.
- A new offline start requires HTTPS (or localhost) and a prepared public shell. HTTP IP installations support offline playback only in an already opened app. Independent Safari/iOS qualification, multiday soak and a security audit are not claimed. Provider dependencies and opt-in combined-stream fallback remain as before.

## 1.1.1 — 2026-10-02

### Highlights

- **Complete player and library update:** Responsive player layout, Escape, reliable crossfade, clearer errors, consistent button feedback, genres, local/custom artwork, smart playlists, listening history and optional loudness adjustment.
- **Swipe duplicate review:** Cover-card comparisons with samples, keyboard controls, undo and a default confirmation dialog. Administrators can explicitly disable repeated confirmation per account/browser; direct mode removes losing versions only after the final choice.

### Fixed

- Lock confirmation, keep-all, skip, reload and view controls throughout the card transition as well as saving/deletion. A second action cannot race a pending choice or change its deletion mode. Preserve keyboard focus and ignore repeated choices until the next card is ready.
- Replace the unpublished v1.1.0 stable candidate and withdrawn v1.1.0-rc.1; the source version, CLI, installation archive, frontend and documentation now consistently use v1.1.1.
- Qualify upgrades from v0.28.1 and v1.0.0 with both container engines and guard modes, validating the schema against the release manifest. Stable notes compare the preceding published stable release.
- **Database Schema:** Migration from schema 12–14 to 15 is additive. Verify a database backup and protect configuration, cookies and media separately. Full schema rollback requires backup restoration; upgrading never automatically removes duplicate candidates.

### Upgrade

Use the checksum-verified v1.1.1 CLI and Compose files. Preserve private
configuration, mounts, database volume, cookies and proxy settings. Run
`ytmdlctl update --channel stable --target 1.1.1 --dry-run` before
`ytmdlctl update --channel stable --target 1.1.1`. The fresh installer is only for
new installations. Replace local test-image pins with the official target first.

### Known Limits

- Duplicate matching uses normalized title and artist credit, not audio fingerprints. Intentional album/live/remix versions can be kept; groups over 100 versions cannot be bulk removed.
- Deletion is permanent and affects every user's favorites and playlist references. Undo covers unfinished comparisons only. Filesystem/database changes cannot be atomic together; partial removals are reported accurately, and restoring deleted audio requires a separate media backup.
- Loudness analysis and combined-stream fallback remain opt-in. Provider/network dependencies and the v1 platform boundary still apply; multiday soak and full Safari/iOS support are not claimed.

## 1.1.0 — 2026-10-02 (unreleased)

### Highlights

- **Swipe your favorite version:** A cover-card deck, clear keep/pass choices, shared-position listening samples, keyboard controls and an undo step make duplicate review easier on desktop and mobile. Motion respects reduced-motion preferences.
- **Optional direct deletion:** Administrators can disable repeated confirmation explicitly per account and browser. Confirmation remains on by default. In direct mode, completing the final comparison immediately removes the other versions, including their files and all users' favorite/playlist memberships. Keeping all versions or skipping never deletes anything.
- **A calmer library and player:** Consistent button feedback, stable play controls, responsive player sizing, Escape to leave the expanded player, configurable crossfade and more useful download/provider errors.
- **More useful library tools:** Artist genres and filtering, local artwork in library/search, favorite-cover mosaics, custom portraits/covers, intelligent playlists, bulk queue/playlist actions, metadata overrides, listening history and optional loudness adjustment.

### Changes

- Store duplicate review decisions per user; changed group membership, metadata or file records reopen stale decisions. Protect the selected winner, shared files, active jobs and storage boundaries during removal; accurately report partial failures.
- Preserve the main playback queue during comparison samples and remove only successfully deleted tracks from the current queue.
- Align CLI, application/package metadata, documentation and installation defaults with this release. Publish qualified Linux amd64/arm64 container images, four host CLI binaries, checksums, installation archive and a release manifest.
- Check upgrade schema against the target manifest instead of a hardcoded schema 12; qualify real managed upgrades from v0.28.1 and v1.0.0 with Docker and rootless Podman.
- **Database Schema:** Migration from schema 12–14 to 15 is additive. Take a verified database backup and protect configuration, cookies and media separately; full schema rollback requires restoring that backup.

### Upgrade from v1.0.0

Use the checksum-verified CLI and Compose files from this release. Preserve
private configuration, mounts, database volume, cookies and proxy settings. Run
`ytmdlctl update --channel stable --target 1.1.0 --dry-run` before the
real update. The fresh installer is only for new installations. Locally pinned
hotfix images must be replaced by the exact release target before preflight.
Upgrading never automatically removes duplicate candidates or changes audio.

### Known Limits

- Duplicate matching uses normalized title and artist credit, not audio fingerprints. Live, remix and album versions can be intentional. Groups with more than 100 versions are not eligible for bulk removal.
- Deletion is permanent and affects every user's references. Undo applies only to unfinished comparisons; restoring deleted audio requires a separate media backup. Filesystem/database changes cannot be atomic together, so a failed deletion can leave a partially removed item.
- Loudness analysis is opt-in and bounded; it does not scan the whole library automatically. Combined-stream fallback remains disabled by default. Provider/network dependencies and the v1 platform support boundary still apply.

## 1.1.0-rc.1 — 2026-10-02 (withdrawn)

### Highlights

- **Swipe your favorite version:** A cover-card deck, clear keep/pass choices, shared-position listening samples, keyboard controls and an undo step make duplicate review easier on desktop and mobile. Motion respects reduced-motion preferences.
- **Optional direct deletion:** Administrators can disable repeated confirmation explicitly per account and browser. Confirmation remains on by default. In direct mode, completing the final comparison immediately removes the other versions, including their files and all users' favorite/playlist memberships. Keeping all versions or skipping never deletes anything.
- **A calmer library and player:** Consistent button feedback, stable play controls, responsive player sizing, Escape to leave the expanded player, configurable crossfade and more useful download/provider errors.
- **More useful library tools:** Artist genres and filtering, local artwork in library/search, favorite-cover mosaics, custom portraits/covers, intelligent playlists, bulk queue/playlist actions, metadata overrides, listening history and optional loudness adjustment.

### Changes

- Store duplicate review decisions per user; changed group membership, metadata or file records reopen stale decisions. Protect the selected winner, shared files, active jobs and storage boundaries during removal; accurately report partial failures.
- Preserve the main playback queue during comparison samples and remove only successfully deleted tracks from the current queue.
- Align CLI, application/package metadata, documentation and installation defaults with this release. Publish qualified Linux amd64/arm64 container images, four host CLI binaries, checksums, installation archive and a release manifest.
- Check upgrade schema against the target manifest instead of a hardcoded schema 12; qualify real managed upgrades from v0.28.1 and v1.0.0 with Docker and rootless Podman.
- **Database Schema:** Migration from schema 12–14 to 15 is additive. Take a verified database backup and protect configuration, cookies and media separately; full schema rollback requires restoring that backup.

### Upgrade from v1.0.0

Use the checksum-verified CLI and Compose files from this release. Preserve
private configuration, mounts, database volume, cookies and proxy settings. Run
`ytmdlctl update --channel development --target 1.1.0-rc.1 --dry-run` before the
real update. The fresh installer is only for new installations. Locally pinned
hotfix images must be replaced by the exact release target before preflight.
Upgrading never automatically removes duplicate candidates or changes audio.

### Known Limits

- Duplicate matching uses normalized title and artist credit, not audio fingerprints. Live, remix and album versions can be intentional. Groups with more than 100 versions are not eligible for bulk removal.
- Deletion is permanent and affects every user's references. Undo applies only to unfinished comparisons; restoring deleted audio requires a separate media backup. Filesystem/database changes cannot be atomic together, so a failed deletion can leave a partially removed item.
- Loudness analysis is opt-in and bounded; it does not scan the whole library automatically. Combined-stream fallback remains disabled by default. Provider/network dependencies and the v1 platform support boundary still apply.

## 1.0.0 — 2026-10-01

### Highlights

- **Official deployment package:** Docker Compose and rootless Podman share a release-pinned installation bundle. Fresh installation creates private database credentials, writable service directories and a storage identity marker without changing existing data.
- **Container release contract:** Backend and frontend images target Linux amd64 and arm64, with pinned base-image digests, OCI source/version labels and published software inventories. Qualification gates run before stable publication.
- **Consistent v1 version:** CLI, backend, frontend package metadata, documentation and deployment defaults use 1.0.0. Database schema stays at 12.

### Fixed

- The update panel now shows the conditional v0.28.0 CLI bootstrap notice before host update commands.
- Numbered release-note instructions render as separate steps, preserving wrapped text and code blocks.
- Managed-update dry runs check target image resolution with host overrides, rejecting pinned hotfix or stale images before reporting readiness. The real update uses the same read-only check; private configuration and subprocess output are omitted from its diagnostics.

- Verify release indexes, platform manifests and actual image identities across Docker classic, Docker containerd and Podman stores. A single retained local RepoDigest no longer incorrectly rejects a valid release.
- Use the same storage guard environment aliases in status, dry runs and real updates. Conflicting identities are blocked without exposing their values.
- Replace an unguarded live lyrics test with a local HTTP fixture so ordinary test runs do not depend on provider availability.

### Upgrade from v0.28.1

Preserve `.env`, music/data mounts, cookies, database volumes and local overrides.
Use the checksum-verified v1 host CLI and the two v1 Compose files. First run
`ytmdlctl update --target 1.0.0 --dry-run`, then perform the update. The dry run
rejects image overrides pinned to an older release or private hotfix. Do not
remove storage checks to work around a bad mount. The fresh installer is only
for new installations; see `INSTALL.md` for exact commands.

For v0.28.0 with disabled Storage Identity Guard, use the v1 CLI directly:
the old CLI blocks before downloading its own fix. No database migration is
required.

### Known Limits

- Provider availability, credentials and network proxy requirements remain external dependencies. Restrictions and provider protection are not bypassed.
- Combined-stream audio fallback is disabled by default; no multiday production soak or throughput comparison is claimed for this release.
- NFS and full Safari/iOS playback are outside the qualified v1 support boundary.

## 0.28.1 — 2026-10-01

### Highlights

- **Provider proxy access:** HTTP clients now accept an explicitly configured private-network proxy. Origin-address validation, redirect protection and `NO_PROXY` routing remain enforced.
- **25 MiB cookie uploads:** Both media-session upload routes and the bundled Nginx proxy accept cookie files up to 25 MiB, with 26 MiB for multipart framing. Managed cookies persist under `/data/cookies` across container recreations.
- **Reliable track timeouts:** A track reaching `YTDM_TRACK_TIMEOUT` is retried within `MUSICDL_MAX_ATTEMPTS` as `TRACK_TIMEOUT`. Explicit cancellation remains cancellation; shutdown leaves interrupted work for recovery. Cancelling a query no longer pauses the YouTube family.
- **Staging cleanup:** Staging is removed after an item's final state is stored, including permanent failures. Startup pruning runs after recovery and preserves active, retryable, unknown and symlinked entries.

### Changes

- Fixed `ytmdlctl update` refusing updates when Storage Identity Guard is intentionally disabled. Missing, mismatched, unavailable or unverifiable storage still blocks updates.
- Treat Music Premium and YouTube Premium item restrictions as candidate failures, preserving session health and allowing resolution to continue with another candidate.
- Added an optional combined-stream audio fallback, **disabled by default**. It is considered only when no audio-only stream exists; preview markers, DRM, protected transports and unsupported codecs are rejected. Audio packets are copied without re-encoding and video never reaches the library.
- Bound combined transfers by size (default 128 MiB) and process time (default 10 minutes, starting after the session slot is granted). Budget and format failures remain candidate scoped and never pause providers or media sessions.
- Isolate each download attempt in its own staging directory. Only verified audio is published; stale files are never adopted as a successful result. Partial transfers are not resumed after an interrupted attempt or restart.
- Report `TRACK_TIMEOUT`, `UNSUPPORTED_MEDIA_FORMAT` and `TRANSFER_BUDGET_EXCEEDED` in the frontend error-code types.
- Correct deployment links and repository workflow documentation; exclude local environment overrides, dependencies and build outputs from container build contexts.
- Preserve explicitly configured custom cookie directories. Database schema remains 12; no database migration is required.

### Upgrade from v0.28.0

**If Storage Identity Guard is disabled, use the v0.28.1 CLI for this update.**
The old v0.28.0 `ytmdlctl` stops during preflight before it can download the fix.

1. Download `ytmdlctl-<os>-<arch>` and `SHA256SUMS` from the
   [v0.28.1 release](https://github.com/Der-Felix/ytmdl/releases/tag/v0.28.1).
2. Verify the downloaded binary's checksum with `sha256sum --ignore-missing -c SHA256SUMS`
   (on macOS, `shasum -a 256 --ignore-missing -c SHA256SUMS`).
3. Make it executable and use that binary directly, substituting your platform
   and installation directory:

   ```sh
   chmod +x ./ytmdlctl-<os>-<arch>
   ./ytmdlctl-<os>-<arch> --project-dir /path/to/ytmdl update --target 0.28.1 --dry-run
   ./ytmdlctl-<os>-<arch> --project-dir /path/to/ytmdl update --target 0.28.1
   ```

Installations with a configured and verified Storage Identity Guard can update
normally. Backup, manifest and image-digest checks still apply.

### Known Limits

- The combined-stream fallback remains disabled until an operator explicitly enables `YTDM_COMBINED_AUDIO_FALLBACK`. Its effect on real bandwidth, verified downloads and provider throttling has not been measured. The controlled comparison plan is documented in `docs/diagnostics/combined-fallback-comparison.md`.
- Combined transfers occupy a session slot for their duration. Waiting for a slot still counts against the track's time limit.
- Historical failed items are not automatically retried. Interrupted partial transfers start again.

## 0.28.0 — 2026-09-20

### Highlights

- **Update Channels:** Administrators can choose between **Stable** (regular releases only, default for existing and new installations) and **Development** (explicitly published prereleases) in the update settings and web interface. `ytmdlctl` supports channel selection and SemVer 2.0.0 comparison with prerelease precedence.
- **Provider & Download Reliability:** Reduced provider request volume through bounded metadata caching, candidate resolution deduplication, escalated YouTube rate-limit backoffs, and non-blocking DRM handling for SoundCloud items.
- **Audio Stream Classification:** HLS audio renditions whose codec is reported as unknown are accepted and probed; combined audio/video streams are never filed as audio, while embedded cover art remains supported.
- **Age-Gate & Session Protection:** YouTube age restrictions ("Sign in to confirm your age", "Verify your age") and unavailable videos are treated as candidate failures rather than session authorization failures. Healthy media sessions remain active without transitioning to `AUTH_FAILED`, while genuine auth failures and bot challenges preserve systemic protections.
- **Failed Job Error Visibility:** Failure reasons from failed download items are propagated directly to parent jobs in the API and displayed in the Downloads UI (`JobCard`), replacing generic failure labels with actionable error details.
- **Discovered Release Deduplication:** Equivalent provider catalog entries for the same release are deduplicated during artist scanning and discovery, preventing redundant download jobs that collide on canonical library storage paths.

### Changes

- **Update System:** `PUT /api/v1/system/update/channel` stores the preferred channel; update status reports channel, prerelease badges, and recommended `ytmdlctl` commands. An installed version newer than the channel offers is never downgraded.
- **ytmdlctl:** `check` and `update` accept `--channel stable|development` and `--target <version>`. Manifest v3 is maintained for stable releases to preserve backward compatibility with installed CLI tooling.
- **Downloads & Diagnostics:** The hourly `throughput summary` log line reports acquisitions, provider requests, reuse, rate limits, cooldown time, and failure reasons.
- **Web UI:** Downloads view displays root item error messages on failed job cards with graceful fallback for historical jobs without parent error metadata.
- **Database Schema:** Schema remains at 12; no database migration is required.

## 0.27.2-rc.2 — 2026-09-11

Second release candidate for the development channel. It is published as a GitHub prerelease, is never offered on the stable channel and does not move the `latest` image tags. It contains everything from 0.27.2-rc.1.

### Highlights

- **Age-restricted videos no longer pause YouTube:** an age restriction of a single YouTube video (`Sorry, this content is age-restricted`, `Verify your age …`) is a candidate failure. The next acceptable candidate is tried; neither a family-wide YouTube pause nor a session failure or session recovery follows. Previously each one paused the whole family for a minute and was hit again on every retry of the item (a quarter of all family pauses in the 0.27.1 logs, eleven of twelve in the first hour of 0.27.2-rc.1). Restricted sources are skipped, never unlocked.
- **"This video is unavailable" no longer pauses YouTube:** the statement is the same candidate failure as `Video unavailable`, which never matched its wording.

### Changes

- **Classification:** rate limits, bot challenges and sign-in or cookie failures keep precedence over both statements. Wording that also mentions sign-in, cookies or the account, or for unavailability a temporary condition, a rate limit or `Service Unavailable`, keeps its previous handling; other messages that merely contain "unavailable" are untouched. Provider prefix and video id are ignored when matching.
- **Retry contract:** a failed candidate is not resolved again in the same attempt, the existing 15-minute negative query cache (per session context) answers it between attempts, and an item whose candidates all fail ends with the existing permanent result instead of a retry loop.
- **Diagnostics:** the hourly `throughput summary` counts `candidate.age_restricted` and `candidate.unavailable` separately for the resolve (`extract`) and the download phase. Details: `docs/diagnostics/age-restricted-candidates.md`.
- **Database Schema:** Schema remains at 12; no database migration is required.

### Known Limits

- A source that resolves but is refused only by the download process (age restriction or unavailability) ends the item with `TRACK_NOT_FOUND` without selecting another candidate. It triggers no pause and no retry loop; the download-phase counters show how often it happens. A download-phase fallback is not part of this release candidate.

### Verification Notes

- The effect on live throughput is not measured yet; it needs its own measurement window in normal operation after a separately authorized rollout.

## 0.27.2-rc.1 — 2026-09-11

Release candidate for the development channel. It is published as a GitHub prerelease, is never offered on the stable channel and does not move the `latest` image tags.

### Highlights

- **Update channels:** Administrators choose **Stable** (regular releases only, the default for existing and new installations) or **Development** (explicitly published, qualified prereleases) in the update settings. Choosing a channel installs nothing and restarts nothing; `ytmdlctl` reads the same setting.
- **Fewer provider requests per acquisition:** identical yt-dlp metadata queries are reused for a bounded time, a candidate is resolved at most once per attempt, DRM-protected SoundCloud items no longer pause SoundCloud, and consecutive YouTube rate limits escalate the family-wide pause instead of meeting the block again every two minutes.
- **Correct audio format classification:** HLS audio renditions whose codec yt-dlp leaves unknown are accepted and probed; combined audio/video streams are never filed as audio, while embedded cover art stays allowed.

### Changes

- **Backend:** `PUT /api/v1/system/update/channel` (administrators, CSRF) stores the channel; the update status reports channel, prerelease markers, the exact `ytmdlctl` commands, a newer stable release on the development channel, and whether a check failed for network reasons. An installed version newer than the channel offers is reported as such and never downgraded.
- **ytmdlctl:** `check` and `update` (including `--dry-run`) accept `--channel stable|development` and `--target <version>`. Precedence: `--channel`, then the installation setting, then stable. SemVer comparison honours prereleases (`0.27.2-rc.1` < `0.27.2-rc.2` < `0.27.2-rc.10` < `0.27.2`), fixing an update from a release candidate to its final release being refused. A prerelease must be installed with the `ytmdlctl` binary of the same release.
- **Release manifest v4:** adds the source commit and the channel and is required for prereleases. Stable releases keep manifest v3 so that already installed `ytmdlctl` versions can read them.
- **Release pipeline:** `vX.Y.Z-rc.N` tags from `dev` publish multi-arch images, CLI binaries, `SHA256SUMS` (now including the manifest) and `release-manifest.json` as a GitHub prerelease; stable tags must be on `main`; published assets, image digests and the unchanged `latest` tags are verified after publishing.
- **Downloads:** the hourly `throughput summary` log line reports acquisitions, provider requests, reuse, rate limits, cooldown time, failure reasons and runnable supply per hour.
- **Database Schema:** Schema remains at 12; no database migration is required.

### Verification Notes

- Throughput improvements are measured with an offline synthetic fixture (31.2 → 7.5 YouTube requests per success). They are not a measured live throughput; a separately authorized twelve-hour run has to establish that.
- The production share of HLS renditions versus combined-only streams among earlier rejections is unknown until the new format diagnostics are evaluated.

**Full Changelog:** `v0.27.1...v0.27.2-rc.1`

## 0.27.1 — 2026-09-10

### Bug Fixes

- **Deferred Session Recovery:** Successful matching and source resolution now release the session lease neutrally. Protected sessions are healed only after a genuinely successful, verified media acquisition through `RecordDownloadOutcome(nil)`.
- **Health Attribution:** Resolve failures remain attributed to the actual provider/session, while independent provider fallback and pre-routing semantics remain unchanged.

### Verification Notes

- This hotfix prevents premature session healing; it does not eliminate all provider rate limits or matching/SoundCloud verification failures.
- Verification diagnostics remain a separate follow-up. Safari/iOS behaviour and acoustic gapless playback/crossfade remain not conclusively verified.

### Changes

- **Database Schema:** Schema remains at 12; no database migration is required.

**Full Changelog:** `v0.27.0...v0.27.1`

## 0.27.0 — 2026-09-10

### Highlights

- **Player Lifecycle & MiniPlayer Polish:** Stabilized persistent playback state across navigation and refined the responsive MiniPlayer for 390 px and 320 px layouts.
- **Queue Visibility:** Improved queue indicators, active download counts, priority presentation, and next-up status across the dashboard and Downloads view.
- **Compose Override Support:** Added optional `compose.ghcr.override.yaml` support for local mounts and environment customizations without changing the versioned stable stack.
- **Knowledge Base & Screenshots:** Expanded the documentation with library, subscriptions, player, storage, troubleshooting, and operational guidance, including current desktop and mobile UI captures.

### Improvements

- **Player State Recovery:** Preserved queue and playback lifecycle state through in-app navigation and browser history transitions.
- **Documentation Accuracy:** Corrected environment-variable names, defaults, API examples, update guidance, and release-facing screenshots against the current implementation.
- **Release Safety:** Kept the database schema at 12 and retained local compose overrides outside the release snapshot.

### Changes

- **Database Schema:** Schema remains at 12; no database migration is required.

### Verification Notes

- Backend and frontend test suites, linting, builds, CLI compilation, and release metadata checks are required release gates.
- Safari/iOS behaviour and acoustic gapless playback/crossfade remain not conclusively verified; Chromium/Firefox desktop is the verified baseline.

**Full Changelog:** `v0.26.0...v0.27.0`

## 0.26.0 — 2026-09-08

### Features

- **Independent Provider Pre-Routing:** Manual download requests automatically evaluate and route to independent media providers (such as SoundCloud) when the YouTube provider family is already known to be unavailable prior to execution, preventing unnecessary attempt failures.
- **Provider Wait Status & Non-Terminal Feedback:** Added explicit "Wartet auf Provider" non-terminal status reporting across the interface when downloads are deferred due to temporary provider or session cooldowns (`SESSION_UNAVAILABLE`).
- **Priority-Differentiated Queue Execution:** Manual download requests default to High priority to ensure user-initiated tasks execute ahead of background tasks, while subscription synchronization jobs remain Low priority.

### Improvements

- **Managed Media Session Recovery & Cooldown Dynamics:** Refined session health lifecycle to distinguish temporary cooldowns from unconfigured or unusable states. Real media download successes legitimately clear active protection and notify eligible waiting jobs for immediate retry.
- **SoundCloud Routing Policy & Subscription Protection:** Subscription and background discovery jobs do not automatically substitute alternative providers, preserving artist catalog integrity and quota limits, while SoundCloud remains fully accessible when manually requested or configured as preferred provider.
- **Live State Synchronization & SSE Updates:** Fixed REST responses and Server-Sent Events (SSE) dispatch to immediately clear stale error codes and error messages when deferred jobs recover and resume downloading.
- **Cookie Replacement State Preservation:** Updating or replacing session credentials preserves operational health history and cooldown state, preventing premature release and sudden flooding of recovering provider backlogs.
- **Ordered Lock-Free Health Persistence:** Transitioned media session health snapshots to an ordered asynchronous persistence drainer, ensuring database writes never hold in-memory session pool family locks.
- **Bounded Recovery Notifications:** Bound and serialized recovery callbacks with context cancellation support, eliminating notification stampedes and blocking when sessions return to service.
- **Conservative Job Origin Compatibility:** Maintained safe default origin attribution and fallback handling across legacy database records and API clients.

### Bug Fixes

- **Tiered Bot Challenge Cooldown Duration:** Bounded bot challenge cooldowns to a finite 24-hour window for first-time challenges, escalating to a finite 72-hour window only upon genuine repeated verification challenges, eliminating indefinite cooldown dead-ends.
- **Metadata Probe Protection Preservation:** Fixed metadata-only probe queries to prevent lightweight inspection passes from clearing active provider media cooldowns or falsely certifying full audio download health.
- **Exhausted & Unusable Session Handling:** Terminated infinite retry loops on non-retriable configurations where no usable or valid session exists, transitioning items to terminal failure rather than indefinitely consuming scheduler cycles.
- **Provider Deferral YouTube Health Neutrality:** Prevented independent provider deferrals or track lookup failures on alternative platforms from penalizing or degrading healthy YouTube media session health.
- **Pool and Database Health State Convergence:** Resolved state divergence between in-memory session pool metrics and persisted database health snapshots, ensuring failure counts and cooldown timestamps remain strictly consistent across restarts and concurrent operations.

### Changes

- **Queue Priority Defaults:** Manual downloads now default to High priority, while background subscription synchronization jobs remain Low priority to ensure interactive requests process ahead of bulk operations.
- **Provider Fallback Boundaries:** Independent provider pre-routing to alternative services (such as SoundCloud) is strictly scoped to manual requests; automated subscription discovery jobs do not substitute alternative providers.
- **Job Origin Attribution:** Retained conservative origin mapping and fallback handling for jobs created in earlier versions.
- **Database Schema:** Schema remains at 12; no database migration is required.

**Full Changelog:** `v0.25.2...v0.26.0`

## 0.25.2 — 2026-09-08

### Bug Fixes

- **Bounded Subscription Synchronization Admission:** Introduced server-owned admission bounding concurrent artist discography walks to 1 across manual, bulk, and scheduled synchronization triggers, preventing upstream request floods.
- **YouTube Music Metadata Request Pacing:** Enforced a token-bucket rate limiter of 1.0 application request/sec (burst 1) across YouTube Music metadata and InnerTube catalogue queries.
- **Managed Session yt-dlp Execution Gate:** Enforced mutual exclusion per managed session (maximum 1 active yt-dlp process per session while preserving cross-session concurrency) with process-start rate limiting (0.5 process starts/sec per session, 2.0 process starts/sec family ceiling).
- **Temporary Provider & Session Protection:** Fixed item failure state handling when encountering bot challenges (`BOT_CHALLENGE`), provider rate limits (`RATE_LIMITED`), or temporary cooldowns (`SESSION_UNAVAILABLE`). Protected states preserve job items in `ItemRetryWait` without consuming ordinary retry budgets or busy-looping while awaiting session eligibility.
- **Early Session Recovery Wakeup:** Wakes applicable session-waiting work and resets platform failure markers immediately when a session recovers or is updated, eliminating unnecessary idle waits.
- **Paused Non-Terminal Deduplication & Atomic Enqueue:** Extended deduplication checking to include paused non-terminal jobs (`HasNonTerminalJob`), preventing duplicate queue creation when subscriptions run while existing jobs remain paused. Enforced serialized check-and-create around release enqueue to guarantee atomic single-job creation under concurrent requests.
- **Subscription Timeout Decoupling:** Decoupled Phase A admission queue waiting from the Phase B catalogue execution budget. Subscriptions waiting in the admission queue receive a fresh 30-minute execution budget upon admission rather than burning down timeout headroom while waiting.

### Changes

- **Database Schema:** Schema remains at 12; no database migration is required.

**Full Changelog:** `v0.25.1...v0.25.2`

## 0.25.1 — 2026-09-08

### Bug Fixes

- **Media Session Pool Waiter Starvation:** Fixed downloader workers becoming stuck while waiting for an unavailable media session. True session exhaustion now promptly releases waiting callers rather than keeping acquisition worker slots blocked until the track timeout.
- **Global Download Tab Counts:** Fixed Downloads page tab badges reflecting the paginated page slice length instead of global database job totals across page navigation and priority filtering. Paused tab badges and filtering accurately represent actionable paused jobs.

### Changes

- **Database Schema:** Schema remains at 12; no database migration is required.

**Full Changelog:** `v0.25.0...v0.25.1`

## 0.25.0 — 2026-09-08

### Features

- **Interactive Playback Queue Drawer:** Slide-over queue drawer panel providing real-time visibility into the current listening session directly from the MiniPlayer or full Now Playing view.
- **Queue Reordering:** Accessible keyboard controls (Move Up / Move Down) and drag-and-drop reordering with boundary disabling and immediate queue index alignment.
- **Direct Queue Item Selection:** Click any queued track to immediately initiate playback while maintaining proper upcoming track progression.
- **"Als Nächstes abspielen" (Play Next):** Insert tracks immediately after the currently playing item, cleanly repositioning existing queue items without duplicate entries.
- **"Zur Queue hinzufügen" (Add to Queue):** Append tracks to the playback queue with full occurrence identity safety across duplicate tracks.
- **Queue Pruning & Clear Controls:** "Nächste leeren" prunes upcoming tracks after the current item while preserving playback history for backward navigation; "Leeren" clears the entire queue and resets the player to idle.

### Improvements

- **Navigation Persistence:** In-memory temporary playback queue and audio state remain continuous across in-app navigation and browser history traversal (Back/Forward).
- **Universal Queue Actions:** Consistent Play Next and Add to Queue action buttons across Library tables, Search results and quick-search flyouts, Album views, Playlists, and Favorites.
- **Snapshot Isolation:** Queue manipulation operates exclusively on client playback state and never mutates persistent Playlists, user Favorites, or background download jobs.
- **Responsive Layout:** Adaptive queue drawer optimized for desktop, tablet, and mobile viewports with dedicated accessible touch-friendly buttons.

### Bug Fixes

- **Audio Seek on Previous Track:** Restored expected player semantics when triggering Previous track past 3 seconds of playback, properly seeking the underlying audio engine to the start of the current track.

### Changes

- **Database Schema:** Schema remains at 12; no database migration is required.
- **Queue Scope:** The playback queue represents temporary client-side session state; persistent collections are managed separately through Playlists.

**Full Changelog:** `v0.24.0...v0.25.0`

## 0.24.0 — 2026-09-07

### Features

- **Fast Local Library Search:** Live search across local artists, releases, and tracks directly within the indexed YTMDL library.
- **Multi-Facet Track Filtering:** Filter tracks by artist, release, release year, and personal Favorites with composable logical constraints.
- **History-Aware Search State:** Search queries, active filters, and sort options are synchronized with browser URL parameters for full navigation and bookmark support.

### Improvements

- **Deterministic Search Ranking:** Strict exact, prefix, and substring relevance scoring with deterministic secondary tie-breakers (`created_at DESC, id DESC`).
- **Debounced Live Search with Stale Protection:** Debounced quick-search input with monotonic sequence tokens to discard delayed or out-of-order network responses.
- **Stable Paginated Navigation:** Consistent offset-based pagination across filtered views with zero duplicates or omitted items.
- **Search Context Actions:** Full integration for toggling Favorites and adding tracks to Playlists directly from search results and flyout menus.
- **Responsive Layout:** Adaptive search controls and header layout ensuring seamless experience across desktop, tablet, and mobile viewports.

### Changes

- **Local Library Isolation:** Library search and filtering operate exclusively on already-indexed local PostgreSQL data. Search does not contact external metadata or media providers and does not create download jobs.
- **Database Schema:** Schema remains at 12; no database migration is required.

**Full Changelog:** `v0.23.0...v0.24.0`

## 0.23.0 — 2026-09-07

### Features

- **Persistent User Playlists:** Added custom playlist management enabling users to create, rename, reorder, and delete playlists with 1-based position sequencing (`1..N`).
- **Track Favorites:** Quick-toggle heart action on tracks with a dedicated Favorites library view and responsive playback.
- **Player & Library Integration:** Seamlessly add tracks or entire albums/releases to existing or new playlists from library tables and player contexts.

### Improvements

- **Cascade Compaction Invariant:** PostgreSQL statement-level trigger guarantees playlist positions automatically re-sequence into contiguous `1..N` integers upon track deletion or removal with zero gaps.
- **Per-User Isolation:** Strict database and API-level tenancy isolation ensuring user playlists and favorites remain private to each authenticated account.
- **Snapshot Playback Semantics:** Enqueuing playlists or favorites creates an independent playback queue snapshot, isolating playback manipulation from stored playlist structure.

### Changes

- **Database Schema:** Database migration Schema 11 → 12 is required. Pre-migration backup is strongly recommended. Direct schema-neutral rollback is unsupported; transactional database backup and restore is required.
- **Rollback Contract:** Direct schema-neutral rollback against Schema 12 is unsupported; transactional database backup and restore is required.

**Full Changelog:** `v0.22.0...v0.23.0`

## 0.22.0 — 2026-09-07

### Features

- Persistent browser player with playback queue, shuffle and repeat modes.
- Album and multi-disc playback with canonical track sequencing.
- Responsive desktop and mobile playback controls with mini-player.

### Improvements

- HTTP Range based media streaming for responsive audio seek behavior.
- Context separation ensures progress ticks do not trigger re-rendering of the application or library view.
- Resilient audio error recovery and cover art fallbacks.

### Bug Fixes

- Fixed selected tracks remaining in buffering state without reliably loading the audio source.

### Changes

- Player queue remains completely separate from the downloader/job queue.
- Stored audio continues to be served natively without silent server-side transcoding.
- **Database Schema:** Schema remains at 11; no database migration is required.

**Full Changelog:** `v0.21.0...v0.22.0`

## 0.21.0 — 2026-09-07

### Features

- Added SoundCloud as an independent media acquisition provider.

### Improvements

- Independent provider-family health, pacing, and cooldown isolation between YouTube and SoundCloud.
- Reused existing metadata, matching, and tagging pipelines for SoundCloud media without altering metadata authority.

### Changes

- Media acquisition may fall back to SoundCloud after legitimate content/candidate exhaustion according to provider policy.
- Protection and systemic failures retain controlled retry behavior and do not trigger immediate provider hopping.
- **Database Schema:** Schema remains at 11; no database migration is required.

**Full Changelog:** `v0.20.1...v0.21.0`

## 0.20.1 — 2026-09-07

### Bug Fixes

- Fixed legacy/external YouTube sessions being removed from the active `SessionPool` whenever a managed session existed.
- Configured legacy and managed sessions now coexist in the runtime pool so a later retry can use another healthy session after a session-specific protection failure.

### Changes

- Preserves controlled retry semantics: no immediate cross-session cycling within the same media attempt.
- **Database Schema:** Schema remains at 11; no database migration is required.

**Full Changelog:** `v0.20.0...v0.20.1`

## 0.20.0 — 2026-09-06

### Features

- **Multiple Authenticated YouTube Sessions:** Added server-managed authenticated YouTube session pool with health tracking, lease accounting, and controlled failover.
- **Media Session Administration:** Integrated media source management into Server Settings (`/settings/server`), enabling administrators to inspect session health, add Netscape cookie files, replace credentials with validation, test connectivity, and configure sessions.
- **Provider Orchestration Foundation:** Introduced `ProviderOrchestrator` coordinating unified media search, resolution, and session-aware downloads across YouTube platform providers.

### Improvements

- **Controlled Session Health & Cooldowns:** Comprehensive session health model (`HEALTHY`, `UNKNOWN`, `RATE_LIMITED`, `BOT_CHALLENGE`, `AUTH_FAILED`) with exponential backoff cooldowns and non-churning UI updates.
- **Request Pacing & Resource Protection:** Per-session and global request limiters combined with exclusive data-plane cookie-jar locks to prevent concurrent cookie corruption and session crossover.
- **Resilient Background Processing:** Downloads maintain session affinity between candidate resolution and media acquisition, with session-specific errors triggering retry waits instead of immediate session cycling or premature track failure.

### Changes

- **Platform Family Unification:** YouTube Music and YouTube are now managed as a common platform family for systemic health and shared cooldowns.
- **Database Schema:** Database migration Schema 10 → 11 is required. Existing legacy cookie configuration remains supported automatically with no manual cookie migration required.
- **Rollback Contract:** Direct schema-neutral rollback against Schema 11 is unsupported; transactional database backup and restore is required.

## 0.19.3 — 2026-09-06

### Improvements

- Simplified the desktop application shell by removing the unused global status/header bar.
- Kept a compact navigation header for mobile layouts.

### Bug Fixes

- Browser-native reload shortcuts such as Cmd+R, Cmd+Shift+R and Ctrl+R are no longer intercepted by player keyboard controls.

### Changes

- Removed the global Live connection badge from the AppShell.
- **Database Schema:** Schema remains at Schema 10; no database migration is required.

## 0.19.2 — 2026-09-06

### Improvements

- Media source resolution now evaluates ranked fallback candidates when the best metadata match cannot be streamed.
- Temporary YouTube throttling uses retry/backoff behavior instead of immediately failing a track where applicable.

### Bug Fixes

- Fixed tracks being permanently marked failed when only the highest-ranked YouTube candidate was unavailable while valid alternatives existed.
- Improved distinction between unavailable media and temporary provider throttling/authentication failures.

### Changes

- Candidate resolution is bounded and deterministic.
- Systemic provider errors stop candidate fan-out to avoid increasing request pressure.
- **Database Schema:** Schema remains at Schema 10; no database migration is required.

## 0.19.1 — 2026-09-06

### Features

- Added a fourth priority level: **Very High**
- Added Very High priority support for subscriptions
- Added Very High priority filtering and controls in the WebUI

### Improvements

- Queue scheduling is now deterministic and easier to understand
- Priority ordering now follows:
  `Very High → High → Normal → Low`
- Jobs with equal priority continue to use FIFO ordering

### Bug Fixes

- Fixed manually selected High priority losing its practical effect against aged background jobs
- Fixed tagged release qualification incorrectly treating pre-existing release tags as publication mutations

### Changes

- Removed automatic starvation-based priority promotion
- Normal and Low jobs no longer increase their priority based on age
- Very High jobs are selected as soon as a worker becomes available
- Already running downloads are never interrupted

### Updates

- Database schema updated from **9 to 10**
- Priority constraints now support values `0–3`
- Release manifest updated for Schema 10 upgrade paths
- Release consistency qualification hardened for tagged releases
- **Database Schema:** This release includes a database migration from **Schema 9 to Schema 10**. A pre-migration backup is required and handled by the managed updater.

## 0.18.1 — 2026-09-05

### Highlights

- **Safe Release Notes Markdown Rendering in WebUI:**
  - Implemented safe, styled Markdown rendering for GitHub release notes under **Settings → System & Updates**.
  - Supports Markdown headings, paragraphs, bullet lists, bold text, inline code, fenced code blocks, and external links styled to match the YTMDL theme.
  - Safe link handling with strict `rel="noopener noreferrer"` and `target="_blank"`, restricting URLs to safe `http://` / `https://` protocols.
  - Zero raw HTML execution: all markdown parsed safely into React elements without `dangerouslySetInnerHTML`.
  - Expandable/collapsible view ("Mehr anzeigen" / "Weniger anzeigen") for longer release notes to preserve clean mobile and desktop layouts.

### Changes

- **Canonical Release Note Generation & Workflow Validation:**
  - Sourced future release notes automatically from `CHANGELOG.md`, including Highlights, Changes, `ytmdlctl update` instructions, and automated compare links.
  - Automated release qualification gate ensuring future release notes contain full content and full changelog compare link, failing fast if notes collapse to compare-only links.
- **Database Schema:** Schema remains at Schema 9; no database migration required.

## 0.18.0 — 2026-09-05

### Added

- **Live Download Queue ETA & Throughput Metrics:**
  - Track-based real-time ETA calculation derived strictly from measured wall-clock item completions (1-hour window with 6-hour fallback).
  - Four confidence tiers (`none` / "Berechnung läuft …", `low`, `medium`, `high`) ensuring no false precision during startup or idle periods.
  - Dedicated isolation of paused jobs (`paused = true`) as a separate status count excluded from active ETA countdowns.
  - Transparent handling of exponential backoff retry states (`"Wartet auf erneuten Versuch"`).
- **Active Processing & Next-Up Live Previews:**
  - Real-time active worker cards displaying current artist, release, track title, track number, processing phase, and per-track progress.
  - Next-Up candidate preview reflecting exact dispatcher eligibility and priority ordering with starvation protection (`EffectivePriority`).
  - EventSource (SSE) background updates keeping queue statistics and active worker states synchronized in real time.
- **Removed Synthetic Global Queue Progress:**
  - Removed misleading global queue progress percentage to prevent erratic regressions in open-ended subscription import environments.
- **Database Schema:** Schema remains at Schema 9; no database migration required.

## 0.17.4 — 2026-09-05

### Changed

- **App-Shell Consolidation:** Unified application administration pages (`/users` and `/settings/server`) into the standard YTMDL `AppShell`.
  - Persistent standard left sidebar and atmospheric glow background across all administrative views.
  - Standard max content width and layout alignment matching the Dashboard and Library.
  - Floating `MiniPlayer` remains active and visible during user and server management.
  - Server settings (`/settings/server`) feature compact local page tab navigation (`Allgemein`, `Downloads`, `Speicher`, `Provider`) with full URL hash synchronization (`#health`, `#updates`, `#startup`, `#downloads`, `#storage`, `#providers`) and browser back/forward history support.
  - Removed obsolete standalone `AdminLayout` and related styling.
- **Database Schema:** Schema remains at Schema 9; no database migration required.

## 0.17.3 — 2026-09-05

### Added

- **Native Multi-Arch Application Containers:** Built and published native OCI multi-platform container images for both `linux/amd64` (x86_64) and `linux/arm64` (aarch64 / Apple Silicon / Raspberry Pi / ARM servers) for both `backend` and `frontend`.
- **Release Manifest Specification v3 (`upgrade_paths` & `platforms`):**
  - Introduced `manifest_version: 3` with an explicit matrix `upgrade_paths` specification defining per-source-schema update classifications:
    - `SourceSchema: 8` → `TargetSchema: 9`: `schema_forward`, `backup_restore_required` (triggers quiescent pre-migration backup)
    - `SourceSchema: 9` → `TargetSchema: 9`: `schema_neutral`, `schema_neutral` (non-quiescent patch update without disabling automatic rollback)
  - Added platform-specific image digest mappings (`images.backend.platforms` and `images.frontend.platforms`) alongside top-level multi-arch index digests.
- **Enhanced Engine & Staging Multi-Arch Verification:**
  - `ytmdlctl` automatically detects target host platform architecture via engine runtime query (`podman info` / `docker info`).
  - Staging verification validates pulled images against either the multi-arch index digest or the platform-specific manifest digest, fail-closing if the host platform is unsupported.
  - Image inspect verification ensures the pulled container architecture matches the target host architecture.
  - Snapshot engine preserves previous working image identity even across cross-architecture upgrades (e.g. historical v0.15.0 emulated AMD64 on ARM64 hosts).
- **Multi-Arch CI & GitHub Actions Release Pipeline:**
  - Integrated `docker/setup-qemu-action` for multi-platform buildx emulation.
  - Cross-compilation builder pattern (`FROM --platform=$BUILDPLATFORM golang:alpine`) in `Containerfile` with `CGO_ENABLED=0` targeting `$TARGETOS/$TARGETARCH` at native host build speed.
  - Non-publishing `workflow_dispatch` verify-only mode qualifies multi-arch image compilation on `ubuntu-latest`.
- **Database Schema:** Schema remains at Schema 9; no database migration required from v0.17.0 / v0.17.1 / v0.17.2.

## 0.17.2 — 2026-09-05

### Fixed

- **GitHub Release Runner Toolchain Hardening:** Hardened PostgreSQL 18 client tool resolution in GitHub Actions runner (`ubuntu-latest`) by prepending `/usr/lib/postgresql/18/bin` to PATH, ensuring `pg_dump`, `pg_restore`, `psql`, and related tools resolve to PostgreSQL 18 rather than pre-installed runner wrappers.
- **Pre-Publication Verify-Only Gate:** Added non-publishing `workflow_dispatch` qualification mode to the release workflow to verify the complete runner environment, toolchain versions, build pipeline, and real PostgreSQL 18 lifecycle tests before tags are published.
- **Binary Resolver Precedence:** Enhanced `resolvePostgresBinary` in test harnesses to honor explicit `MUSICDL_TEST_PG_BIN_DIR` overrides and prioritize PostgreSQL 18 paths.
- **Schema Compatibility:** Database schema remains at Schema 9; no database migration required from v0.17.0.

## 0.17.1 — 2026-09-05

### Fixed

- **Public Release CI Pipeline:** Configured a dedicated PostgreSQL 18 test service container, PostgreSQL 18 client toolchain, and fail-closed readiness validation in the GitHub Actions release workflow. Ensures all disaster recovery and schema migration lifecycle tests (`TestE2E_H`, `TestE2E_I`, `TestE2E_J`) execute against real PostgreSQL 18 before publication.
- **Test Harness Fail-Closed Semantics:** Standardized `ytmdlctl` integration test helpers to skip only when `MUSICDL_TEST_DATABASE_URL` is intentionally unset, and fail hard on any connection or infrastructure failure when configured.
- **Schema Compatibility:** No database schema changes beyond the v0.17.0 canonical artist architecture; database schema remains at Schema 9.

## 0.17.0 — 2026-09-04

### Added

- **Canonical Artist Identity (Schema 9):** Decoupled internal artist identity from external provider IDs using stable UUIDv4 identifiers in `artists.id`.
- **Multi-Provider Source Preservation:** Introduced `artist_sources` table mapping canonical artists to multiple external providers (Spotify, YouTube Music, Deezer) losslessly with upstream provenance and verification tracking.
- **Artist Management CLI Commands:**
  - `ytmdlctl reconcile-artists`: Reconciles artist metadata across multiple providers with dry-run support.
  - `ytmdlctl merge-artists`: Safely consolidates duplicate artist entries into a canonical entity with complete relationship re-linking.
- **Release Manifest v2:** Extended `release-manifest.json` specification supporting `manifest_version: 2`, `update_classification: schema_forward`, `rollback_classification: backup_restore_required`, and `supported_source_schemas: [8]`.
- **Quiescent Pre-Migration Backups:** Enhanced `ytmdlctl update` to drain active jobs, stop old backend services, and capture a verified PostgreSQL custom archive (`pg_dump -Fc`) before executing database migrations.
- **Disaster Recovery Suite (`ytmdlctl recover`):**
  - `ytmdlctl recover status`: Inspects current state, failure classification, active schema, and pre-migration backup location.
  - `ytmdlctl recover resume`: Re-attempts cutover and health validation without re-executing completed migrations.
  - `ytmdlctl recover restore`: Restores the verified pre-migration backup via isolated temporary database swap (`<db>_restore_tmp`) and safely rolls back to the previous Schema 8 release.

### Security / Safety

- **Core Safety Law Enforcement:** Automatic rollback is strictly prohibited once database schema mutations commence. If a post-migration failure occurs, the system transitions into `RECOVERY_REQUIRED` to guarantee old Schema 8 backends are never started against Schema 9 databases.
- **Isolated Database Restore Swaps:** Database restoration in `ytmdlctl recover restore` performs `pg_restore` into a temporary staging database before atomically swapping to the live database name, preventing partial or corrupted restore states.
- **Deterministic State Tracking v2:** Durable state transitions (`PREPARED` → `MUTATING` → `SUCCESS` / `RECOVERY_REQUIRED`) recorded in `.ytmdl/update-state.json` under exclusive host locks.
- **PostgreSQL 18 Compatibility:** Continuous integration and deployment verified against PostgreSQL 18.

## 0.16.0 — 2026-09-04

### Added

- Official host-side lifecycle and update management CLI: `ytmdlctl`.
- Transactional managed updates (`ytmdlctl update`) with multi-stage verification and automatic rollback.
- Read-only preflight analysis and dry-run mode (`ytmdlctl update --dry-run`) to check schema, storage, and image readiness without mutation.
- Verified database backups (`ytmdlctl backup`) producing PostgreSQL custom-format (`pg_dump -Fc`) archives verified via `pg_restore --list`.
- Schema-neutral rollback orchestrator (`ytmdlctl rollback`) protecting deployments with automatic schema drift safeguards.
- Strict cryptographic image digest verification using immutable SHA256 hashes published in `release-manifest.json`.
- Storage Identity Guard verification and active download queue drainage checks before updating.
- Web UI update instructions with copy-to-clipboard button and direct documentation links in System & Updates.
- Native binary distribution of `ytmdlctl` for `linux/amd64`, `linux/arm64`, `darwin/amd64`, and `darwin/arm64` with `SHA256SUMS`.
- Podman Compose provider compatibility check to detect and safely block incompatible Python `podman-compose` implementations.

### Security / Safety

- Rollback invariant: automatic rollback is only permitted when the database schema is confirmed identical (`schema == schemaBefore`).
- Schema drift protection: any detected schema divergence forces `RECOVERY_REQUIRED` state and preserves the pre-update backup without destructive automated modifications.
- Durable transaction state tracking in `.ytmdl/update-state.json` with exclusive host locking (`.ytmdl/update.lock`).
- Surgical atomic `.env` modifications preserving user comments, spacing, and custom variables.
- Zero container socket exposure to application workloads; `ytmdlctl` operates strictly on the host.
- No database migration required (Schema remains 8).

## 0.15.0 — 2026-09-03

### Added

- Public VitePress documentation foundation with local search, dark mode, and comprehensive feature guides.
- GitHub Pages deployment workflow (`.github/workflows/pages.yml`).
- Stable GHCR container publishing workflow (`.github/workflows/ghcr.yml`) for `linux/amd64`.
- Public deployment configuration (`compose.ghcr.yaml`) with configurable `YTMDL_VERSION`.
- GitHub Releases based update detection via official REST API with strict SemVer 2.0 comparison.
- System & Updates status panel in Settings WebUI with safe plain text release notes rendering.
- Manual update check endpoint (`POST /api/v1/system/update/check`) with CSRF protection and singleflight deduplication.

### Security / Privacy

- Hardcoded `https://api.github.com` host guaranteeing protection against SSRF attempts.
- Update checks are completely optional and can be disabled via `MUSICDL_UPDATE_CHECKS_ENABLED=false`.
- Zero telemetry: no user identifiers, music library metrics, or host statistics are transmitted.
- Release notes are rendered strictly as plain text (pre-wrap) with zero HTML execution.

### Distribution

- Support for prebuilt public OCI images via GitHub Container Registry (`ghcr.io/der-felix/ytmdl-*`).
- Source builds remain fully supported via `compose.yaml`.
- Clean separation between internal development repository and public GitHub release repository.

### Important

- Update detection is informational only; v0.15.0 does not perform automatic updates or container restarts.
- No database migration required (Schema remains 8).

## 0.14.1 — 2026-09-03

### Added

- Optional Genius lyrics fallback provider as third tier in lyrics resolver (`LRCLIB -> YouTube Music -> Genius`).
- Conservative song and variant matching with strict false-positive rejection for studio vs live/remix variants.
- Plain-text lyrics support (`.txt` sidecar files; never generates `.lrc` files).
- Runtime enable/disable toggle in Settings with automatic default-off behavior.
- Optional `GENIUS_ACCESS_TOKEN` configuration with token-configured status badge in Settings UI.
- Best-effort unauthenticated web search fallback when no API token is provided.
- Manual track lyrics refresh endpoint (`POST /api/v1/library/tracks/{id}/lyrics/refresh`).
- Read-only missing-lyrics backfill preview endpoint (`GET /api/v1/library/lyrics/backfill/preview`).
- Subtle lyrics source attribution (`Quelle: Genius`) in Web Player for plain-text lyrics.
- Existing synchronized (`.lrc`) and plain (`.txt`) lyrics sidecars are strictly protected and never overwritten.
- Non-fatal error handling with automated 5-minute circuit breaker on consecutive provider failures.
- No database migration required (Schema remains 8).

## 0.14.0 — 2026-09-03

### Added

- Integrated Web Player with persistent mini-player and immersive full-screen Now Playing view.
- Direct authenticated audio streaming endpoint (`GET /api/v1/library/tracks/{id}/stream`) with full HTTP 206 Range seeking support.
- Synchronized (`.lrc`) and plain (`.txt`) lyrics display with smooth autoscrolling and gradient fade mask.
- 10-Band Graphic Equalizer with studio console pill handles and customizable factory presets.
- Precision Parametric Equalizer with configurable filter types, frequency, gain, and Q-factor.
- Client-side DSP pipeline with Preamp, Auto-Headroom protection, Audio Safety Limiter (-0.5 dBFS), Stereo Balance with center notch, and Mono summing.
- Crossfade playback with smart consecutive album transition bypass and deck preloading.
- Real-time Web Audio Visualizer supporting Spectrum Analyzer and Waveform modes.
- Media Session API integration for OS/hardware media keys and background playback control.
- Scoped browser state persistence with safe non-autoplay state restoration.
- Responsive mobile web player viewports.
- No database migration required (Schema remains 8).

## 0.13.6 — 2026-09-02

### Added

- Validated Direct-ID matching fast path in YouTube media provider for exact source video IDs.
- Plausibility and duration validation guards for direct candidates.
- Safe fallback to generic query search on unavailable, geoblocked, or score-rejected direct candidates.
- Comprehensive unit and regression test suite covering exact matches, variant mismatches, and edge cases.
- No database migration required (Schema remains 8).

## 0.13.5 — 2026-09-02

### Fixed

- Batch and artist jobs now show live progress based on persisted job items instead of stale parent-job counters.
- Job list and detail endpoints now report consistent progress.
- Paginated job progress aggregation avoids N+1 queries.
- No database migration required (Schema remains 8).

## 0.13.4 — 2026-09-02

### Added

- Portable versioned JSON export for artist subscriptions (`ytmdl-subscriptions` format v1).
- Two-step subscription import with non-mutating preview, change diffing, duplicate detection, and transactional apply.
- Idempotent subscription imports without automatic job generation or background download triggers.
- Compact subscriptions table with live search, filters (status, active/paused, auto-download, provider), and multi-field sorting.
- Multi-select row selection with bulk actions (enable, pause, sync, export selected, delete with confirmation modal).
- Dedicated full-width administration workspace (`AdminLayout`) with horizontal tab navigation for users, server settings, storage, and diagnostics.
- Responsive layout enhancements across desktop, tablet, and mobile viewports.
- No database migration required (Schema remains 8).

## 0.13.3 — 2026-09-01

### Fixed

- Extract true release cover artwork from YouTube Music release headers, explicitly ignoring artist avatars from `straplineThumbnail`.
- Tolerate capability-related `EPERM` / `EOPNOTSUPP` errors on POSIX `chmod` when writing atomic files to CIFS/SMB storage where permissions are fixed at mount time (`nounix`).
- Ensure strict permission error checking is maintained on local filesystems (`ext4`, `xfs`, `apfs`, `btrfs`).
- Retain NFS filesystem support as experimental.
- Losslessly rewrite Vorbis comment artwork blocks in Ogg Opus files without audio re-encoding, preserving 100% byte-identical audio packets and identical decoded PCM audio waveforms.
- Preserve existing custom/foreign `cover.jpg` sidecar files against unprompted overwrite via atomic write safety.
- Provide admin-authenticated artwork preview and refresh endpoints (`/api/v1/library/releases/{id}/artwork/preview` and `/refresh`) with full transaction safety and idempotency.
- No database migration required (Schema remains 8).

## 0.13.2 — 2026-08-31

### Fixed

- Deduplicate tracks with identical stable `Track.ID` / provider `SourceID` across differently named releases (e.g. standard vs extended/alt single releases).
- Prevent duplicate `tracks.id` persistence collisions (`SQLSTATE 23505`) in PostgreSQL catalog.
- Make existing-track persistence idempotent and race-safe under concurrent workers (`release_id = COALESCE(release_id, ...)`).
- Avoid orphaned/untracked physical audio files on target storage caused by post-placement database transaction rollbacks.
- Preserve representative release ranking deterministically across input orders.
- No database migration required (Schema remains 8).

## 0.13.1 — 2026-08-28

### Fixed

- Fixed false-positive `PATH_MISMATCH` findings for Singles and EPs.
- Integrity audits now use the actual `releases.release_type` from PostgreSQL.
- Canonical path calculation is consistent between audit, repair, reorganize and downloader.
- Compilation / Live / Remix release types now use the same canonical release-type-aware path calculation.
- Existing audit history remains unchanged.
- No database migration required.

## 0.13.0 — 2026-08-28

### Library Integrity

- persistent Quick and Deep audits
- local DB/filesystem reconciliation
- audio, tags, cover and lyrics validation
- legacy and duplicate detection
- zero provider calls during audits
- server-side finding pagination and filters

### Safe Repair

- repair preview before every mutation
- SHA-256 stale-preview protection
- canonical path repair
- safe file adoption
- tag restoration without transcoding
- quarantine instead of direct deletion

### Safety

- Storage Identity Guard before repair
- shared path locking with downloads and maintenance
- atomic no-replace semantics
- crash-safe repair recovery
- idempotent apply
- no automatic repair
- no automatic delete
- no Repair All

### Quarantine

Reserved internal directory:

`/music/.ytmdl-trash`

YTMDL selbst ignoriert dieses Verzeichnis bei Integrity Scans. Media-Server-Administratoren sollen es vom Scan ausschließen (Plex, Jellyfin, Emby, Navidrome ignorieren es nicht zwingend automatisch).

## 0.12.0 — 2026-08-28

Download-Management, Automatisierung, Prioritäten, Zeitsteuerung und erweiterte Abonnement-Steuerung.

### Queue Management

- Low / Normal / High Prioritäten für Download-Aufträge
- Faires Scheduling (Fair Interleaving) zwischen parallelen Jobs
- Starvation Protection & dynamisches Aging für lange wartende Aufträge
- Persistentes, individuelles Job-Pause und Resume
- Konfigurierbarer Worker-Pool (1 bis 4 parallele Download-Worker)
- Live Worker-Limit Hot-Reloading ohne Service-Neustart

### Automation

- Download-Zeitfenster mit nativer Server-Zeitzonen-Unterstützung und DST-Kompensation
- Konfigurierbare Bandbreitenbegrenzung (Rate Limit) pro Download via yt-dlp
- Flexible Release-Type-Filter für Künstler-Abonnements (Alben, EPs, Singles, Live, Compilations, Remixes)
- Konfigurierbare Standard-Download-Priorität für Abonnements

### Retry & History

- Gezieltes Wiederholen einzelner fehlgeschlagener Tracks direkt aus der UI
- Sammel-Wiederholung fehlgeschlagener Tracks pro Job ("Fehlgeschlagene wiederholen")
- Permanente Sicherheit bei Pfadkonflikten (`PATH_CONFLICT` bleibt geschützt und wird beim Bulk-Retry übersprungen)
- Serverseitige Pagination für die Download-Historie mit stabilen Tie-Breakern
- Filterung nach Status und Priorität
- Sicherer, administrativer Verlauf-Cleanup (Musikbibliothek, Audiodateien, Metadaten und Cover bleiben zu 100% unberührt)

### Compatibility & Storage

- **Bestehende Jobs**: Automatische Zuordnung zu Normal-Priorität und unpausiertem Status
- **Bestehende v0.11 Abonnements**: Beibehaltung der Normal-Priorität und bisherigen Release-Typen (Alben, EPs, Singles)
- **Neue Abonnements**: Standard-Priorität konfigurierbar (Initial: Niedrig)
- **Storage Support**: Local (Supported), SMB/CIFS Host Mount (Supported), NFS (Experimental)

## 0.11.0 — 2026-08-28


Zuverlässige Downloads, Crash-Recovery, transaktionale Persistenz und Vorbereitung für Netzwerkspeicher (NFS & SMB).

### Hinzugefügt

* **Zuverlässige Downloads & Crash-Recovery (`internal/storage/staging.go`, `internal/jobs/worker.go`)**:
  * **Persistentes lokales Staging (`/data/staging`)**: Deterministische Verzeichnisstruktur `/data/staging/<item-id>/` für Downloads und Audio-Verarbeitung, die Server-Neustarts und Container-Crashes unbeschadet übersteht.
  * **yt-dlp Download-Resume**: Automatische Fortsetzung unvollständiger Audio-Downloads via HTTP Range Requests (`.part` / `.ytdl`).
  * **Crash-Recovery (SIGTERM / SIGKILL)**: Unterbrochene Items verbleiben im persistenten Staging und setzen nach dem Neustart an der vorhandenen Byte-Grenze an.
  * **Persistente Retry-Steuerung**: Retry-Zähler (`attempts`) wird in PostgreSQL transaktional persistiert und bei Neustarts nicht zurückgesetzt; exponentieller Backoff mit Jitter.
  * **Wartezustände ohne Retry-Verbrauch**: Neue Statuswerte `waiting_for_storage` und `waiting_for_space` pausieren Jobs ohne Verlust von Retry-Versuchen.
  * **Globaler Provider-Cooldown**: Zentraler `MediaCooldownManager` fängt HTTP 429 / Rate-Limits providerweit ab und verhindert Anfragestürme paralleler Worker.

* **Sichere Finalisierung & Dateisystem-Schutz (`internal/storage/library.go`, `internal/storage/rename_*.go`)**:
  * **SHA-256 Validierung**: Prüfung von Größe und SHA-256 Prüfsumme vor der finalen Bibliotheksübernahme.
  * **Race-sicherer atomarer Commit**: Einsatz von `renameat2(RENAME_NOREPLACE)` unter Linux und `link()` + `unlink()` unter macOS/POSIX verhindert TOCTOU Race Conditions und stilles Überschreiben fremder Dateien.
  * **Idempotente Crash-Recovery**: Bereits platzierte Zieldateien werden anhand des SHA-256 Hashes idempotent erkannt, ohne fälschlicherweise `PATH_CONFLICT` auszulösen.
  * **Strikte `PATH_CONFLICT` Sicherheit**: Fremde Dateien am Zielpfad werden unter allen Umständen unverändert erhalten.
  * **Entkoppelte Finalisierung**: Separate, begrenzte Ausführungslane (`finalizerSem = 1`) schützt Netzwerk-Dateisysteme vor Überlastung, während Download-Worker lokal weiterarbeiten.

* **Speicher-Diagnose & Schutz (`internal/storage/guard.go`, `internal/api/handlers/storage.go`)**:
  * **Storage Identity Guard**: Validierung der Identitätsmarkerdatei `.ytmdl-storage-id` vor jeglichen Schreibvorgängen; 0 Schreibzugriffe bei fehlendem oder falschem Marker.
  * **Sicherheit vor Informationslecks**: `GET /api/v1/storage/status` liefert ausschließlich `guard_status` (`disabled | verified | missing | mismatch | invalid`) ohne Exponierung geheimer Guard-IDs oder UUIDs.
  * **Space Guards**: Überwachung konfigurierbarer Mindest-Freispeicher-Grenzwerte für Staging und Zielbibliothek.
  * **Unabhängige Health-Prüfung**: `/api/v1/health?scope=essential` sichert Container-Gesundheit auch bei temporären Speicher-Ausfällen (keine Restart-Loops).
  * **Persistente Queue-Steuerung**: Queue Pause/Resume übersteht Neustarts via Einstellungsdatenbank (`queue.paused`).

* **Frontend Speicher-Diagnose (`frontend/src/components/storage/StoragePanel.tsx`)**:
  * **Speicher-Panel in Einstellungen**: Übersicht über Belegung, freie Kapazität, Dateisystem-Typ und Storage Guard Status.
  * **Manuelle Integritätsprüfung**: "Speicher prüfen"-Aktion mit sofortiger Live-Diagnose.
  * **Queue-Pause-Schalter**: Pausieren und Fortsetzen des Download-Dispatchers direkt aus den Einstellungen.
  * **Erweiterte Download-UX**: Neue Lokalisierungen und Badges für `waiting_for_storage`, `waiting_for_space` und `retry_wait`.

* **Netzwerkspeicher-Architektur & Dokumentation (`docs/storage/`)**:
  * **Host-Mount Architektur**: Bereitstellung von Richtlinien für NFSv4.2 (`docs/storage/nfs.md`) und SMB 3.1.1 (`docs/storage/smb.md`).
  * **Support-Status**:
    * **Local Storage**: Supported
    * **Host-mounted SMB/CIFS**: Supported (Post-Release auf Linux Host-Mount mit SMB 3.1.1, UID/GID 10001 und Storage Identity Guard erfolgreich validiert)
    * **Host-mounted NFS**: Experimental – real NFS release verification pending

* **Datenbankmigration `0006_reliable_downloads_storage.sql`**:
  * Ergänzung der Statuswerte `retry_wait`, `waiting_for_storage`, `waiting_for_space` und `finalizing` im `job_items_status_check` Constraint.
  * Neue Spalten `max_attempts`, `next_retry_at`, `staging_relpath`, `staged_size` und `staged_sha256` auf `job_items`.
  * Partielle B-Tree-Indizes zur Beschleunigung des Dispatchers.

## 0.10.0 — 2026-08-27

Umfassendes lokales Bibliotheks-Erlebnis ("Library Experience & Discoverability"), serverseitige Suche, Filterung, Sortierung, datenbankgestützte Paginierung, dedizierte lokale Künstler- und Release-Detailansichten, technischer Track-Inspektor, formatierte synchronisierte Songtexte und optimiertes Dashboard.

### Hinzugefügt

* **Lokale Bibliotheks-Erfahrung & Navigation (`frontend/src/pages/Library*`)**:
  * **100 % lokale Trennung**: `/library`, `/library/artists/:id` und `/library/releases/:id` arbeiten ausschließlich mit lokalen YTMDL-Datenbankeinträgen und Dateien ohne externe Provider-Netzwerkaufrufe.
  * **Dedizierte lokale Künstleransicht (`/library/artists/:id`)**: Übersicht über alle lokal vorhandenen Alben, EPs, Singles und Tracks eines Künstlers mit Subscription-Status und aggregierter Speichergröße.
  * **Dedizierte lokale Releaseansicht (`/library/releases/:id`)**: Lokale Trackliste mit Multi-Disc-Gruppierung (`Disc 1`, `Disc 2`), Gesamtspieldauer, Dateigröße und Lyrics-Badges.
  * **Track-Detail-Inspektor (`components/music/TrackDetailDialog`)**: Slide-over Dialog mit Anzeige aller Metadaten, technischer Audioparameter (Codec, Bitrate, Sample-Rate, Kanäle), Dateipfad, ISRC und integriertem Lyrics-Viewer.
  * **URL-Synchronisation & Deep-Linking**: Vollständige Synchronisation aller Filter, Suchen, Tabs und Paginierungszustände mit dem Browserverlauf (`/library?view=...&q=...&sort=...&page=...` und `/library?track=<id>`).
  * **Tab-Navigation**: Schneller Wechsel zwischen Releases, Titeln, Künstlern und Wartung.
* **Serverseitige Suche, Filterung & Sortierung (`internal/database/repository/catalog_library.go`)**:
  * **Neue REST-Endpunkte**: `GET /api/v1/library/artists`, `GET /api/v1/library/artists/{id}`, `GET /api/v1/library/releases`, `GET /api/v1/library/releases/{id}`, `GET /api/v1/library/tracks`, `GET /api/v1/library/tracks/{id}` und `GET /api/v1/library/search`.
  * **Parameterisierte Suche**: Sichere ILIKE-Suche über Titel, Künstler und Alben sowie exakte (case-insensitive) ISRC-Suche.
  * **Strikte Sortier-Allowlist**: Absicherung aller Sortier- und Order-Parameter gegen SQL-Injection mit HTTP 400 Bad Request bei ungültigen Eingaben.
  * **Skalierbare Paginierung**: Einheitlicher `meta`-Block `{ count, total, limit, offset }` mit serverseitig begrenzten Limits (Tracks: 50/100, Releases/Artists: 24/120).
* **Verbesserte Songtext-Darstellung (`src/lib/utils/lrc.ts`, `components/music/LyricsPanel`)**:
  * **Robuster LRC-Parser**: Saubere Formatierung synchronisierter Songtexte mit 2- und 3-stelligen Millisekunden, 1–3-stelligen Minuten, Mehrfach-Timestamps, Metadaten-Tags (`[ar:]`, `[ti:]`, `[offset:]`), CRLF- und Unicode/Emoji-Sicherheit.
  * **Flexibler Lyrics-Viewer**: Umschaltbare Zeitanzeige und Unterstützung für Plain-Text, synchrone Texte, instrumentale Stücke und nicht gefundene Songtexte.
* **Dashboard-Optimierung (`frontend/src/pages/Dashboard.tsx`)**:
  * **Echtzeit-SQL-Aggregate**: Schnelle Kennzahlen für Künstler, Releases, Tracks, Dateien, Speicherplatz und Codecs ohne In-Memory Schleifen.
  * **Lyrics-Abdeckung**: Kompakte visualisierte Abdeckung für synchrone, plain und instrumentale Songtexte.
  * **Kürzlich hinzugefügt**: Cover-Vorschau der zuletzt in die Bibliothek importierten Releases.
* **Datenbankmigration `0005_library_indexes.sql`**:
  * Rein additive B-Tree-Indizes für `tracks(created_at DESC)`, `releases(created_at DESC)`, `releases(year DESC, title)` und `tracks(lyrics_state)` zur Beschleunigung von Sortierung und Filterung.

## 0.9.1 — 2026-08-27

### Behoben

* **Lyrics-Backfill Lifecycle-Entkopplung (`internal/library`, `internal/api/handlers`)**:
  * Lyrics backfill now runs independently from the HTTP request lifetime.
  * POST `/api/v1/library/lyrics/backfill` returns immediately with HTTP 202.
  * Client disconnects and HTTP request timeouts no longer cancel active backfills.
  * Backfill remains tied to the application lifecycle and stops cleanly during server shutdown.
  * Backfill status remains queryable independently through GET `/api/v1/library/lyrics/backfill`.
  * Existing single-flight, pacing and transient-error semantics remain unchanged.

## 0.9.0 — 2026-08-27

Universelle Medienserver-Kompatibilität (Plex, Jellyfin, Emby), synchronisierte & Plain-Text Songtexte (LRCLIB & YouTube Music), Sidecar-Dateien, nicht-destruktive Bibliotheks-Reorganisation und UI-Lyrics-Verwaltung.

### Hinzugefügt

* **Universelle Medienserver-Kompatibilität (`internal/storage`, `internal/metadata`, `internal/jobs`)**:
  * Einheitliches Standard-Ablageschema für Plex, Jellyfin und Emby ohne serverspezifische Modi: `<Album Artist>/<YYYY - Title [Type]>/<NN - Title.ext>` (bzw. `<DNN - Title.ext>` bei Multi-Disc-Releases).
  * **Multi-Disc Struktur**: Flache Ordnerstruktur ohne Disc-Unterordner mit Standardpräfixen (`101`, `201` etc.) und nahtlos korrespondierenden Sidecar-Dateinamen.
  * **Cover-Bildverwaltung**: Speicherung von Cover-Bildern als `cover.jpg` (bzw. `cover.png` bei echtem PNG-MIME) im Albumordner ohne Überschreibung bestehender Bilddateien.
  * **Erweiterte Vorbis-Comments**: Standardkonforme Tags `ALBUMARTIST`, `TRACKTOTAL`, `DISCTOTAL`, `COMPILATION` (1/0) und vollständiger Erhalt bestehender Metadaten beim Retagging.
  * **Präzise Künstlerkredit- & Kompilationsklassifikation**: Strukturierte Metadaten provider-übergreifend bevorzugt; zuverlässiger Erhalt legitimer Bandnamen (`Simon & Garfunkel`, `Earth, Wind & Fire`, `Hall & Oates`, `AC/DC`).
  * **Schutz vor stillen Dateiüberschreibungen**: Rückgabe von `PATH_CONFLICT` bei fremden Zieldateien ohne Anlegen von Zähler-Duplikaten (`Song (1).opus`).
* **Songtext- & Lyrics-Integration (`internal/lyrics`, `internal/jobs`)**:
  * **LRCLIB als primärer Provider**: Automatische Suche nach synchronisierten (`.lrc`) und plain (`.txt`) Lyrics mit sequenzieller Token-Bucket-Drosselung (400ms) und strikter `Retry-After`-Auswertung bei HTTP 429.
  * **YouTube Music Fallback**: Automatischer Rückfall auf YouTube Music Plain-Text Lyrics (`next` + `browse` API) bei fehlenden LRCLIB-Treffern.
  * **Sidecar-Dateien als Single Source of Truth**: `.lrc`- (bei synchronen Texten) und `.txt`-Dateien (bei Plain-Text) mit atomarem Schreibvorgang (Temp-Datei, Sync, Rename).
  * **Robuste Zustandsmaschine**: Zustände `unknown`, `available_synced`, `available_plain`, `instrumental` und `not_found` mit 14-Tage-Cooldown bei `not_found`. Transiente Fehler (Netzwerk, Timeouts, 5xx) setzen keinen Cooldown.
  * **Lyrics-Verwaltung per API**: `GET /api/v1/library/tracks/{id}/lyrics`, `POST /api/v1/library/tracks/{id}/lyrics/refresh` und `DELETE /api/v1/library/tracks/{id}/lyrics`.
  * **Bulk Lyrics Backfill (`internal/library/backfill.go`)**: Hintergrund-Job (`POST`/`GET` `/api/v1/library/lyrics/backfill`) zur sequenziellen Single-Flight Nachindizierung bestehender Tracks mit Live-Fortschrittsaktualisierung.
* **Nicht-destruktive Bibliotheks-Reorganisation (`internal/library/compat.go`)**:
  * **Schreibgeschützter Kompatibilitätsreport (`GET /api/v1/library/compatibility`)**: Identifiziert Legacy-Pfade (`artist_folder`, `multidisc_name`, `missing_totals`, `missing_lyrics`).
  * **Bestätigte Reorganisation (`POST /api/v1/library/reorganize`)**: Verschiebt ausgewählte Audio- und Sidecar-Dateien sicher, aktualisiert Dateirekords atomar und bereinigt leere Quellverzeichnisse.
* **Webfrontend-Erweiterungen**:
  * **LyricsBadge & LyricsPanel (`components/music`)**: Status-Badges auf Trackzeilen und interaktives Modal zum Lesen, Aktualisieren und Löschen von Songtexten.
  * **Bibliotheksverwaltung (`/library`)**: Werkzeuge für Server-Kompatibilitätsprüfung, geführte Reorganisation und Lyrics-Backfill.
  * **Erweiterte Einstellungen (`/settings`)**: Toggles für automatische Lyrics-Suche (`lyrics_enabled`) und Sidecar-Dateien (`lyrics_write_sidecar`).
* **Datenbankmigration `0004_lyrics_media_compat.sql`**:
  * Rückwärtskompatible Erweiterung der Tabelle `tracks` um `lyrics_state`, `lyrics_provider`, `lyrics_checked_at` und `compilation`.

## 0.8.0 — 2026-08-27

Lokale Benutzer- und Rechteverwaltung, First-Run Administrator Setup, Argon2id-Passwortsicherheit, serverseitige Sessions und konfigurierbare Trusted Proxies.

### Hinzugefügt

* **First-Run Administrator Setup (`POST /api/v1/auth/setup`)**: Initiales Einrichten des ersten Administrators beim ersten Start ohne Benutzer mit PostgreSQL Advisory Transaction Lock (`7311402659002`) gegen Race Conditions.
* **Passwortsicherheit mit Argon2id (`internal/auth`)**: OWASP-konformes Password-Hashing mit 64 MiB Speicher, $t=3$, $p=2$, 16 Bytes kryptografischem Zufallssalt und 32 Bytes Schlüssel im PHC-Format. Dummy-Verifikation bei unbekannten Benutzern zur vollständigen Eliminierung von Timing-Angriffen.
* **Serverseitiges Session-Management (`internal/auth`, `internal/database/repository/sessions.go`)**: 256-Bit Zufallstoken als `HttpOnly`, `SameSite=Lax` Cookie (`ytmdl_session`), Speicherung in PostgreSQL ausschließlich als SHA-256 Hash. Konfigurierbare Session-Gültigkeit (7 Tage Inaktivität / 30 Tage absolute Lebensdauer), gedrosselte Touch-Aktualisierung (15 Min.) und automatischer stündlicher Hintergrund-Cleanup.
* **CSRF-Schutz (`internal/api/middleware`)**: Double-Submit-Cookie-Verfahren (`ytmdl_csrf`) mit zeitkonstantem Header-Vergleich (`X-CSRF-Token`) für alle mutierenden API-Endpunkte.
* **Login Rate Limiting (`internal/auth/limiter.go`)**: Sliding-Window Limiter gegen Brute-Force-Angriffe (max. 5 Fehlversuche pro 5 Minuten pro Client-IP und pro IP+Benutzername) mit automatischem Cleanup.
* **Rollenmodell (Admin / User)**:
  * **Admin**: Voller Zugriff auf Benutzerverwaltung (`/api/v1/users`), Systemeinstellungen (`PUT /api/v1/settings`) und physische Bibliothekslöschungen.
  * **User**: Zugriff auf Dashboard, Suche, Downloads, Abonnements, Metadaten-Reparaturen, Profil und eigene Sitzungen.
  * *Hinweis:* Die Musikbibliothek bleibt gemeinsam verwaltet (shared library).
* **Benutzerverwaltung (`/users`)**: Administratives Anlegen, Aktivieren/Deaktivieren, Rollenwechsel, Passwort-Reset und Löschen von Benutzern.
* **Last-Admin Invariante**: PostgreSQL Transaction Advisory Lock (`7311402659003`) verhindert, dass der letzte verbleibende Administrator gelöscht, deaktiviert oder herabgestuft wird.
* **Profil- & Sitzungsverwaltung (`/profile`)**: Eigenständiges Ändern des Anzeigenamens, Passwortänderung mit automatischer Abmeldung anderer Sitzungen sowie Übersicht und gezieltes Beenden aktiver Sitzungen.
* **Session Revocation**: Sofortiges Invalidieren und Löschen von Sitzungen in der Datenbank bei Deaktivierung, Passwortänderung oder administrativem Passwort-Reset.
* **Konfigurierbare Trusted Proxies (`MUSICDL_TRUSTED_PROXIES`)**: Sichere Standard-Einstellung (nur Loopback `127.0.0.1/32`, `::1/128`). Sichere Auswertung von `X-Forwarded-For` und `X-Forwarded-Proto` ausschließlich bei Anfragen von explizit vertrauenswürdigen Proxies / Subnetzen; Schutz vor IP- und HTTPS-Spoofing.
* **Authentifizierung für SSE und API-Endpunkte**: `GET /api/v1/events` und alle Anwendungsrouten erfordern eine gültige Session. Öffentliche Endpunkte beschränken sich auf `/health`, `/auth/status`, `/auth/setup` und `/auth/login`.
* **Datenbankmigration `0003_users_sessions.sql`**: Rückwärtskompatibles Anlegen der Tabellen `users` und `sessions` mit Case-Insensitive Unique Index auf Benutzernamen; Bestandsdaten bleiben vollständig erhalten.

### Bekannte Einschränkungen

* **Gemeinsame Bibliothek (Shared Library)**: Die Musikbibliothek wird zwischen allen registrierten Benutzern geteilt; es gibt keine benutzerspezifischen Download-Verzeichnisse oder Multi-Tenant-Isolierung.

## 0.7.0 — 2026-08-27

Bibliotheksverwaltung, Reconciliation, Health-Scanning, sichere Reparaturaktionen und Wartungs-UI.

### Hinzugefügt

* **Library Health Scanning & Reconciliation (`internal/library`)**: Vollständiger Abgleich zwischen physischem Dateisystem und PostgreSQL-Datenbank über `POST`/`GET` `/api/v1/library/scan` und `GET` `/api/v1/library/stats`.
* **Erkennung von 6 Health-Zuständen**: Erkennung von `healthy` (intakt), `missing_file` (DB vorhanden, Datei fehlt), `orphan_file` (Datei vorhanden, DB fehlt), `invalid_file` (korrupte/unlesbare Audiodatei), `metadata_mismatch` (Tags weichen vom Katalog ab) und `duplicate_file` (mehrere Datensätze verweisen auf denselben Track/Pfad).
* **Sicherer Track-Redownload (`POST /api/v1/library/tracks/{id}/redownload`)**: Gezieltes erneutes Herunterladen fehlender Tracks über die bestehende Job-Queue.
* **Verlustfreies Retagging (`POST /api/v1/library/tracks/{id}/retag`)**: Vorbis-Comment-Header-Rewrite für Opus/Ogg-Dateien ohne FFmpeg und ohne Audio-Dekodierung; Stream-Copy (`-c:a copy`) für sonstige Container unter Erhalt eingebetteter und lokaler Cover-Bilder.
* **Sicheres Track-Löschen (`DELETE /api/v1/library/tracks/{id}`)**: Atomares Entfernen physischer Dateien, Dateirekords und Katalogeinträge.
* **Chirurgisches Release-Löschen (`DELETE /api/v1/library/releases/{id}`)**: Löscht ausschließlich registrierte Track-Dateien und `cover.jpg` des Releases; unbekannte oder verwaiste Dateien im Ordner bleiben erhalten (kein blindes `RemoveAll`).
* **Sicheres Orphan-Löschen (`DELETE /api/v1/library/scan/issues/{id}`)**: Löschen verwaister Dateien ausschließlich über serverseitig generierte Scan-Issue-IDs mit Verifikation vor I/O.
* **Dateisystem-Confinement & Symlink-Schutz**: Striktes Confinement gegen Path Traversal (`../`) und Symlink-Escape vor jeglichen Dateioperationen.
* **Parallele Job-Konfliktvermeidung**: Automatische Prüfung auf aktive Downloads vor Retag, Redownload und Delete (Rückgabe von HTTP 409 Conflict bei Konflikten).
* **SSE Scan-Fortschritt**: Echtzeitübertragung des Scan-Fortschritts über `/api/v1/events` (`library_scan_started`, `library_scan_progress`, `library_scan_completed`).
* **Bibliotheks- und Wartungs-UI**: Interaktive `/library`-Seite mit Speicher- und Health-Metriken, On-Demand-Scan, Filterchips und Aktionsschaltflächen für Reparatur und Löschung.

### Bekannte Einschränkungen

* **Große / langsame Speicher**: Tiefenscans auf sehr großen Bibliotheken oder langsamen SMB/NFS-Netzwerk-Mounts können längere Ausführungszeiten beanspruchen.

## 0.6.0 — 2026-08-27


Künstler-Abonnements mit automatischer Diskografie-Synchronisation, periodischer Scheduler, Deezer Request-Pacing und UI-Verwaltung.

### Hinzugefügt

* **Künstler-Abonnements (`internal/subscriptions`)**: Dauerhafte Beobachtung von Künstlern (`GET`/`POST` `/api/v1/subscriptions`, `GET`/`PATCH`/`DELETE` `/api/v1/subscriptions/{id}`). Ein Sync vergleicht die Diskografie beim jeweiligen Metadatenprovider mit der lokalen Bibliothek und erkennt neu erschienene Releases und Aufnahmen.
* **Manuelle und geplante Synchronisation**: Manueller Sync-Trigger (`POST /api/v1/subscriptions/{id}/sync`) und konfigurierbarer Hintergrund-Scheduler (`MUSICDL_SUBSCRIPTIONS_ENABLED`, `MUSICDL_SUBSCRIPTION_SYNC_INTERVAL`, `MUSICDL_SUBSCRIPTION_CHECK_INTERVAL`, `MUSICDL_SUBSCRIPTION_RETRY_INTERVAL`, `MUSICDL_SUBSCRIPTION_SYNC_TIMEOUT`, `MUSICDL_SUBSCRIPTION_BATCH_SIZE`).
* **Automatischer Download neu entdeckter Tracks**: Optionales automatisches Einreihen fehlender Releases in die Download-Warteschlange (`auto_download`) unter Berücksichtigung von Release-Filtern (Alben, Singles, EPs).
* **Persistenter Abonnement-Zustand**: PostgreSQL-Schema `0002_artist_subscriptions.sql` mit Tabellen `artist_subscriptions`, `subscription_sync_runs` und `subscription_sync_run_items` zur dauerhaften Speicherung von Metadaten, Synchronisationsergebnissen und Fehlern.
* **Subscription SSE-Events**: Echtzeit-Fortschrittsaktualisierung über `/api/v1/events` (`subscription.sync.started`, `subscription.sync.progress`, `subscription.sync.completed`, `subscription.sync.failed`).
* **Abonnement-Verwaltungs-UI**: Eigene Seite `/subscriptions` mit Statusübersicht, manuellem Sync, Auto-Download-Toggle, Pausieren/Fortsetzen und Löschen; Schnellzugriff über `SubscribeControl` auf Künstlerseiten.
* **Deezer Request-Pacing & Bounded Retry (`internal/provider/deezer`)**: Token-Bucket-Drosselung (`MUSICDL_DEEZER_REQUESTS_PER_SECOND`, `MUSICDL_DEEZER_BURST`) und begrenzter exponentieller Retry (`MUSICDL_DEEZER_MAX_RETRIES`, `MUSICDL_DEEZER_RETRY_BACKOFF`, `MUSICDL_DEEZER_MAX_RETRY_BACKOFF`) für zuverlässige Synchronisation großer Diskografien ohne Deezer-Quota-Verluste. Liveness-Probes werden bewusst ungedrosselt ausgeführt.
* **Partielles Sync-Retry-Scheduling**: Differenzierte Folgezeitpunkte (`apperr.Retryable`): Vorübergehende Fehler (z. B. Rate Limits) werden nach dem kürzeren Retry-Intervall erneut versucht; permanente Fehler behalten das normale Sync-Intervall.
* **Schutz vor doppelten Queue-Einträgen**: Verhinderung redundanter Downloads bei noch unfertigen Jobs für dasselbe Release.

### Bekannte Einschränkungen

* **Batch-Deduplizierung**: Der In-Memory-Dedup-Check läuft bei großen Release-Mengen in O(n²), liegt bei 185 Releases jedoch im Bereich von ~0,2s gegenüber ~47s Gesamtsync-Dauer.
* **Geteilte Releases bei parallelem Sync**: Wenn zwei unterschiedliche Künstler dasselbe Release teilen, kann ein gleichzeitiger Sync beider Abonnements kurzzeitig parallele Queue-Einträge erzeugen; keine Datenkorruption.
* **Deezer-Liveness-Probe**: Die Verfügbarkeitsprüfung wird absichtlich nicht gedrosselt, um stets den aktuellen Provider-Status zu liefern.

## 0.5.0 — 2026-08-27

Deezer als standardmäßiger credential-freier Metadatenprovider, Spotify als optionaler Metadatenprovider, Provider-Fallback-Kette und automatisierte CI/CD Release-Pipeline.

### Hinzugefügt

* **Deezer Metadatenprovider (`internal/provider/deezer`)**: Verwendet Deezer's öffentlich zugängliche Katalog-Endpunkte (`/search/artist`, `/artist/:id`, `/artist/:id/albums`, `/album/:id`, `/album/:id/tracks`, `/track/:id`) für vollständige Künstlersuche, Diskografien und Tracklisten inklusive ISRC, Track-/Disc-Nummerierung und hochauflösenden Coverbildern. Erfordert keine Zugangsdaten, API-Keys oder ARL-Cookies und wird ausschließlich für Metadaten verwendet (kein Deezer-Audio/Previews).
* **Provider-Hierarchie & Metadata Fallback**: Deezer ist der neue Standard-Metadatenprovider (`default_metadata: "deezer"`). Fällt Deezer durch Netzwerkfehler, Timeouts oder Rate-Limits aus (`PROVIDER_UNAVAILABLE`), greift das Backend transparent auf YouTube Music zurück. YouTube Music bleibt der primäre Media-/Audio-Provider mit YouTube als Audio-Fallback.
* **Spotify Metadatenprovider (`internal/provider/spotify`)**: Vollständig integriert als optionaler Metadatenprovider über die Spotify Web API (Client Credentials Flow). Wird automatisch aktiviert, wenn `YTDM_SPOTIFY_CLIENT_ID` und `YTDM_SPOTIFY_CLIENT_SECRET` gesetzt sind.
* **Deezer URL- und URI-Erkennung**: Der Resolver (`GET /api/v1/resolve?url=`) und das Frontend erkennen `deezer.com`- und `www.deezer.com`-Adressen (inklusive Sprachpräfixen wie `/de/album/...`) sowie URIs im Format `deezer:artist:...`, `deezer:album:...` und `deezer:track:...`.
* **Gitea CI/CD Release-Pipeline (`.gitea/workflows/release.yml`)**: Automatischer Multi-Job Release-Workflow bei `v*`-Tags für Linting, Tests, PostgreSQL-Integration, Race-Tests, Versionsabgleich und Bereitstellung der Container-Images (`linux/amd64`) in der Gitea Package Registry.
* **Frontend-Aktualisierung**: Servereinstellungen listen Deezer als aktiven Standard-Metadatenprovider; Entdecken-Seite und Eingabevalidierung unterstützen Deezer-Links und -URIs.

### Geändert

* **Standardkonfiguration**: `default_metadata` wechselt von `spotify`/`ytmusic` auf `deezer`. `default_media` bleibt `ytmusic`.

## 0.4.0 — 2026-08-26

Webfrontend für YTMDL, dazu die Backend-Korrekturen, die dafür nötig waren.

### Hinzugefügt

* **Webfrontend V1** auf Bun, React 19, TypeScript, Vite, Tailwind CSS 4,
  shadcn/ui und Base UI: Dashboard, Entdecken, Künstler, Release, Downloads,
  Bibliothek, Servereinstellungen und 404. Navigation über die History API ohne
  Router-Bibliothek, Datenzugriff über `fetch`.
* **Live-Fortschritt über SSE.** Die Downloadansicht folgt `GET /api/v1/events`
  mit der nativen `EventSource` — Status, Zähler und aktueller Track ohne
  Neuladen. Die Ansicht bleibt bedienbar, wenn der Strom abreißt, und lädt beim
  Wiederverbinden nach.
* **Dritter Container `ytmdl-frontend`:** Bun baut, `nginx:alpine` liefert aus.
  Er übernimmt den Host-Port und reicht `/api/*` an `backend:8080` weiter.
  Backend und PostgreSQL veröffentlichen keinen Host-Port mehr.
* **`GET /api/v1/resolve?url=`** löst eine eingefügte Adresse zu Provider, Typ
  und ID auf. Damit versteht das Backend Kanal-, Album- und Spotify-Adressen —
  und über `yt-dlp` auch Handle-Adressen wie `youtube.com/@name`, die selbst
  keine Kanal-ID enthalten. Die Logik liegt im neuen Paket `internal/resolve`;
  das Frontend entscheidet nur noch, ob eine Eingabe gesucht oder aufgelöst wird.

### Behoben

* **Diskografien brachen bei zehn Alben und zehn Singles ab.** Auf den
  „Alle anzeigen"-Seiten trägt jeder Eintrag ein Überlaufmenü mit einem
  „Zum Künstler"-Ziel. `node.browseID()` durchsuchte den Teilbaum, und weil der
  in sortierter Schlüsselreihenfolge durchlaufen wird, kam `menu` vor
  `navigationEndpoint`: jedes Release dieser Seiten wurde als der Künstler
  gelesen und verworfen. `browseID()` bevorzugt jetzt das eigene Navigationsziel
  — dasselbe Muster, das `videoID()` schon verwendet. Linkin Park: 20 → 69
  Releases, Daft Punk: 20 → 38, Lacazette: 12 → 49.
* **Der SSE-Endpunkt sendete seine Header nicht.** `GET /api/v1/events` rief
  `Flush()` vor dem Setzen der Header auf; der Flush committet die Antwort, also
  gingen `Content-Type: text/event-stream` und die übrigen Header verloren.
  Browser lehnen einen Strom ohne `text/event-stream` ab, womit `EventSource`
  grundsätzlich nicht funktionierte.
* **Der API-Proxy fiel nach einem Backend-Neustart auf 502.** nginx löst einen
  literalen Host in `proxy_pass` einmal beim Start auf. Der Upstream läuft jetzt
  über eine Variable, sodass die Auflösung pro Anfrage passiert; der `resolver`
  wird beim Start aus `/etc/resolv.conf` gelesen und ist damit unabhängig vom
  konfigurierten Subnetz.
* **`index.html` wurde vom Browser gecacht** und zeigte nach einem Update
  weiterhin die Bundles der Vorversion. Sie wird jetzt mit `no-cache,
  must-revalidate` ausgeliefert, die gehashten Assets unverändert mit
  `immutable`.
* **Die Transcoding-Einstellung war nicht speicherbar.** Das Frontend bot einen
  Schalter für `allow_transcode` an, das `PUT /settings` nicht annimmt — der
  Speicherversuch endete in HTTP 400. Der Wert wird beim Serverstart festgelegt
  und steht jetzt schreibgeschützt unter „Beim Start festgelegt".
* **Die Sidebar verschwand bei normalen Desktop-Breiten**, weil sie am
  `lg`-Breakpoint (1024 px) hing. Sie erscheint jetzt ab `md` (768 px).

### Geändert

* **Providerdarstellung** in den Servereinstellungen ist nach Provider gruppiert
  statt nach Rolle: `ytmusic` erscheint einmal mit beiden Rollen statt zweimal.
  Weicht der konfigurierte Standard-Metadatenprovider von der Registry ab — etwa
  wenn Spotify ohne Zugangsdaten konfiguriert ist — wird das benannt.
* **Einstellungstexte** benennen keine Dateiformate mehr, die der Workflow nicht
  zusichert; zur Laufzeit änderbare Werte sind von den beim Start festgelegten
  getrennt.
* **Design-Finish:** kräftigere, weich geblurrte Akzent-Glows im Hintergrund,
  Panels mit Blur, Schatten und heller Oberkante, ruhigerer Sidebar-Zustand,
  gleich hohe Release-Karten und ein Dashboard mit weniger Leerraum.

## 0.3.1

Deployment-Struktur für die spätere Webanwendung vorbereitet. Am Backend-Code
wurde nichts geändert.

### Geändert

* **Getrennte, benannte Container.** Aus den Compose-Services `postgres` und
  `musicdl` werden `db` und `backend`, die Container heißen `ytmdl-db` und
  `ytmdl-backend`, der Compose-Projektname ist `ytmdl`. PostgreSQL läuft
  ausschließlich in `ytmdl-db`; Go-Backend, Worker, `yt-dlp`, `ffmpeg` und
  `ffprobe` bleiben zusammen in `ytmdl-backend`.
* **Eigenes Bridge-Netz `ytmdl-net`** mit dem Subnetz `172.31.250.0/28`. Es ist
  bewusst nicht `internal: true`, weil das Backend ausgehenden HTTPS-Zugriff für
  die Provider und `yt-dlp` braucht. Es sind keine statischen Container-IPs
  konfiguriert — die Auflösung läuft über die Service-Namen `db` und `backend`.
* **Volume umbenannt** auf `ytmdl-postgres-data`. Der Mount bleibt auf
  `/var/lib/postgresql`, weil `postgres:18-alpine` mit einem Volume auf dem
  älteren `/var/lib/postgresql/data` den Start verweigert.
* **Standard-Datenbankname und -benutzer** sind jetzt `ytmdl`.
* **Compose-eigene Variablen** heißen `YTMDL_VERSION`, `YTMDL_HOST_PORT`,
  `YTMDL_DATA_PATH`, `YTMDL_MUSIC_PATH` und `YTMDL_ENV_FILE`. Die
  Backend-Variablen behalten das Präfix `MUSICDL_*`; sie wurden bewusst nicht
  aus kosmetischen Gründen umbenannt.

### Dokumentation

* `docs/DEPLOYMENT.md` beschreibt die Drei-Container-Zielarchitektur, das Netz
  samt Subnetz, den Kollisionshinweis und den Weg zum späteren
  `ytmdl-frontend`, das den Host-Port übernimmt und `/api/*` an `backend:8080`
  weiterreicht.

### Unverändert

Backend-Port 8080 bleibt veröffentlicht, PostgreSQL weiterhin ohne Host-Port.
Rootless Podman, UID 10001, `/app` nicht beschreibbar, `/music` beschreibbar,
Healthchecks, Startup-Retry, Graceful Shutdown und die Job-Recovery sind
unverändert und erneut verifiziert. Es wurde kein Frontend-Container angelegt.

## 0.3.0

Umstellung des Katalogs von SQLite auf PostgreSQL.

### Geändert

* **PostgreSQL 18 statt SQLite.** Der Katalog liegt vollständig in PostgreSQL,
  angebunden über `pgx/v5` mit `pgxpool` und dem `stdlib`-Adapter, sodass der
  bestehende Repository-Layer auf `database/sql` unverändert bleibt.
* **Konfiguration über eine Verbindungs-URL.** `MUSICDL_DATABASE_URL` ersetzt
  `MUSICDL_DATABASE` und `YTDM_DATABASE_PATH`. Beide alten Variablen führen
  jetzt zu einem klaren Startfehler statt zu einem stillen Rückfall auf einen
  Standardwert. Die URL wird nur ohne Passwort geloggt.
* **Konfigurierbarer Connection Pool** über `MUSICDL_DB_MAX_CONNS`,
  `MUSICDL_DB_MIN_CONNS`, `MUSICDL_DB_MAX_CONN_LIFETIME`,
  `MUSICDL_DB_MAX_CONN_IDLE_TIME` und `MUSICDL_DB_CONNECT_TIMEOUT`.
* **Schema auf native PostgreSQL-Typen** portiert: `timestamptz` statt
  Textzeitstempeln, `jsonb` für die JSON-Spalten, `double precision` für
  Bewertungen und Bitraten sowie CHECK-Constraints für Job-, Item-, Release- und
  Quellentypen.
* **Compose** startet zusätzlich `postgres:18-alpine` mit eigenem Healthcheck
  und dem Named Volume `postgres_data`. Die Datenbank wird nicht auf dem Host
  veröffentlicht; nach außen bleibt nur Port 8080.
* **Job-Recovery ist deterministisch.** Nach Shutdown, Absturz oder Neustart ist
  jeder nicht abgeschlossene Job `queued` und jedes nicht abgeschlossene Item
  `pending`. Kein Job bleibt in `downloading` stehen.
* **Job-Zähler** werden in einem einzigen `UPDATE ... RETURNING` neu berechnet
  und zurückgelesen, statt in zwei getrennten Anweisungen.

### Hinzugefügt

* **Atomares Speichern eines Downloads.** Künstler, Release, Aufnahme, Quellen
  und Bibliotheksdatei werden in einer Transaktion geschrieben. Ein Abbruch
  hinterlässt keine Aufnahme ohne Datei und keine Datei ohne Aufnahme.
* **Startup-Retry mit Backoff.** Ist PostgreSQL beim Compose-Start noch nicht
  bereit, wartet das Backend begrenzt (`MUSICDL_DB_STARTUP_TIMEOUT`) statt sofort
  abzustürzen — ohne Endlosschleife.
* **Migrationen laufen unter einem Advisory Lock**, sodass zwei gleichzeitig
  startende Prozesse dieselbe Migration nicht doppelt anwenden.
* **PostgreSQL-Integrationstests** mit einem eigenen Schema pro Test, inklusive
  Tests für gleichzeitige Track-Upserts, gleichzeitige Statuswechsel,
  Zählerkonsistenz und Recovery.
* **Strukturtests des Ogg/Opus-Tag-Writers**: Seitenprüfsummen, Lacing,
  unveränderter `OpusHead`, mehrseitige große Cover, Unicode-Metadaten und
  Lesbarkeit mit `ffprobe`/`ffmpeg` nach dem Schreiben.
* `README.md` und dieses Changelog.

### Behoben

* **yt-dlp wurde mit einer ungültigen Option aufgerufen.** Jede
  Metadatenabfrage übergab `--no-playlist-metafiles`, das es in yt-dlp nicht
  gibt; der Prozess brach mit „no such option“ ab, sodass Suche, Auflösung und
  Download scheiterten. Die Option ist entfernt — `--dump-json` impliziert
  ohnehin `--simulate`. Ein Test prüft die tatsächlich verwendeten
  Argumentvektoren gegen ein installiertes yt-dlp.
* **Gleichzeitige Statuswechsel konnten sich überschreiben.** Job- und
  Item-Updates lesen den aktuellen Zustand jetzt mit `SELECT ... FOR UPDATE`,
  sodass eine Abbruchanforderung nicht mehr von einem parallelen
  Fortschrittsupdate verworfen wird.
* **Gleichzeitiges Speichern derselben Aufnahme** konnte zwei Zeilen erzeugen.
  Der Upsert serialisiert sich jetzt über transaktionsgebundene Advisory Locks
  auf ISRC und Identitätsschlüssel, ergänzt um einen eindeutigen Index auf
  nicht leere ISRCs.
* **Der aufgelöste Job-Name wurde nicht gespeichert.** Ein Job zeigte dauerhaft
  seine Ziel-ID statt des Künstler- oder Releasenamens.
* **Ein wiederaufgenommener Job blieb als `queued` sichtbar**, während seine
  Worker bereits liefen.
* **Eine bereits abgelegte Bibliotheksdatei wurde beim Herunterfahren nicht mehr
  im Katalog vermerkt.** Der abschließende Katalogschreibvorgang läuft jetzt mit
  eigenem, begrenztem Kontext.
* **Ein unlesbares YouTube-Music-Album lieferte still eine leere Trackliste.**
  Jetzt gibt es einen sauberen Providerfehler.
* **Beim Herunterfahren wurden abgebrochene Datenbankabfragen als `ERROR`
  geloggt**, obwohl sie zum normalen Shutdown gehören.
* **Der Sortierschlüssel eines Künstlers** blieb leer, wenn kein Name geliefert
  wurde.

### Entfernt

* SQLite-Treiber (`modernc.org/sqlite`), DSN, PRAGMA-Anweisungen, die auf einen
  einzelnen Writer beschränkte Pool-Konfiguration, der Datenbankdateipfad
  `/data/musicdl.db` und alle SQLite-spezifischen Tests und Dokumentation.

## 0.2.2

Containerisierung mit Alpine und rootless Podman, natives Ogg/Opus-Tagging,
Prozessgruppen-Abbruch für yt-dlp und ffmpeg, SSE-Event-Stream.
