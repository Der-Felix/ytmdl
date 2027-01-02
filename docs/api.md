# YTMDL REST API Reference

All API endpoints are served under `/api/v1`. Successful responses return JSON payloads wrapped in `{"data": ...}`. Error responses return JSON error envelopes formatted as `{"error": {"code": "...", "message": "...", "request_id": "..."}}`.

State-changing requests (`POST`, `PUT`, `PATCH`, `DELETE`) require a valid CSRF token passed via the `X-CSRF-Token` header and the `ytmdl_csrf` cookie.

A signed-out client gets its `ytmdl_csrf` cookie only from `GET /api/v1/auth/status`; fetch it before the first state-changing request (sign-in, setup, device start). No other endpoint issues a token to a signed-out client, so parallel first requests cannot hand a client competing tokens. Sign-in (`/auth/login`, `/auth/setup`, an authorized `/auth/device/poll`) sets the cookie to a token bound to the new session, and any later response for a session that has no cookie sets that same token. An existing cookie is otherwise never replaced.

---

## Authentication & Sessions

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/auth/status` | Public | Check if the system has completed first-run setup. |
| `POST` | `/api/v1/auth/setup` | Public | Create the initial administrator account on first run; needs the setup token from the server log. |
| `POST` | `/api/v1/auth/login` | Public | Authenticate user credentials and issue session cookie. |
| `GET` | `/api/v1/auth/me` | User | Get current authenticated user details and role. |
| `POST` | `/api/v1/auth/logout` | User | Terminate current session and invalidate cookie. |
| `POST` | `/api/v1/auth/device` | Public | Request a short-lived device sign-in code. |
| `POST` | `/api/v1/auth/device/poll` | Public | Poll the opaque secret; exchange an approved code for a session cookie. |
| `POST` | `/api/v1/auth/device/preview` | User | Inspect the requesting device without approving it. |
| `POST` | `/api/v1/auth/device/confirm` | User | Explicitly approve a device using the short code. |
| `POST` | `/api/v1/auth/device/deny` | User | Remove a pending device sign-in the user did not start. |

`POST /api/v1/auth/setup` takes `username`, an optional `display_name`, `password`
and `setup_token`. While no account exists, the server writes a new setup token
to its log at every start (`setup_token` attribute, 40 hex characters, at every
log level); only a hash stays in memory, and no API returns it. A missing or
wrong token is refused with `403 SETUP_TOKEN_INVALID` before any password is
hashed. A server process that holds no token (the database was emptied while it
ran) answers `503 SETUP_TOKEN_UNAVAILABLE`; a restart creates one. Once an
account exists the answer is `409 SETUP_COMPLETED`. Attempts, wrong tokens
included, are limited per address (`429 RATE_LIMITED`).

Device routes also require CSRF. The preview answers `device_name`, `expires_at`,
`requested_at` and `source_address`. At most five sign-ins per address or IPv6 /64, 16 per
IPv6 /48 and 128 in total may be pending; a refused start gets 429 with `Retry-After`. See
[device-code sign-in](features/device-sign-in.md) for limits, expiry, polling
intervals, confirmation, denial and revocation.

Native Apple clients reuse cookie authentication and CSRF. Device pairing adds
`POST /api/v1/auth/device` (start), `POST /api/v1/auth/device/poll` (exchange),
and authenticated `POST /api/v1/auth/device/preview`,
`POST /api/v1/auth/device/confirm` and `POST /api/v1/auth/device/deny`. Every POST requires the normal CSRF cookie
and header, including pre-auth start/poll. Codes expire after five minutes;
poll no faster than the returned interval and back off on `slow_down`.
See the [Apple client security design](https://github.com/Der-Felix/ytmdl/blob/dev/apple/SECURITY-DESIGN.md)
for the one-time exchange, limits and account permissions.


---

## User & Profile Management

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/profile` | User | Retrieve current user profile. |
| `PATCH` | `/api/v1/profile` | User | Update username or display preferences. |
| `POST` | `/api/v1/profile/password` | User | Change current user password. |
| `GET` | `/api/v1/profile/sessions` | User | List all active sessions for current user. |
| `DELETE` | `/api/v1/profile/sessions/{id}` | User | Revoke a specific active session. |
| `POST` | `/api/v1/profile/sessions/revoke-others` | User | Revoke all sessions except the current one. |
| `GET` | `/api/v1/users` | Admin | List all registered user accounts. |
| `POST` | `/api/v1/users` | Admin | Create a new user account. |
| `GET` | `/api/v1/users/{id}` | Admin | Get specific user account details. |
| `PATCH` | `/api/v1/users/{id}` | Admin | Update user details or role. |
| `POST` | `/api/v1/users/{id}/reset-password` | Admin | Reset a user's password. |
| `DELETE` | `/api/v1/users/{id}` | Admin | Delete a user account (last admin protected). |

