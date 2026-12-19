# Configuration Reference

YTMDL's backend is configured from **environment variables** (and, optionally, a
YAML file). In the standard container deployment every value comes from `.env`,
which Compose passes to the `ytmdl-backend` container. A template with safe
example values ships as [`.env.example`](https://github.com/Der-Felix/ytmdl/blob/main/.env.example).

## How configuration is resolved

The backend builds its configuration in this order, where each later step wins:

1. **Built-in defaults** (documented in the tables below).
2. **YAML file** — only if a `config.yaml` exists at the working directory, or a
   path is passed explicitly. The official container images do **not** mount one,
   so this is rarely used.
3. **Environment variables** — always override the YAML file and the defaults.

### Variable name prefixes

| Prefix | Meaning |
| :--- | :--- |
| `MUSICDL_*` | The canonical, supported container contract. Prefer these. |
| `YTDM_*` | Legacy aliases kept for backwards compatibility. |

When the same setting is provided under both prefixes, **`MUSICDL_*` wins**. For
the core settings (`MUSICDL_LISTEN_ADDR`, `MUSICDL_LIBRARY`,
`MUSICDL_CONCURRENT_DOWNLOADS`, `MUSICDL_YTDLP`, `MUSICDL_FFMPEG`,
`MUSICDL_FFPROBE`, `MUSICDL_DATABASE_URL`) a present canonical value also
suppresses parsing of the legacy alias, so a stale `YTDM_*` value cannot make a
valid `MUSICDL_*` configuration fail to start.

> [!WARNING]
> The removed SQLite variables `MUSICDL_DATABASE` and `YTDM_DATABASE_PATH` are
> rejected with a clear startup error. Use `MUSICDL_DATABASE_URL` (PostgreSQL).

### Dynamic settings (no restart)

A subset of settings — worker concurrency, the limit of waiting jobs per user,
lyrics toggles, minimum match score, the Genius fallback — can also be changed at runtime by an administrator in
**Settings** (`PUT /api/v1/settings`). Runtime changes are stored in the database
and take precedence over the environment for those specific fields.

The subscription settings in the **Downloads** tab exist only there and have no
environment variable: the defaults for new subscriptions (auto download,
priority, release filter) and **Beteiligungen laden**
(`subscription_include_appearances`, on by default), which applies to every
subscription without its own choice from its next sync on. See
[Artist Subscriptions](/features/subscriptions#appearances).

---

## Core Service

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_LISTEN_ADDR` | `0.0.0.0:8080` | Address and port for the Go HTTP API. |
| `MUSICDL_DATABASE_URL` | *(required)* | PostgreSQL connection string, e.g. `postgres://ytmdl:pass@db:5432/ytmdl?sslmode=disable`. |
| `MUSICDL_LIBRARY` | `/music` *(container)* | Target directory for the organised music library. |
| `MUSICDL_TRUSTED_PROXIES` | `127.0.0.1/32,::1/128` | Comma-separated CIDRs/IPs trusted for `X-Forwarded-For` and `X-Forwarded-Proto`. The header is read from the right: the first address that is not a trusted proxy is the client. `compose.ghcr.yaml` passes `127.0.0.1/32,::1/128,172.31.250.0/28` so the frontend proxy is trusted out of the box; `compose.all-in-one.yaml` trusts loopback only, and behind a reverse proxy this must name that proxy: otherwise all users share one address and therefore one set of per-address limits, including the five pending device sign-ins per source. See [Single image](/single-image#behind-a-reverse-proxy). |
| `MUSICDL_COOKIE_SECURE` | `false` | Force the `Secure` flag on session cookies (enable when serving over HTTPS). |
| `MUSICDL_HSTS_MAX_AGE` | `0` | Single image. `Strict-Transport-Security` max-age in seconds, sent only on requests that arrived over HTTPS (TLS, or `X-Forwarded-Proto: https` from a trusted proxy; `MUSICDL_COOKIE_SECURE` does not count). `0` sends no header; at most 63072000 (two years). Start with `300`, read [Users & Security → HSTS](/security#hsts) first. YAML `server.hsts_max_age`, legacy alias `YTDM_HSTS_MAX_AGE`. |
| `NGINX_TRUSTED_PROXIES` | *(empty)* | Two-image layout only, read by the frontend container. Comma-separated addresses or CIDR ranges of your own reverse proxy in front of it. From these peers the frontend accepts `X-Forwarded-For` (the browser's address, used for the per-address sign-in limits, the five pending device sign-ins per source, and in logs) and `X-Forwarded-Proto` (so cookies get the `Secure` flag behind HTTPS). Empty trusts nobody: every request then counts as coming from the proxy. An entry that is not an address or range stops the container at start. With the single image use `MUSICDL_TRUSTED_PROXIES`. |
| `NGINX_HSTS_MAX_AGE` | `0` | Two-image layout only, read by the frontend container. `Strict-Transport-Security` max-age in seconds for requests that came with `X-Forwarded-Proto: https` from a proxy in `NGINX_TRUSTED_PROXIES`. `0` sends no header; anything but 0 to 63072000 stops the container at start. Read [Users & Security → HSTS](/security#hsts) first. |
| `MUSICDL_WEB_DIR` | *(empty)* · `/app/web` *(single image)* | Directory holding the built web application (`index.html`, `assets/`). When set, the backend serves it on its own listener next to the API, with the cache, security and compression rules of the frontend image's nginx; the backend refuses to start if the directory is not a frontend build. Empty serves the API only, as in the two-image layout. Set by the `ghcr.io/der-felix/ytmdl` image; see [Single image](/single-image). |

### Outbound proxy

Set `HTTP_PROXY` and `HTTPS_PROXY` in the deployment `.env` when providers must
be reached through a proxy. Both Compose files pass that file to the backend.
Set the lowercase `http_proxy` and `https_proxy` aliases to the same values for
command-line tools, and use `NO_PROXY` / `no_proxy` for local services such as
`localhost,127.0.0.1,::1,backend,frontend,db`. Recreate the backend after changing
its environment; a container restart alone does not reload `.env`.

The proxy endpoint must be reachable from the container. A proxy on a private
network is supported when explicitly configured, while private origin addresses
and redirects remain blocked by the HTTP client. Origin DNS answers are checked
locally; the trusted proxy must also enforce its own destination policy. The
frontend and database do not need provider proxy settings.

### Database pool

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_DB_MAX_CONNS` | `24` | Maximum pooled server connections. The default covers 16 download workers plus the API; lower it only together with the worker count. |
| `MUSICDL_DB_MIN_CONNS` | `2` | Minimum idle connections kept open. |
| `MUSICDL_DB_MAX_CONN_LIFETIME` | `30m` | Maximum lifetime of a pooled connection. |
| `MUSICDL_DB_MAX_CONN_IDLE_TIME` | `5m` | Idle timeout before a connection is closed. |
| `MUSICDL_DB_CONNECT_TIMEOUT` | `10s` | Timeout for a single connection attempt. |
| `MUSICDL_DB_STARTUP_TIMEOUT` | `90s` | Total budget spent waiting for PostgreSQL during startup. |
| `MUSICDL_DB_STARTUP_BACKOFF` | `1s` | First retry delay while waiting for PostgreSQL (doubles, capped at 5s). |

---

## Storage & Reliability

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_STAGING_DIR` | *(empty → internal default)* | Persistent scratch directory for in-progress downloads. In the container this lives under `/data`. |
| `MUSICDL_STORAGE_GUARD_ID` | *(empty)* | Expected content of `.ytmdl-storage-id` at the library root. Empty disables the Storage Identity Guard. See [Storage](/storage/). |
| `MUSICDL_COVER_CACHE_DIR` | `/data/cache/covers` | Where small versions of the covers are kept. They are made when a cover is first shown, about 60 KiB per album with all three sizes (1.7 GiB for 30,000 albums). The directory can be emptied at any time and needs no backup. |
| `MUSICDL_LIBRARY_MIN_FREE_BYTES` | `0` *(disabled)* | Minimum free bytes on the library filesystem before downloads pause. `0` disables the check. |
| `MUSICDL_STAGING_MIN_FREE_BYTES` | `0` *(disabled)* | Minimum free bytes in the staging directory. `0` disables the check. |
| `MUSICDL_STAGING_MAX_BYTES` | `0` *(unbounded)* | Soft cap on total staging usage. |
| `MUSICDL_ALLOW_OFFLINE_STAGING` | `false` | Allow `yt-dlp` to keep staging locally while the library mount is offline. |

> [!NOTE]
> The `5 GiB` / `2 GiB` free-space reserves mentioned in earlier documentation
> were not backend defaults — they are only active if you set the variables
> above. Choosing an explicit reserve (for example `5368709120` = 5 GiB) is
> recommended for network storage.

---

## Downloads & Matching

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_CONCURRENT_DOWNLOADS` | `2` | Download workers the server starts with (1–16), until a worker count is saved in **Settings → Downloads**. See [Download workers](#download-workers). |
| `MUSICDL_MAX_WAITING_JOBS_PER_USER` | `50` | How many waiting jobs (every unfinished job no worker is processing a track of right now, and every paused unfinished job) one plain user may have, 0–1000; `0` = no limit. Administrators are exempt; an artist download counts as one job. Applies until a value is saved as *Wartende Aufträge pro Benutzer* in **Settings → Downloads**. See [Limit of waiting jobs per user](/features/downloads#limit-of-waiting-jobs-per-user). |
| `MUSICDL_MAX_ATTEMPTS` | `5` | Maximum attempts for a job item across protected and unprotected retries. |
| `YTDM_MAX_RETRIES` | `2` | Ordinary retry budget for transient errors (range 0–10). |
| `YTDM_RETRY_BACKOFF` | `15s` | Base backoff between ordinary retries. |
| `YTDM_TRACK_TIMEOUT` | `30m` | Hard timeout for a single track's acquisition, including time spent waiting for a media session. A track that reaches it is retried as `TRACK_TIMEOUT` within `MUSICDL_MAX_ATTEMPTS`; it never pauses a provider. |
| `YTDM_MATCH_MIN_SCORE` | `70` | Minimum match confidence (0–100) for a candidate to be accepted. Dynamic. |
| `YTDM_MATCH_CANDIDATE_LIMIT` | `10` | Maximum candidates evaluated per track (1–50). |
| `YTDM_MATCH_DURATION_TOLERANCE_MS` | `4000` | Allowed duration difference between metadata and audio candidate. |

### Download workers

A worker takes one track from matching through download, tagging and lyrics to
the library. **Settings → Downloads → Parallele Verarbeitung** offers two
modes (`PUT /api/v1/settings`):

- **Automatisch nach Kapazität** (`auto_workers: true`): one worker for every download the
  usable YouTube sessions can serve at once — a healthy session adds
  `MUSICDL_SESSION_MAX_LEASES` (default 1), a session that may only be probed
  adds one, a session in cooldown or without valid sign-in adds none. At least
  2 and at most 16 workers run. Every further account therefore makes the
  queue faster. Without any configured session the fixed count applies.
- **A fixed count** from 1 to 16 (`auto_workers: false`, `max_workers`).
  Workers beyond the usable sessions wait for a free one.

`GET /api/v1/settings` reports the running count as `effective_workers`. A
server that never saved a mode starts in **Automatisch nach Kapazität**, unless an
administrator had saved fewer than four workers before v1.14.0; that choice
stays a fixed count.

### Combined-stream audio fallback (v0.27.3+)

Off by default, for every existing and every new installation. It is meant to
be switched on deliberately for a controlled comparison first — see
[Audio format classification](/diagnostics/audio-format-classification).

| Variable | Default | Description |
| :--- | :--- | :--- |
| `YTDM_COMBINED_AUDIO_FALLBACK` | `false` | Allow acquiring a track from a combined audio/video stream when the item offers no audio-only stream. The audio is copied out without re-encoding; the video never reaches the library. Requires a restart. |
| `YTDM_COMBINED_FALLBACK_MAX_BYTES` | `134217728` (128 MiB) | Hard limit on what one combined transfer may move. An announced size above it is refused before the transfer, a running transfer is stopped once its progress passes it, and the arrived file is measured afterwards. A stop ends the item as `TRANSFER_BUDGET_EXCEEDED` without a retry. |
| `YTDM_COMBINED_FALLBACK_TIMEOUT` | `10m` | Hard limit on how long one combined transfer may run, because it occupies the media session for its whole duration. It starts once the session's execution slot is granted; waiting for a busy session does not count. A stop ends the item as `TRANSFER_BUDGET_EXCEEDED` without a retry. |

What the switch does **not** change: an audio-only stream always wins when one
exists; matching, verification and duration tolerance are untouched; nothing is
re-encoded; preview, DRM-protected and insufficiently described formats stay
rejected; the absence of an audio-only stream never puts a provider family
on hold; and with the switch off, an item without an audio-only stream ends
exactly as before (`TRACK_NOT_FOUND`, no retry). A budget stop never pauses a
provider family either.

---

### Library output

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_LIBRARY_WRITE_COVER_FILE` | `true` | Write an external `cover.jpg` next to each release. |
| `MUSICDL_LIBRARY_EMBED_COVER` | `true` | Embed album artwork into the audio file. |
| `MUSICDL_LIBRARY_LYRICS_ENABLED` | `true` | Resolve lyrics during download. Dynamic. |
| `MUSICDL_LIBRARY_LYRICS_WRITE_SIDECAR` | `true` | Write `.lrc` / `.txt` sidecar files. Dynamic. |
| `MUSICDL_LIBRARY_AUTO_RENAME` | `true` | After an update that changes the [file naming scheme](/features/library#file-names), move existing files to their new names automatically, in the background. Set `false` to keep the old names until you choose the moment (media servers such as Plex track files by path); set it back and restart to run the move. Read at startup. |
| `MUSICDL_LIBRARY_IDENTITY_MIGRATION` | `true` | After an update that changes how the backend recognises a track it already owns (its identity key), carry the keys of stored tracks over to the new form in the background, about 15 seconds after start. Only the key and its scheme number change; no file and no other data is touched. Set `false` to keep the stored keys; tracks are still found by their older keys. State at `GET /api/v1/library/identity-migration`. Read at startup. |

---

## Tools

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_YTDLP` | `yt-dlp` | Path to the `yt-dlp` binary. |
| `MUSICDL_FFMPEG` | `ffmpeg` | Path to the `ffmpeg` binary. |
| `MUSICDL_FFPROBE` | `ffprobe` | Path to the `ffprobe` binary. |
| `MUSICDL_COOKIE_FILE` / `YTDM_COOKIEFILE` | *(empty)* | Optional Netscape `cookies.txt` for legacy external YouTube auth (e.g. `/data/cookies.txt`). Managed Media Sessions are the preferred mechanism — see [Providers](/features/providers). |
| `MUSICDL_YTDLP_PLAYER_CLIENTS` | *(yt-dlp default)* | Comma-separated `yt-dlp` player-client list. |
| `YTDM_TOOL_TIMEOUT` | `5m` | Timeout for a single tool invocation. |

---

## Metadata & Media Providers

| Variable | Default | Description |
| :--- | :--- | :--- |
| `YTDM_DEFAULT_METADATA_PROVIDER` | `deezer` | Preferred metadata provider. |
| `YTDM_DEFAULT_MEDIA_PROVIDER` | `ytmusic` | Preferred media acquisition provider. |
| `YTDM_SPOTIFY_CLIENT_ID` | *(empty)* | Spotify Developer Client ID. Spotify auto-disables itself if either credential is missing. |
| `YTDM_SPOTIFY_CLIENT_SECRET` | *(empty)* | Spotify Developer Client Secret. |
| `YTDM_SPOTIFY_MARKET` | `DE` | Spotify catalogue market. |
| `MUSICDL_DEEZER_REQUESTS_PER_SECOND` | `8` | Deezer sustained request ceiling (Deezer's own limit is ~10/s). |
| `MUSICDL_DEEZER_BURST` | `5` | Deezer token-bucket burst. |
| `MUSICDL_DEEZER_MAX_RETRIES` | `3` | Deezer retry attempts. |
| `MUSICDL_DEEZER_RETRY_BACKOFF` | `500ms` | Deezer initial retry backoff. |
| `MUSICDL_DEEZER_MAX_RETRY_BACKOFF` | `8s` | Deezer maximum retry backoff. |
| `MUSICDL_YTMUSIC_REQUESTS_PER_SECOND` | `1.0` | YouTube Music metadata request ceiling. |
| `MUSICDL_YTMUSIC_BURST` | `1` | YouTube Music burst. |
| `MUSICDL_YOUTUBE_REQUESTS_PER_SECOND` | *(provider default)* | YouTube family request ceiling. |
| `MUSICDL_YOUTUBE_BURST` | *(provider default)* | YouTube family burst. |
| `MUSICDL_SOUNDCLOUD_ENABLED` | `true` | Enable SoundCloud as an independent media provider. |
| `MUSICDL_SOUNDCLOUD_REQUESTS_PER_SECOND` | `1.0` | SoundCloud request ceiling. |
| `MUSICDL_SOUNDCLOUD_BURST` | `3` | SoundCloud burst. |

### Lyrics — Genius fallback

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_GENIUS_ENABLED` | `false` | Enable the optional Genius plain-text lyrics fallback. Dynamic (Settings). |
| `MUSICDL_GENIUS_ACCESS_TOKEN` | *(empty)* | Genius API client token. If set, the authenticated Genius Search API is used; otherwise a best-effort public search is attempted. |

> [!NOTE]
> The canonical names are `MUSICDL_GENIUS_ENABLED` / `MUSICDL_GENIUS_ACCESS_TOKEN`
> (plus `YTDM_*` aliases and a bare `GENIUS_ACCESS_TOKEN`). Older notes that used
> `MUSICDL_PROVIDERS_GENIUS_*` were incorrect and are ignored by the parser.

---

## Managed Media Sessions

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_COOKIE_DIR` / `YTDM_COOKIE_DIR` | `/data/cookies` *(container)* | Directory where uploaded session cookie files are stored (writable by UID 10001; defaults to `./data/cookies` for non-container runs). |
| `MUSICDL_SESSION_MAX_LEASES` | `1` | Concurrent `yt-dlp` processes allowed per managed session. |
| `MUSICDL_SESSION_REQUESTS_PER_SECOND` | `0.5` | Per-session process-start rate. |
| `MUSICDL_SESSION_BURST` | `1` | Per-session burst. |
| `MUSICDL_GLOBAL_REQUESTS_PER_SECOND` | `2.0` | Family-wide process-start ceiling. |
| `MUSICDL_GLOBAL_BURST` | `4` | Family-wide burst. |

---

## Subscriptions

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_SUBSCRIPTIONS_ENABLED` | `true` | Master switch for periodic subscription sync (endpoints and manual "check now" stay available when `false`). |
| `MUSICDL_SUBSCRIPTION_SYNC_INTERVAL` | `24h` | Target interval between discography checks per artist. |
| `MUSICDL_SUBSCRIPTION_CHECK_INTERVAL` | `15m` | How finely the scheduler observes the sync interval. |
| `MUSICDL_SUBSCRIPTION_RETRY_INTERVAL` | `1h` | Delay before retrying a failed sync. |
| `MUSICDL_SUBSCRIPTION_SYNC_TIMEOUT` | `30m` | Execution budget for one artist's catalogue walk. |
| `MUSICDL_SUBSCRIPTION_BATCH_SIZE` | `25` | Releases evaluated per batch. |

---

## Update Checks (v0.15+)

| Variable | Default | Description |
| :--- | :--- | :--- |
| `MUSICDL_UPDATE_CHECKS_ENABLED` | `true` | Enable periodic background checks for new stable GitHub releases. |
| `MUSICDL_UPDATE_REPOSITORY` | `Der-Felix/ytmdl` | `owner/repo` queried for release metadata. |
| `MUSICDL_UPDATE_CHECK_INTERVAL` | `1h` | Cache TTL / minimum interval between checks (floored at `5m`). |

> [!NOTE]
> `MUSICDL_UPDATE_CHECKS_ENABLED=false` disables all outbound HTTP requests to
> the GitHub Releases API. No telemetry is sent in either case.

---

## Logging

| Variable | Default | Description |
| :--- | :--- | :--- |
| `YTDM_LOG_LEVEL` | `info` | `debug`, `info`, `warn`, or `error`. |
| `YTDM_LOG_FORMAT` | `json` | `json` (structured, default) or `text` (human-readable). |

The backend never logs credentials or the database password; the connection URL
is always redacted before it reaches a log line.
