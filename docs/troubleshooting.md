# Troubleshooting

Operational problems and how to diagnose them. For storage-specific issues see
[Storage Troubleshooting](/storage/troubleshooting); for update/rollback issues
see [Updates → Troubleshooting](/updates#troubleshooting).

Each entry follows **Symptom → Cause → Diagnose → Fix → Verify**.

---

## Startup & Containers

### Backend exits immediately with a database error

- **Symptom:** `ytmdl-backend` restarts in a loop; logs mention
  `MUSICDL_DATABASE_URL` or `MUSICDL_DATABASE is no longer supported`.
- **Cause:** Missing/incorrect `MUSICDL_DATABASE_URL`, or a removed SQLite
  variable (`MUSICDL_DATABASE`, `YTDM_DATABASE_PATH`) is still set.
- **Diagnose:** `podman compose -f compose.ghcr.yaml logs backend | head`.
  Check that the password in `MUSICDL_DATABASE_URL` matches `POSTGRES_PASSWORD`.
- **Fix:** Set a valid `postgres://ytmdl:<pw>@db:5432/ytmdl?sslmode=disable` and
  remove any SQLite variables from `.env`.
- **Verify:** `curl -fsS 'http://127.0.0.1:8080/api/v1/health?scope=essential'`
  returns HTTP 200. Without a session the answer names only the status and
  whether the database answers; the running version comes from
  `podman compose -f compose.ghcr.yaml exec -T backend /app/musicdl -version`.

### The setup page refuses the setup token

The first-administrator setup needs the token the backend writes to its log at
startup while no account exists.

- **`Das Setup-Token fehlt oder ist falsch`** (`SETUP_TOKEN_INVALID`): copy the
  token again from the log of the *current* start. A container that was restarted
  holds the tokens of earlier starts as well; only the last one is valid.
  `ytmdlctl setup-token` picks it for you. Too many wrong attempts lock the
  address for a few minutes (`RATE_LIMITED`).
- **`Für diesen Serverstart gibt es kein Setup-Token`** (`SETUP_TOKEN_UNAVAILABLE`):
  the server started with an account that has since disappeared, for example
  because the database was emptied. Restart the backend; it logs a new token.
- **`ytmdlctl setup-token` says the instance is already set up**: an account
  exists, so no token is issued. Sign in with that account.

### Frontend returns `502 Bad Gateway` after recreating the backend

- **Symptom:** UI unreachable through the frontend after
  `up -d --force-recreate backend`.
- **Cause:** Historically, an nginx literal upstream cached the old backend IP.
- **Status:** **Fixed.** The frontend resolves `backend` per request via a
  templated `resolver`. If you still see this, you are on an old frontend image —
  update, or `podman compose -f compose.ghcr.yaml restart frontend`.
- **Verify:** `podman exec ytmdl-frontend nslookup backend` resolves, and the UI
  loads.

### `preflight engine compatibility check failed: detected python 'podman-compose'`

- **Cause:** Podman is delegating `podman compose` to the legacy Python
  `podman-compose` (1.3.x or older), which lacks Compose v2 features YTMDL needs.
- **Fix:** Install a Compose v2 provider (Docker Compose plugin). Confirm with
  `podman compose version` reporting Docker Compose v2.
- **Verify:** `ytmdlctl status` completes without the preflight error.

### `ambiguous compose files found` / `ambiguous engine selection`

- **Cause:** More than one `compose.*.yaml` is present and `ytmdlctl` will not
  guess for a mutating command.
- **Fix:** `ytmdlctl status --file compose.ghcr.yaml --engine podman --save`.
- **Verify:** Subsequent `ytmdlctl` commands no longer prompt for a file.

---

## Downloads & Jobs

### A job sits at "Wartet auf Provider"

- **Symptom:** Job/item badge reads *Wartet auf Provider*; nothing seems to
  progress.
- **Cause:** The media provider or an authenticated session is in a temporary
  cooldown (`SESSION_UNAVAILABLE`) — a rate limit or a verification challenge.
- **Diagnose:** **Settings → Media Sources** shows the session state and
  `cooldown_until`. `bot_challenge` cooldowns are 24 h (first) or 72 h
  (repeated).
- **Fix:** Usually none — it resumes automatically. If the state is
  *Anmeldung erforderlich* (`auth_failed`), upload a fresh `cookies.txt`. Add
  another managed session to spread load.
- **Verify:** After the cooldown, the item moves to `downloading` on its own; a
  successful download clears the session's protection immediately.

### The queue says "YouTube verlangt eine Bot-Prüfung" or "YouTube pausiert bis …"

- **Symptom:** The *Auftragsübersicht* card on **Downloads** shows a yellow notice such as
  *YouTube verlangt eine Bot-Prüfung. Downloads pausieren bis 14:32, dann wird
  erneut geprüft.* and the estimate reads *YouTube pausiert bis 14:32*. The log
  has one `provider paused for all workers` line.
- **Cause:** YouTube refused requests for reasons that concern the whole server,
  not a track: a bot challenge (`SESSION_BOT_CHALLENGE`), a sign-in demand
  (`SESSION_AUTH_FAILED`) or a rate limit (`SESSION_RATE_LIMITED`,
  `PROVIDER_RATE_LIMITED`). The queue then pauses the provider for every worker
  instead of charging the block to the tracks:

  | Answer | Pause (consecutive blocks) | Attempt spent? |
  | :--- | :--- | :--- |
  | `SESSION_BOT_CHALLENGE` | 5 → 15 → 30 → 60 min (cap) | no |
  | `SESSION_AUTH_FAILED` | 5 → 15 → 30 → 60 min (cap) | yes (may be one track's own sign-in gate) |
  | `SESSION_RATE_LIMITED`, `PROVIDER_RATE_LIMITED` | 1 → 2 → 5 min (cap) | no |
  | `PROVIDER_UNAVAILABLE` (network, timeouts) | no pause beyond the existing 60 s cooldown | yes |

  While paused, no track of that provider is started and yt-dlp is not called
  for it; other providers keep downloading, and a manual job may still fall
  back to SoundCloud. When the pause ends, a single track is let through as a
  probe (*YTMDL prüft gerade an einem einzelnen Titel …*). If it downloads, the provider
  reopens for all workers and the escalation starts over; if it meets the block
  again, the next, longer pause follows (`provider pause escalated`). The tracks
  that met the block wait in `retry_wait` and keep their attempts.
- **Managed sessions:** if you have configured several sessions and only one of
  them is refused, that session goes into its own cooldown (24 h / 72 h for a bot
  challenge, see above) and the track is retried on another session without a
  provider pause. The provider pause starts only when no usable session is left,
  and it lasts at least as long as the session cooldowns: the probe waits for
  them, and the notice shows the later time.
- **Fix:** Usually none. An admin can press **Jetzt erneut prüfen** to end the
  pause early and send the probe now (`POST /api/v1/jobs/provider-pause/probe`);
  a probe that meets the block again pauses for the next step. A session in its
  own cooldown is checked on **Settings → Media Sources**.
- **Tracks that failed before this behaviour existed:** the card shows *N Tracks
  sind endgültig fehlgeschlagen, weil der Anbieter Anfragen gesperrt hat* with
  **Wieder einreihen** (admins). It puts every failed track with one of the codes
  above back into the queue with fresh attempts, across all jobs
  (`POST /api/v1/jobs/retry-blocked`). Nothing is requeued automatically.
  `MATCH_FAILED … (best score 0.0 …)` failures from the same time were usually the
  same block seen through the search; they cannot be told apart from a genuine
  mismatch reliably, so they are only requeued on request:
  `POST /api/v1/jobs/retry-blocked` with `{"include_zero_score_matches": true}`.
- **Verify:** After a successful probe the log shows `provider pause ended: the
  probe succeeded`, the notice disappears and the estimate returns.

### Every track fails with "Requested format is not available"

- **Cause:** With a logged-in media session, yt-dlp has to solve YouTube's player
  challenges. A yt-dlp older than 2026.11.23 can no longer do that on the current
  players; the log shows `n challenge solving failed` and `Only images are available
  for download`, and every track ends with "Requested format is not available".
  Images before v1.11.3 ship such a yt-dlp (the Alpine package 2026.10.21).
- **Diagnose:** `docker exec ytmdl-backend yt-dlp --version` (single image:
  `ytmdl-app`) must print `2026.11.23` or newer; `yt-dlp --verbose` in the same
  container lists `deno-…` under `JS runtimes` and `yt_dlp_ejs-…` under
  `Optional libraries`, and stops with "You must provide at least one URL" without
  contacting YouTube.
- **Fix:** Update to v1.11.3 or newer.

### The queue says "YouTube liefert keine Tonspuren"

- **Symptom:** The *Auftragsübersicht* card on **Downloads** shows *YouTube liefert keine
  Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen). Downloads pausieren bis
  14:32, dann wird erneut geprüft. Hilft meist ein Update des Servers.*; the
  estimate reads *Keine Tonspuren, pausiert bis 14:32*. The log has
  `extraction failing for consecutive tracks, pausing the provider`. A session
  test on **Settings → Media Sources** shows *Keine Tonspuren*.
- **Cause:** yt-dlp in the server reaches YouTube but cannot solve the player's
  JavaScript challenges, so no audio stream is left ("Requested format is not
  available"). This is a defect of the installed tool, not of the tracks or the
  session. The queue answers it like a block:

  | yt-dlp answer | Code | Queue | Attempt spent? |
  | :--- | :--- | :--- | :--- |
  | "Requested format is not available" with "n challenge solving failed", "Signature solving failed" (or older "nsig/Signature extraction failed") or "Only images are available" | `TOOL_EXTRACTION_BROKEN` | pauses the provider at once (`EXTRACTION_FAILING`) | no |
  | "Requested format is not available" alone (also with the routine SABR notice) | `TRACK_NOT_FOUND` | held 10 min; the 3rd such track in a row without a download in between pauses the provider | no |
  | the same track again after downloads succeeded in between | `TRACK_NOT_FOUND` | fails for good: the track has no audio | – |
  | probe after the pause ends the same way | `EXTRACTION_FAILING` | pauses again (5 → 15 → 30 → 60 min), no hand-over to the next track | no |

- **Fix:** Update the server to a release whose image carries a working yt-dlp (v1.11.3 or newer, see above)
  and challenge solver, then press **Jetzt erneut prüfen** (or wait for the probe).
- **Tracks lost before this behaviour existed (2026-11-27):** they failed as
  `TRACK_NOT_FOUND` and read like tracks without audio, so **Wieder einreihen**
  does not take them. Requeue them on request — as an admin, with the session
  cookie and the CSRF token (see [API](api.md)):

  ```bash
  BASE=http://127.0.0.1:8080/api/v1
  JAR=$(mktemp)
  # 1. CSRF cookie for the signed-out client, then sign in (sets the session cookie and a new CSRF cookie).
  curl -fsS -c "$JAR" -b "$JAR" "$BASE/auth/status" >/dev/null
  CSRF=$(awk '$6 == "ytmdl_csrf" {print $7}' "$JAR")
  curl -fsS -c "$JAR" -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
    -d '{"username":"admin","password":"…"}' "$BASE/auth/login" >/dev/null
  CSRF=$(awk '$6 == "ytmdl_csrf" {print $7}' "$JAR")
  # 2. Requeue blocked failures plus TRACK_NOT_FOUND without a usable audio format.
  curl -fsS -b "$JAR" -H "X-CSRF-Token: $CSRF" -H 'Content-Type: application/json' \
    -d '{"include_no_audio_formats": true}' "$BASE/jobs/retry-blocked"
  rm -f "$JAR"
  ```

  It answers `{"data":{"items":…,"jobs":…}}`. It selects `TRACK_NOT_FOUND` items
  stored as *No usable audio format for candidate: …*, *Keine der N passenden
  Quellen bot eine nutzbare Tonspur.* and *Keine der N passenden Quellen konnte
  aufgelöst werden.* The last wording also covers tracks whose candidates were
  DRM protected or failed for mixed reasons; those simply get one more try.
  Tracks for which no candidate was found at all are never selected. Run it only
  after the fix, or the requeued tracks wait for the pause again.
- **Verify:** `provider pause ended: the probe succeeded` in the log; the notice
  disappears and the requeued tracks download.

### Downloads never start, everything stays "In Warteschlange"

- **Cause:** The queue is globally paused (storage maintenance, or the Storage
  Guard tripped), or every download worker is blocked.
- **Diagnose:** **Settings → Storage** — is *Download-Warteschlange* showing
  *Pausiert*? Check `GET /api/v1/storage/status`.
- **Fix:** Resolve the storage condition, then *Warteschlange fortsetzen*.
- **Verify:** The paused banner clears and jobs advance.

### Job shows "Abgeschlossen" but some tracks are missing

- **Symptom:** Job status is *Abgeschlossen* with a non-zero failure count.
- **Cause:** Individual track failures do not fail the whole job by design.
- **Fix:** Open the job → *Fehlgeschlagene wiederholen*, or retry a single item.
  Check each failed item's error (not found, match score too low, provider
  cooldown).
- **Verify:** Re-run leaves 0 failed items, or the remaining ones have a clear
  terminal reason (e.g. track genuinely unavailable).

### Historical: jobs stuck forever in `downloading`, infinite retry loops

- **Status:** **Fixed** across v0.20.1–v0.26.0. Protected states
  (`BOT_CHALLENGE`, `RATE_LIMITED`, `SESSION_UNAVAILABLE`) now hold items in
  `retry_wait` without consuming retry budget; genuinely unusable configurations
  fail terminally instead of looping; crash recovery resets in-flight items to
  `pending`/`queued` on start. If you see a permanent `downloading` item, restart
  the backend once and report it.

### Tab badge counts look wrong

- **Status:** **Fixed** in v0.25.1 (badges reflect global DB totals, not the
  visible page) and refined in v0.27 (open-job badge counts active + queued and
  hides at zero).

---

## Subscriptions

### A subscription created a duplicate job

- **Status:** **Fixed** in v0.25.2 — deduplication now also considers paused
  non-terminal jobs (`HasNonTerminalJob`) and enqueue is serialised. Ensure both
  containers are current.

### Subscription sync times out on a huge discography

- **Cause:** The catalogue walk exceeded `MUSICDL_SUBSCRIPTION_SYNC_TIMEOUT`
  (default `30m`).
- **Fix:** Raise the timeout, or reduce `MUSICDL_SUBSCRIPTION_BATCH_SIZE`
  pressure. Admission is bounded to one concurrent walk on purpose.
- **Verify:** The next scheduled sync completes and the subscription's last sync
  report is green.

---

## Player

### No sound, or "format not supported"

- **Cause:** The browser cannot decode that container/codec (commonly Ogg/Opus in
  Safari).
- **Diagnose:** Open the same track in Chromium or Firefox.
- **Fix:** Use a supported browser for that file. YTMDL does not transcode on the
  fly. See [Player → Known Browser Limitations](/features/player).

### EQ / crossfade / visualizer do nothing on iPhone

- **Cause:** iOS Safari requires a user gesture to start audio and has Web Audio
  routing limitations.
- **Fix:** Tap play directly; expect reduced Web Audio behaviour on iOS. Basic
  playback still works.

### Playback stops when I navigate

- **Status:** **Fixed** in v0.25 / refined in v0.27 — the player context and
  audio state persist across in-app navigation and browser Back/Forward. If it
  still drops, you are on an old frontend image.

---

## Health & Diagnostics quick reference

```sh
# Container-level (never contacts external services)
curl -fsS 'http://127.0.0.1:8080/api/v1/health?scope=essential'

# Full local diagnostics (adds yt-dlp / ffmpeg / ffprobe checks). Without a
# session only the status and the database check; sign in (or open
# Einstellungen in the web app) for version, details and features.
curl -fsS 'http://127.0.0.1:8080/api/v1/health'

# Running version, without a session
podman compose -f compose.ghcr.yaml exec -T backend /app/musicdl -version

# Storage (admin session required)
curl -fsS 'http://127.0.0.1:8080/api/v1/storage/status'

# Logs
podman compose -f compose.ghcr.yaml logs -f backend
```

A missing tool makes `/api/v1/health` report `degraded` but still HTTP 200. Only
an unreachable database returns HTTP 503.