---

## Discovery & Downloads

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/providers` | User | List configured metadata and media providers and health. |
| `GET` | `/api/v1/search/artists?q=` | User | Search artists across configured providers. |
| `GET` | `/api/v1/resolve?url=` | User | Resolve external URL (YouTube/Spotify/Deezer) to entity. |
| `GET` | `/api/v1/artists/{id}` | User | Retrieve artist metadata. |
| `GET` | `/api/v1/artists/{id}/discography` | User | Fetch artist discography, filterable by release type. |
| `GET` | `/api/v1/releases/{id}` | User | Retrieve release details and track list. |
| `POST` | `/api/v1/downloads/artist` | User | Enqueue download job for an artist discography. |
| `POST` | `/api/v1/downloads/release` | User | Enqueue download job for a release. |
| `POST` | `/api/v1/downloads/track` | User | Enqueue download job for a single track. |

A job queued through these endpoints, or through
`POST /api/v1/library/tracks/{id}/redownload`, belongs to the signed-in account;
the body cannot name another creator. A plain user may have at most
`max_waiting_jobs_per_user` jobs waiting (every unfinished job no worker is processing a track of right now, and every paused unfinished job; default 50, `0` = no limit, see [Settings](#system--settings)). An artist
download counts as one job, whatever it expands to; administrators are exempt.
At the limit the request is refused with `409 JOB_LIMIT_REACHED` and a German
message that names the limit; nothing is queued. Resuming and retrying existing
jobs is never refused by the limit.

---

## Subscriptions

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/subscriptions` | User | List all artist subscriptions and latest sync status. At most 500 per request; page with `limit` and `offset`. |
| `POST` | `/api/v1/subscriptions` | Admin | Subscribe to an artist. |
| `GET` | `/api/v1/subscriptions/{id}` | User | Get subscription details and sync report. |
| `PATCH` | `/api/v1/subscriptions/{id}` | Admin | Update subscription filters, auto-download, priority, or `include_appearances` (`true`/`false`, or `null` to follow the server-wide setting). |
| `DELETE` | `/api/v1/subscriptions/{id}` | Admin | Remove artist subscription. |
| `POST` | `/api/v1/subscriptions/{id}/sync` | Admin | Trigger immediate discography check (returns `202 Accepted`). |
| `GET` | `/api/v1/subscriptions/export` | User | Export subscriptions as JSON. |
| `POST` | `/api/v1/subscriptions/import/preview` | Admin | Preview subscription import file. |
| `POST` | `/api/v1/subscriptions/import/apply` | Admin | Apply subscription import. |
| `POST` | `/api/v1/subscriptions/match` | Admin | Look up up to 50 artist names (`{"provider": "deezer", "names": [...]}`) and say for each which artist it most likely means and whether it is subscribed. Subscribes nothing. |

---

## Queue & Job Execution

Every account reads every job. Since schema 26 each job in a list, detail,
change or enqueue answer carries `can_manage` (the caller may change the job)
and `own` (the caller created it). Administrators also get `created_by_name`,
the creator's display name; it is absent for jobs without an owner and never
sent to plain users. The creator's account id is never sent. The live events of
`GET /api/v1/events` carry none of these fields; a client keeps the flags it
read over REST when it applies an event.

"Owner" in the table means the job's creator or an administrator. Jobs without
an owner (subscription jobs, the copies backfill, jobs from before schema 26,
jobs of deleted accounts) are for administrators only. Anybody else gets
`403 FORBIDDEN`; an unknown job id stays `404 JOB_NOT_FOUND`. A server before
schema 26 omits the flags and lets every user change every job.

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/jobs` | User | List jobs with status, priority, and progress. Supports `view=all\|active\|queued\|paused\|done\|failed` together with `status`, `type`, `priority`, `limit` and `offset`. Group filters apply before pagination; `meta.total` counts matching jobs. Paused overlaps queued/active; done includes completed/cancelled. Unknown groups return `INVALID_REQUEST`. |
| `GET` | `/api/v1/jobs/summary` | User | Global queue counters (active, queued, paused, done, failed) used by the Downloads tab badges, the estimate, and `provider_pauses` (provider, `reason_code`, `phase` `paused`/`probe_ready`/`probing`, German `message`, `resumes_at`, `level`) plus `blocked_failed_items`. During a provider pause `eta_confidence` is `provider_paused` and `eta_text` names it ("YouTube pausiert bis 14:32"). `message` and `eta_text` carry times in the server's display zone (the download schedule's zone, otherwise the server's, UTC in the container); clients that show local time compose the sentence from `reason_code`, `phase` and `resumes_at` (RFC 3339) as the web app does. `reason_code` `EXTRACTION_FAILING` marks a pause the extraction circuit breaker started. |
| `POST` | `/api/v1/jobs/provider-pause/probe` | Admin | End a running provider pause now and let a single probe item through. Returns `pause_ended` and the new summary. Session cooldowns are left to the session pool. |
| `POST` | `/api/v1/jobs/retry-blocked` | Admin | Requeue, across all jobs, every failed item whose error is a provider block (`SESSION_BOT_CHALLENGE`, `SESSION_AUTH_FAILED`, `SESSION_RATE_LIMITED`, `SESSION_UNAVAILABLE`, `PROVIDER_RATE_LIMITED`) or a broken extraction (`TOOL_EXTRACTION_BROKEN`) with fresh attempts. Optional body fields: `"include_zero_score_matches": true` also requeues `MATCH_FAILED` items whose best score was 0.0; `"include_no_audio_formats": true` also requeues `TRACK_NOT_FOUND` items without a usable audio format (stored as *No usable audio format for candidate: …*, *Keine der N passenden Quellen bot eine nutzbare Tonspur.* or *Keine der N passenden Quellen konnte aufgelöst werden.*), never *No media candidates were found*. Returns `items` and `jobs`. Example: [Troubleshooting](troubleshooting.md#the-queue-says-youtube-liefert-keine-tonspuren). |
| `GET` | `/api/v1/jobs/{id}` | User | Inspect job items, attempts, and error details. An item skipped with `ALREADY_EXISTS` carries the `track_id` of the library track that already holds the recording, as a completed item carries the one it stored. |
| `PATCH` | `/api/v1/jobs/{id}` | Owner | Update job priority and/or paused state (`{"priority": "...", "paused": true}`). |
| `POST` | `/api/v1/jobs/{id}/pause` | Owner | Pause a specific job. |
| `POST` | `/api/v1/jobs/{id}/resume` | Owner | Resume a paused job. |
| `POST` | `/api/v1/jobs/{id}/retry-failed` | Owner | Retry all failed items in a job. |
| `POST` | `/api/v1/jobs/{id}/items/{item_id}/retry` | Owner | Retry a specific failed job item. |
| `DELETE` | `/api/v1/jobs/{id}` | Owner | Cancel an active or pending job. |
| `DELETE` | `/api/v1/jobs/history` | Admin | Clear completed and cancelled job history. |
| `GET` | `/api/v1/events` | User | Server-Sent Events (SSE) stream for real-time progress. |

---

## Playlists & Favorites

Playlists and favorites are strictly scoped to the authenticated user.

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/playlists` | User | List the current user's playlists. Add `?covers=1` for up to four distinct cover references per playlist in track order, including smart playlists. |
| `GET` | `/api/v1/playlists/{id}` | User | Get one playlist with its ordered tracks. |
| `POST` | `/api/v1/playlists` | User | Create a playlist. |
| `PATCH` | `/api/v1/playlists/{id}` | User | Rename a playlist. |
| `DELETE` | `/api/v1/playlists/{id}` | User | Delete a playlist. |
| `POST` | `/api/v1/playlists/{id}/tracks` | User | Add a track to a playlist. |
| `DELETE` | `/api/v1/playlists/{id}/tracks/{track_id}` | User | Remove a track (positions re-compact to `1..N`). |
| `PUT` | `/api/v1/playlists/{id}/tracks/reorder` | User | Reorder playlist tracks. |
| `GET` | `/api/v1/favorites` | User | List favorited tracks. |
| `GET` | `/api/v1/favorites/ids` | User | List favorited track IDs only. |
| `GET` | `/api/v1/favorites/{track_id}` | User | Check whether a track is favorited. |
| `PUT` | `/api/v1/favorites/{track_id}` | User | Mark a track as favorite. |
| `DELETE` | `/api/v1/favorites/{track_id}` | User | Remove a favorite. |
| `GET` | `/api/v1/history` | User | The current user's listening history (`sort=recent` or `frequent`). |
| `POST` | `/api/v1/history` | User | Record a play: `{track_id, event_id}`; idempotent per `event_id` (16–100 characters). |
| `POST` | `/api/v1/history/skips` | User | Record a skip (moved on before the track counted as a play): `{track_id, event_id}`; idempotent per `event_id`. |
| `DELETE` | `/api/v1/history` | User | Clear the current user's plays and skips. |
| `GET` | `/api/v1/history/stats` | User | Listening statistics for `period=week`, `month`, `year` or `all`: totals, top tracks, artists, releases and genres, activity per day or month. See [Listening API](features/listening.md). |
| `GET` | `/api/v1/library/mixes` | User | The current user's personal mixes (`id`, `kind`, `title`, `description`, `group`, `genre`, `artist_id`, `decade`, `daypart`, `track_count`, `cover_track_ids`, `cover_release_ids`, `cover_hashes`); stable for a calendar day; optional `tz` and `preview=1` for the first four mixes. Kinds and rules: [Listening API](features/listening.md). |
| `GET` | `/api/v1/library/mixes/{id}` | User | One mix with up to 50 `tracks`; `404 PLAYLIST_NOT_FOUND` when the mix is not offered today. |
| `GET` | `/api/v1/library/radio` | User | Local radio as a track list: `seed` (track), `artist`, `release` or `genre`, `nonce`, `limit` (1–500), `exclude`. |
| `GET` | `/api/v1/library/radio/station` | User | A titled radio station in batches (`limit` 1–100) with a no-repeat `cursor`. |
| `GET` | `/api/v1/listening-preferences` | User | The user's exclusions for mixes and radio (artist, genre, track). |
| `PUT` | `/api/v1/listening-preferences` | User | Add an exclusion: `{kind, target}`; idempotent. |
| `DELETE` | `/api/v1/listening-preferences/{id}` | User | Remove an exclusion; `404 PREFERENCE_NOT_FOUND` for an unknown or foreign id. |
| `DELETE` | `/api/v1/listening-preferences?kind=&target=` | User | Remove the exclusion of that target, if any. |

---

## Library & Streaming

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/library/stats` | User | Library storage, codec, and lyrics statistics. |
| `GET` | `/api/v1/library/search` | User | Search local catalog across artists, releases, and tracks, plus a `lyrics` group of tracks found by their stored lyrics with a snippet (`lyrics=false` skips it). `limit` (at most 50) is per group; `has_more` with `artists`, `releases` and `tracks` tells which groups have further hits (when `/health` lists `search.more`). Names match regardless of case, accents and typographic quotes: `beyonce` finds “Beyoncé”, `motorhead` finds “Motörhead”. Equal names come first, then names that begin with the text. |
| `GET` | `/api/v1/library/artists` | User | Local artists list. Filters: `q`, `genre`, `genre_missing=true`. See [Lists](#lists). |
| `GET` | `/api/v1/library/artists/{id}` | User | Local artist detail with size and the releases that have at least one track in the library. |
| `GET` | `/api/v1/library/releases` | User | Local releases list, see [Lists](#lists). Filters: `q`, `artist_id`, `release_type`, `year`, `genre`, `genre_missing=true`, and `in_library=true` for only releases with at least one track in the library (`track_count_in_library > 0`); without it, releases known only from a download attempt or a subscription are listed too. |
| `GET` | `/api/v1/library/releases/{id}` | User | Local release detail with track listing and multi-disc grouping. |
| `GET` | `/api/v1/library/tracks` | User | Local tracks list, see [Lists](#lists). Filters: `q`, `artist_id`, `release_id`, `year`, `genre`, `genre_missing=true`, `lyrics_state`, `favorite=true`. |
| `GET` | `/api/v1/library/changes` | User | The whole library, then only what changed, for clients that keep a copy. See [Keeping a copy](#keeping-a-copy). |
| `GET` | `/api/v1/library/index/{artists\|releases\|tracks}` | User | Length, letters and positions of a whole list. See [Lists](#lists). |
| `GET` | `/api/v1/library/tracks/{id}` | User | Technical audio inspector (bitrate, sample rate, channels, codec). |
| `GET`/`HEAD` | `/api/v1/library/tracks/{id}/stream` | User | Stream track audio (supports HTTP 206 Partial Content range requests). |
| `GET`/`HEAD` | `/api/v1/library/files/{id}/stream` | User | Stream audio file by file ID. |
| `GET`/`HEAD` | `/api/v1/library/{artists\|releases\|tracks}/{id}/artwork` | User | The cover in its original size. |
| `GET`/`HEAD` | `/api/v1/library/{artists\|releases}/{id}/cover/{size}` | User | Small version of a cover, `size` is `128`, `384` or `800` pixels. See [Covers](#covers). |
| `GET` | `/api/v1/library/tracks/{id}/lyrics` | User | Retrieve synchronized or plain lyrics for a track. |
| `POST` | `/api/v1/library/tracks/{id}/lyrics/refresh` | User | Re-query lyrics provider chain (LRCLIB -> YTM -> Genius). |
| `DELETE` | `/api/v1/library/tracks/{id}/lyrics` | User | Delete lyrics and remove sidecar file. |
| `GET` | `/api/v1/library/lyrics/backfill/preview` | User | Read-only scan of missing vs. eligible lyrics tracks. |
| `GET` | `/api/v1/library/lyrics/backfill` | User | Get status of running lyrics backfill job. |
| `POST` | `/api/v1/library/lyrics/backfill` | User | Start background lyrics backfill for missing tracks. |
| `POST` | `/api/v1/library/tracks/{id}/redownload` | User | Re-enqueue download for a missing track file. |
| `POST` | `/api/v1/library/tracks/{id}/retag` | User | Losslessly rewrite Vorbis comment tags from database. |
| `GET` | `/api/v1/library/compatibility` | User | Media server compatibility report. |
| `POST` | `/api/v1/library/reorganize` | User | Reorganize files into canonical directory layout. |
| `GET` | `/api/v1/library/scan` | User | Read-only reconciliation scan: physical files vs. database (`files` table), including legacy/orphan issues. |
| `POST` | `/api/v1/library/scan` | User | Start a background reconciliation scan. |
| `DELETE` | `/api/v1/library/scan/issues/{id}` | **Admin** | Resolve a specific orphan/legacy scan issue (may quarantine the unreferenced file). |

### Lists

| List | `sort` (the first is the default) | `limit` |
| :--- | :--- | :--- |
| artists | `name`, `recent`, `release_count` | 24, at most 120 |
| releases | `recent`, `title`, `artist`, `year` | 24, at most 120 |
| tracks | `recent`, `title`, `artist`, `album`, `year`, `duration`, `track_number`, with `q` also `relevance` | 50, at most 100 |

`order` is `asc` or `desc`. Without it, names and track numbers ascend, and dates,
years, durations and counts descend.

**By position** (when `/health` lists `library.windows`). Send `after`, empty for
the beginning:

```
GET /api/v1/library/tracks?sort=title&limit=100&after=
{"data": [ … ], "meta": {"count": 100, "limit": 100, "has_more": true, "next": "eyJz…"}}
GET /api/v1/library/tracks?sort=title&limit=100&after=eyJz…
```

- `next` is the position of the last row of the page. The next page costs the same
  wherever it is in the list, and rows that were added or removed before it neither
  repeat nor hide any. There is no `total`: nothing is counted.
- Positions are opaque and belong to one `sort` and `order`, with `relevance` also
  to one `q`; another one is `400 INVALID_REQUEST`. Start from the beginning then. They do not expire, and
  the row they name may be gone.
- `offset` (at most 999) leaves out rows behind the position. It serves to open the
  list at any row, together with the index.

**The index** of a list takes the same filters and sorting:

```
GET /api/v1/library/index/tracks?sort=title
{"data": {"total": 250000, "step": 1000, "positions": ["eyJz…", …],
          "letters": [{"letter": "#", "start": 0, "count": 1204}, {"letter": "A", "start": 1204, "count": 17011}, …]}}
```

`positions[i]` is the position of row `(i+1) * step`, counted from one. To open the
list at row *n* (counted from zero), take `after = positions[n / step - 1]` (empty
for the first thousand) and `offset = n % step`. `letters` has one entry for each
group of initials that exists, in the order of the list: `#` for digits and symbols,
`A` to `Z`, and `…` for everything else, such as other scripts. It is empty for lists not sorted by a name.

**By offset**, for older clients: without `after`, `limit` and `offset` work as
always and `meta.total` has the number of rows. Both the count and the distance cost
time, so pages far down a large list are slow.

#### Sort order

Names are sorted by a key that the server stores for every artist, release and
track, so every list and every client has the same order:

1. Case and accents do not matter: “Élan” is sorted as “elan”, “ß” as “ss”, “ø” as
   “o”. Scripts other than Latin stay as they are.
2. Punctuation at the beginning is left out: “(Remix)” is sorted as “Remix”.
3. One leading article is left out. For artists that is *the, der, die, das, le, la,
   les, el*; for titles and albums only *the*. A name that is nothing but an article
   keeps it.
4. Numbers are sorted by value: “Vol. 2” comes before “Vol. 10”.
5. Names of nothing but symbols come first, then digits, then A to Z, then other
   scripts in the order of their characters.

Lists by artist are then sorted by title, lists by album by artist, release, disc and
track number, and all of them finally by id, so that the order is the same every time.

### Keeping a copy

Available when `/health` lists `library.changes`. A client fetches the library once
and after that only what changed.

```
GET /api/v1/library/changes?limit=5000
GET /api/v1/library/changes?limit=5000&cursor=eyJz…
{"data": {
   "artists":  [{"id", "name", "sort_key", "genres", "cover_hash", "created_at"}],
   "releases": [{"id", "artist_id", "title", "album_artist", "release_type", "year",
                 "title_key", "artist_key", "cover_hash", "created_at"}],
   "tracks":   [{"id", "release_id", "artist_id", "title", "artists", "album", "album_artist",
                 "disc_number", "track_number", "duration_ms", "year", "lyrics_state", "codec",
                 "size_bytes", "title_key", "album_key", "artist_key", "created_at"}],
   "deleted":  {"artists": ["id"], "releases": ["id"], "tracks": ["id"]}},
 "meta": {"cursor": "eyJz…", "has_more": true, "full": true}}
```

**How to use it**

1. Begin without `cursor` and with an empty copy. The library arrives in pages of
   `limit` rows (2,000 by default, at most 5,000): artists, then releases, then
   tracks. `full` is `true` for these pages.
2. Apply each page in one step: store every row under its `id`, replacing what is
   there, remove the ids in `deleted`, and save `cursor` with it. Removing an unknown
   id is not an error. Always use the latest `cursor`, also when a page was empty.
3. Repeat while `has_more` is `true`. The last pages (`full` is `false`) have what
   changed during the copy. Until `has_more` is `false`, a row may name an artist or
   a release that has not arrived yet.
4. Later, ask again with the saved cursor: at the start of the app, on returning to
   the foreground, or when the event stream reports a finished job.

A row is always complete and has the state of now; several changes of one track
arrive as one or more identical rows. An interrupted copy goes on with the saved
cursor.

**Rows**

- Empty values are left out: a missing `year`, `disc_number` or `track_number` is
  unknown, a track without `codec` has no file, and one without `release_id` belongs
  to no release.
- A track without `artists` has its `album_artist` as the only one. An empty list
  means that no artist is known.
- `album` and `album_artist` are those of the track, with corrections applied. They
  can differ from the title and artist of its release.
- The cover of a track is that of its release. `cover_hash` is missing until the
  server has made the cover once, see [Covers](#covers).
- Play counts, favorites and playlists belong to an account and are not part of this.

**Sorting like the server.** Compare the keys byte by byte as UTF-8, not with the
rules of a language, and compare the `id` last (see [Sort order](#sort-order)). A
list in descending order is exactly the reverse of the ascending one: every key
descends, the `id` too. Dates, years and durations descend by default in the server's
lists, everything else ascends.

| List | Order |
| :--- | :--- |
| artists by name | `sort_key`, `id` |
| releases by title / artist / year | `title_key`, `id` / `artist_key`, `title_key`, `id` / `year`, `title_key`, `id` |
| tracks by title / artist | `title_key`, `id` / `artist_key`, `title_key`, `id` |
| tracks by album | `album_key`, `artist_key`, `release_id`, `disc_number`, `track_number`, `id` |
| tracks by year / duration | `year`, `title_key`, `id` / `duration_ms`, `title_key`, `id` |
| tracks by track number | `disc_number`, `track_number`, `title_key`, `id` |

A missing number counts as 0, a missing key or id as empty. Dates are sorted by
`created_at`, then `id`. Artists by number of releases can only be sorted by the
server.

The letter of a key: `#` when its first character comes before `a`, `A` to `Z` for a
letter, `…` for everything behind `z`.

**Errors**

| Answer | Meaning | What to do |
| :--- | :--- | :--- |
| `410 SYNC_CURSOR_EXPIRED` | The cursor is older than 90 days, or the server's database was replaced by a backup that does not know it. | Fetch the library again without `cursor`. Keep showing the old copy until the new one is complete, then replace it. |
| `400 INVALID_REQUEST` | The cursor is malformed, or `limit` is. | With a valid `limit`: fetch the library again without `cursor`. |
| `401 UNAUTHENTICATED` | Signed out. | Sign in. The cursor stays valid. |

Any other failure leaves the cursor as it is: try again later. The answer is
compressed when the request has `Accept-Encoding: gzip`, which makes it about a fifth
as large. A library of 250,000 tracks is about 125 MB, 23 MB compressed, in 58 pages
of 5,000 rows.

### Covers

Available when `/health` lists `library.covers`.

`GET /api/v1/library/releases/{id}/cover/384?v={cover_hash}` answers with a JPEG
whose longer side has at most 384 pixels; smaller originals are not enlarged. The
sizes are 128 (rows), 384 (grids) and 800 (large views).

- Artists, releases and tracks in library answers carry `cover_hash`, 32
  hexadecimal characters that change with the image. The cover of a track is that
  of its release: use the track's `release_id`, so that an album loads one image.
- With the current hash in `v` the answer is `Cache-Control: private,
  max-age=31536000, immutable`: keep it and never ask again. A new cover has a new
  hash and so a new address.
- `cover_hash` is missing until the cover has been shown once and right after it was
  replaced. Ask without `v` then: the answer is the current image with `ETag` and
  `no-cache`. An outdated `v` is never an error: it gets this answer too, or the old
  image while the server still has it.
- `400` for another size or a malformed `v`, `404` when there is no cover.

`/artwork` remains for the original.

---

## Library Maintenance & Audits

Audit *reads* are available to any authenticated user; starting audits, cancelling
them, and every repair or delete action require an Administrator.

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/library/audits` | User | List historical library audit runs. |
| `GET` | `/api/v1/library/audits/current` | User | Get currently running audit status. |
| `GET` | `/api/v1/library/audits/{id}` | User | Get audit summary and finding counts. |
| `GET` | `/api/v1/library/audits/{id}/findings` | User | Paginated list of audit findings (missing files, orphan files, etc.). |
| `GET` | `/api/v1/library/naming-migration` | User | State of the automatic move to the current [file naming scheme](/features/library#moving-an-existing-library-to-the-current-names): counts, and every file left in place with the reason. |
| `GET` | `/api/v1/library/identity-migration` | User | State of the background carry-over of stored track identity keys to the current identity scheme: counts, and every track held at its older key with the reason (`collision`: another track already carries the new key; `not_derivable`: the stored key no longer follows from the stored title and artists). A held track is still found as before and is looked at again on every start. |
| `GET` | `/api/v1/library/complete-releases` | User | State of the backfill of incomplete releases: `state` (`idle`, `scanning`, `scanned`, `failed`, `cancelled`), progress, `setting_enabled` (the `complete_releases` setting) and the last scan result: releases a backfill would add copies to, how many copies and how many bytes they need, recordings the library does not hold (`unknown_tracks`), and releases whose lookup failed by error code. Kept in memory only; after a restart the state is `idle`. |
| `POST` | `/api/v1/library/complete-releases/scan` | Admin | Start the read-only background scan (one metadata lookup per stored release with a provider identity). `409 ALREADY_EXISTS` while one runs. |
| `DELETE` | `/api/v1/library/complete-releases/scan` | Admin | Cancel the running scan. |
| `POST` | `/api/v1/library/complete-releases/apply` | Admin | Queue one copies-only release job per release the last finished scan found incomplete. Copies-only jobs never download; they copy recordings the library already holds, whatever `complete_releases` says. Refused without a finished scan, while one runs, after the scan was applied, or when it is older than 24 hours. |
| `POST` | `/api/v1/library/audits` | Admin | Start new Quick or Deep library audit. |
| `POST` | `/api/v1/library/audits/{id}/cancel` | Admin | Cancel in-progress library audit. |
| `POST` | `/api/v1/library/repairs/preview` | Admin | Preview non-destructive audit repair actions. |
| `POST` | `/api/v1/library/repairs/apply` | Admin | Apply confirmed repair actions (quarantine orphans, reconcile paths). |
| `POST` | `/api/v1/library/releases/{id}/artwork/preview` | Admin | Preview artwork refresh for a release. |
| `POST` | `/api/v1/library/releases/{id}/artwork/refresh` | Admin | Refresh cover artwork for a release. |
| `POST` | `/api/v1/library/artwork/preview` | Admin | Preview bulk artwork repair for missing covers. |
| `POST` | `/api/v1/library/artwork/refresh` | Admin | Execute bulk artwork repair. |
| `DELETE` | `/api/v1/library/releases/{id}` | Admin | Delete release and tracks (preserves untracked files). |
| `DELETE` | `/api/v1/library/tracks/{id}` | Admin | Delete single track from library and database. |

---

## System & Settings

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/health` | Public / User | System health check (application, database, ffmpeg, yt-dlp). Without a session only `status` and `checks.database.ok`; with one also `version`, `uptime_seconds`, every check with its `detail`, and `features`, the optional capabilities such as `radio.station` or `history.stats` for clients to check. HTTP 200 for `ok` and `degraded`, 503 without a database, either way. `scope=essential` checks only the application and the database. A session cookie that is no longer valid gets `401 UNAUTHENTICATED` (with the database down: the signed-out answer with 503). Temporary exception, two-image layout only: a signed-out request with the User-Agent of `ytmdlctl` 1.14 or older (`ytmdlctl/<word>`) from a loopback, private (RFC 1918, `fc00::/7`) or link-local client address also gets `version`, and nothing else, because those releases verify an update and a rollback by it. Anyone in the private network can read the version this way, and behind a reverse proxy that `NGINX_TRUSTED_PROXIES` does not name, every visitor can. The exception will be removed in a later release. |
| `GET` | `/api/v1/settings` | User | Get effective server settings and provider statuses. |
| `PUT` | `/api/v1/settings` | Admin | Update dynamic server settings (workers: `max_workers` 1–16 and `auto_workers`, which lets the count follow the usable media sessions — the response's read-only `effective_workers` is the running count; `max_waiting_jobs_per_user` 0–1000, `0` = no limit, how many waiting jobs one plain user may have; lyrics toggles, match score, subscription defaults, `subscription_include_appearances`, `complete_releases`: place copies of recordings the library already holds on further releases of new downloads). |
| `GET` | `/api/v1/storage/status` | Admin | Inspect storage volume capacity, mount health, and identity guard. |
| `POST` | `/api/v1/storage/probe` | Admin | Re-probe storage accessibility and guard token. |
| `POST` | `/api/v1/storage/queue/pause` | Admin | Manually pause queue processing for storage maintenance. |
| `POST` | `/api/v1/storage/queue/resume` | Admin | Resume queue processing after storage maintenance. |
| `GET` | `/api/v1/system/update` | Admin | Get current or cached GitHub release update status. |
| `POST` | `/api/v1/system/update/check` | Admin | Force a fresh update check against the official release repository (CSRF required). |

---

## Managed Media Sessions (Admin Only)

Manage authenticated YouTube sessions used for media acquisition. The same
handlers are mounted under both `/api/v1/media-sessions` and
`/api/v1/admin/media-sessions`. See [Providers → Managed Media Sessions](/features/providers).

| Method | Endpoint | Access | Purpose |
| :--- | :--- | :--- | :--- |
| `GET` | `/api/v1/media-sessions` | Admin | List managed sessions and their health status. |
| `GET` | `/api/v1/media-sessions/{id}` | Admin | Get one session's detail and cooldown state. |
| `POST` | `/api/v1/media-sessions` | Admin | Create a named session entry (`name`, optional `account`, `enabled`). |
| `POST` | `/api/v1/media-sessions/{id}/cookies` | Admin | Upload / replace the session's Netscape `cookies.txt` (validated before the previous file is overwritten). Multipart may carry an `account` field. |
| `POST` | `/api/v1/media-sessions/{id}/probe` | Admin | Run an on-demand health probe for the session. |
| `PATCH` | `/api/v1/media-sessions/{id}` | Admin | Change `name`, `account` and/or `enabled`. |
| `DELETE` | `/api/v1/media-sessions/{id}` | Admin | Remove a session. |

### Session account label

Every session carries `account` (string, `""` when unset; since schema 25):
a free-text label of the account the cookies belong to, usually its e-mail
address. The server never verifies it and never contacts Google or YouTube to
find it out; it is only shown to administrators and is never logged.

- Values are trimmed; at most 254 characters, no control characters
  (otherwise `400 INVALID_REQUEST`).
- `POST /media-sessions` accepts `account` next to `name`.
- `PATCH /media-sessions/{id}` accepts `{"name"?, "account"?, "enabled"?}`.
  A missing field stays unchanged, `"account": ""` clears the label, and an
  empty `name` is refused like on create.
- `POST /media-sessions/{id}/cookies` (multipart) accepts an optional form
  field `account`. A present field is the administrator's choice and wins
  over the file: a value sets the label, an empty value clears it. Without
  the field (and always for a raw `text/plain` body) the
  label is taken from a comment line `# YTMDL-Account: someone@example.com`
  in the file's leading comment block (key case-insensitive; an invalid value
  there is ignored). Without either the label stays as it was. The label is
  only stored once the cookies were accepted.
- A server before schema 25 omits `account`; clients treat a missing field as
  empty.

### Update Status Schema

Endpoints under `/api/v1/system/update` require Administrator privileges. `POST /api/v1/system/update/check` requires a valid `X-CSRF-Token` header.

**Response Structure (`{"data": ...}`):**
```json
{
  "current_version": "0.25.2",
  "latest_version": "0.26.0",
  "state": "update_available",
  "release_name": "YTMDL v0.26.0",
  "published_at": "2026-09-08T12:00:00Z",
  "release_url": "https://github.com/Der-Felix/ytmdl/releases/tag/v0.26.0",
  "release_notes": "...",
  "checked_at": "2026-09-08T14:30:00Z",
  "cached": true
}
```

**Possible `state` Values:**
- `up_to_date`: The installed version is identical to or newer than the latest stable release.
- `update_available`: A newer stable release is available on GitHub.
- `no_public_release`: The repository has no published releases yet (HTTP 404 handled gracefully).
- `disabled`: Update checks are disabled (`MUSICDL_UPDATE_CHECKS_ENABLED=false`).
- `unavailable`: GitHub is unreachable, timed out, or rate-limited (403/429).
- `invalid_release`: The remote release tag cannot be parsed as valid SemVer, or is a draft/prerelease.
- `development_version`: The installed version is a local dev build (`"dev"`).
