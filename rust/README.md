# YTMDL 2.0.1

The Rust server has two launch modes. `ytmdl-server serve` owns the HTTP API,
scheduler, queue, media sessions and library. It runs without a Go process.
Launching without a subcommand starts the development bridge to Go. The
original server and React UI remain available for comparison. The v2 release uses the standalone server. Apple clients are outside this migration.

## Build and run locally

For Docker Compose, see the [isolated Rust stack](docker/README.md).

Run `./build-local.sh` here for the server, [CLI](cli/README.md) and
[WASM application](web/README.md). Use Rust stable, Python 3, PostgreSQL 18,
FFmpeg including ffprobe and yt-dlp. Install fpcalc for fingerprinting.
The build reads SQL files in the original backend tree and static artwork
and the offline service worker from the frontend. Neither compilation of Go
nor bundling the React application is required for these binaries.

Run the following from this directory with a fresh, **disposable** local
PostgreSQL database identified by `YTMDL_AUTH_DATABASE_URL`. Keep the working
directory private and empty. The setup page accepts the contents of the
private token file. Avoid recording the token in terminal output or logs.

```sh
: "${YTMDL_AUTH_DATABASE_URL:?set a disposable PostgreSQL DSN}"
export YTMDL_AUTH_DATABASE_URL
root="$PWD"
work=$(mktemp -d)
(
    umask 077
    cd "$work" || exit 1
    mkdir library staging
    python3 -c 'import secrets, pathlib; pathlib.Path("setup").write_text(secrets.token_hex(20))'
    export MUSICDL_LIBRARY="$PWD/library" MUSICDL_STAGING_DIR="$PWD/staging"
    export YTMDL_RUST_WEB_ROOT="$root/web/dist" YTMDL_RUST_MEDIA_COOKIES="$PWD/sessions"
    export YTMDL_SETUP_TOKEN_FILE="$PWD/setup" YTMDL_RUST_MIGRATE=1
    "$root/target/release/ytmdl-server" serve
)
```

Open http://127.0.0.1:8081. Save the private working directory path if you
intend to restart the test. Reuse its folders and omit the setup token and
migration flag after setup. An explicit `serve --config FILE` reads YAML.
Use `YTMDL_RUST_LISTEN` for the loopback address. Keep configuration, session
files, setup token, staging, library and static assets separate. Never run two
writers against the same database or library. Restart after a storage remount.
For duplicate reviews from Go, preserve the previous PostgreSQL time zone
with `YTMDL_CATALOG_TIME_ZONE`. Consult the offline import section before
moving any data. Cookies and operating system credentials are separate.

Run `tests/local.sh`, `tests/cli.sh` and `tests/web.sh` for the isolated
suites. Tests require the Go reference, PostgreSQL tools and the browser
dependencies described in the web guide. Optional tool integration checks
use `YTMDL_TEST_FFMPEG` and `YTMDL_TEST_YTDLP` with local fixtures.
Provider responses are simulated. The route inventory walks the reference
router and checks unauthenticated access to protected operations. This
checks routing and access control only. It cannot establish full behavior
parity or replace live provider, recovery, load and device testing.

## Development bridge

The following opt-in switches describe staged operation with a local Go
reference. The standalone command selects the native services itself.

Run from this directory with Rust stable, Python 3 and the locked dependencies.

```sh
cargo build --locked
python3 tests/entry.py
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

For a single local check, run `tests/local.sh`. This includes the commands above, the Rust contract tests, `tests/compare.sh` and the HTTP replay. The comparison runs a synthetic Go reference twice in a temporary module and checks the Rust error policy, JSON error responses and artist identity decisions against it.

For differential tests, put PostgreSQL 18 tools (including pg_config), Go and rust-anything 6.5.0 on PATH and run `tests/replay.sh` as a regular user. It builds both servers and starts a disposable, socket-only database. Three HTTP fixtures cover the public probe, initial setup status and the signed-out subscriptions response. Only volatile request IDs and CSRF values vary. No provider or device is required.

For manual development, use a throwaway Go instance bound to loopback. YTMDL_GO_UPSTREAM defaults to 127.0.0.1:8080 and YTMDL_RUST_LISTEN to 127.0.0.1:8081. Set YTMDL_PROBE_DATABASE_URL to the same local test database using a role with no application write privileges. The probe uses at most three connections and requests read-only transactions. Run `cargo run --locked`. This preview uses plain HTTP, replaces forwarding headers with the local peer, and does not support TLS termination, protocol upgrades or tunnels. Do not expose it through a public proxy. Stop it to return to direct Go access.

[Migration scope](MAP.md) · [Decisions](DECISIONS.md) · [Terminology](GLOSSARY.md)

## Native sessions

For isolated local tests set YTMDL_AUTH_DATABASE_URL to the same disposable PostgreSQL database as Go, with separate read/write access to the users and sessions tables. Keep the probe connection read only. Omitting the auth URL leaves account routing with Go. Use the same MUSICDL_COOKIE_SECURE setting in both processes. This preview does not accept a public proxy.

The native service handles status, login, logout, current user, profile updates, passwords and session management. It also handles account administration and device pairing. Pending pairing requests live in one process for five minutes. Restarting it or failing to issue a session requires a fresh pairing code. To enable native initial setup, point YTMDL_SETUP_TOKEN_FILE to a private file (mode 0600) containing 40 random hexadecimal characters. Without it Go owns setup. Remove the file after setup. Account creation returns the stored timestamps immediately, correcting Go’s initial year 0001 values. Login checks share a five-attempt IP budget across usernames. Rust explicitly sends Cache-Control no-store for account responses. The harness keeps the initial Go fixture intact and checks this additional header on the candidate. A separate lifecycle test disables the Rust fallback while checking interoperability with Go on a disposable account.

## Offline migration rehearsal

The binary embeds the existing Go SQL migrations at build time. Startup migration requires standalone mode and an explicit flag. The three offline commands require YTMDL_DB_SOCKET (absolute Unix socket directory, port 5432) and YTMDL_DB_NAME (local database name). Use a dedicated test cluster with PostgreSQL 18 tools available on PATH.

* `migrate-local` applies pending migrations in a transaction to an existing database. It refuses unknown or discontinuous migration history.
* `import-local < backup.dump` creates a **new** database, restores a trusted custom-format pg_dump using pg_restore in a single transaction, then migrates it. Existing targets are refused. Roles and grants must be provisioned separately. Never restore an untrusted dump. Keep a failed target offline for inspection.
* `copy-library-local` takes absolute YTMDL_LIBRARY_SOURCE and YTMDL_LIBRARY_TARGET paths. Stop writers and use a trusted source tree from the same snapshot as the dump. It checks inventory paths and recorded sizes, copies the entire tree including sidecars to a new directory and verifies each copy with SHA-256. Symlinks and special files are unsupported. A failed copy can leave a partial directory. The operation never deletes the source. Keep originals and staging data until recovery checks are complete.

The isolated test compares Go and Rust schemas, repeats the migration, checks rollback and restores synthetic accounts, files, playlist ordering, favorites, 1,000 subscriptions and a queued job with its item. It compares all public table rows. Production backups, in-progress worker recovery, filesystem metadata and role mapping remain unverified.

## Subscriptions

Set YTMDL_SCHEDULER_UPSTREAM to the trusted loopback address of the matching local Go server and enable native authentication on the same database. The application role needs SELECT, INSERT and UPDATE on artist_subscriptions. Rust reads at most 500 rows per page and queries the authenticated Go scheduler snapshot in parallel. Only the verified session is sent to that fixed endpoint. A missing or invalid snapshot fails the request. Omit the scheduler address to keep serving authenticated lists through Go. Both readers use the subscription ID to resolve ties between equal artist names and providers.

Rust also handles single reads, creation, updates, export, import preview and transactional import. Use the matching Go binary for scheduler state, registered metadata providers, defaults and the last result. Deletion uses the same listener switch as job controls to invalidate cached reports after commit. Matching uses Rust ranking and one database query for existing subscriptions. Synchronization remains in Go. Repeated creation preserves existing preferences. Import accepts up to 5,000 entries within 8 MiB, preserves known names when an input name is missing, and applies changes in one batch. Only the apply operation locks the table against concurrent writes. Importing enabled entries can make them eligible for the regular scheduler.

The differential check disables the general fallback and uses a separate scheduler connection. It compares default, filtered, oversized, empty and invalid pages and checks that two 500-row pages cover 1,000 subscriptions with repeated artist names exactly once. This checks the API, not browser rendering time.

## Collections

The native account service also serves playlists, smart rules and favorites. Grant the test role access to the relevant catalog, file, artwork, listening and collection tables. The disposable replay covers two users, playlist ownership, batch rollback, duplicate detection, reordering, smart rules, favorite idempotence and file selection by duration. No audio is played.

## Listening

History, skips, preferences, statistics, playback handoff, genres and artist top tracks use the native account pool. Rust emits UTC timestamps and groups daily and monthly activity in the requested named time zone. Differential tests compare instants across offsets. Queue tests use synthetic database records, including a repeated track, an unavailable item and a stale handoff ID. No player or device is started.

## Library pages

The local Rust reader supports offset and cursor pages for artists, releases and tracks, plus the three list indexes. It uses a read-only repeatable-read transaction for each request. When a client supplies an after parameter, the reader selects one extra result to report has_more and avoids counting the complete list. Only page members load metadata. The replay compares Go and Rust order, filters, response metadata, cursors and the first thousand-row index jump.

## Media access

Set YTMDL_LIBRARY_ROOT to the absolute path of the matching local test library to serve track and file streams, HEAD, conditional requests, byte ranges and local lyric sidecars through Rust. Omitting the variable leaves these routes with Go. The reader opens files relative to a confined directory handle. Sidecar reads are capped at 4 MiB. Streams use 64 KiB buffers. Requests for more than 16 ranges or a combined length exceeding the file size return the complete representation. The replay uses inert bytes and synthetic text. No external media or player is involved.

## Artwork

With YTMDL_LIBRARY_ROOT enabled, Rust reads local originals, handles artwork uploads and deletion, serves three thumbnail sizes and updates artist genres. Grant the test role read and write access to library_artwork and library_covers as well as genre update permission. Downloads and previews from external sources still use Go. The Rust thumbnail cache is in memory (up to 32 MiB and 512 entries). It does not yet replace the Go disk cache during a disconnected network share. Uploaded and resized JPEG bytes can differ between encoders.

## Metadata and duplicate review

Administrator metadata patches lock all selected tracks before applying corrections. To enable duplicate reviews, set YTMDL_CATALOG_TIME_ZONE to the PostgreSQL TimeZone used by the original server. PostgreSQL formats timestamps in the grouping SQL using that zone. A mismatch changes the fingerprint and would make earlier decisions appear stale. Without this setting Go continues to handle duplicate review requests. Both processes use the same embedded grouping SQL. Destructive duplicate removal remains with Go.

With native sessions, job pages and details calculate live counts and expose creator names to administrators only. History cleanup accepts completed, cancelled and failed jobs with a minimum age of seven days. Rust rejects an entire request with an unsupported status, including a mixed list. The Go manager retains the queue, worker state, events and job controls.

## Catalogue synchronization

The native service implements full and incremental library changes, including deletion lists and gzip. It reads a repeatable snapshot and advances the shared library_sync_state mark after each successful page. Go records its own startup before the first write. Set YTMDL_RUST_SYNC_MAINTENANCE=1 on both binaries to give Rust ownership of hourly retention and long transaction warnings. The default keeps maintenance in Go. The prepare-sync-local command uses the local database settings from migrate-local to advance the transaction offset after a restore and run retention once. Use it only on an offline test copy. It removes superseded rows and changes older than 90 days. The test switches implementations between pages and checks updates, deletions, unknown starts and gzip negotiation. Administrators can also read audio analysis counters and trash pages. Trash timestamps are UTC in Rust, and the tests compare instants.

## Local radio and audit records

The two radio endpoints share their ranking SQL with Go. Rust stores up to 64 stations in memory for six hours and rechecks listening exclusions before returning each batch. Cursors are scoped to one account and process. The replay compares seed types, excluded tracks and station pages without starting playback.

The audit reader serves persisted runs, current status and filtered findings. Suggested actions are descriptive only. Starting and cancelling audits are opt-in. Repair operations have separate switches below.

## Personal mixes

For a repeatable latency check, build the release server and run
`SOAK_MIXES=1 python3 tests/soak.py` from `rust/` with PostgreSQL 18 tools on
PATH. Use `SOAK_SERVER_PROFILE=debug` for a debug build. A temporary database
contains 240,000 synthetic tracks and 1,250 artists. The check compares Home
with the first four feed cards on every pass and reports the first request
and the median of five repeat requests separately. These are HTTP timings
on the test machine and exclude image downloads and browser rendering.

Standalone mode prepares feeds for recently active accounts in the background.
Schema 31 adds the disposable `mix_feeds` table. Upgrade with
`YTMDL_RUST_MIGRATE=1` after backing up PostgreSQL and persistent volumes.
The server stores the card list separately for each user and time zone.
Home reads its first four cards. On a miss, the request can still compute
the feed. Opening a card resolves the current tracks from the library.

The worker checks for changes every minute. It refreshes after a change of
day or listening period, on restart, and at least every six hours for active
sessions. Changes in listening signals and library content are batched for
ten and thirty minutes respectively. Exclusions invalidate the cached list
on read. Set `YTMDL_RUST_MIXES=0` to calculate on demand only.

Language filters and language mixes use distinctive words from indexed lyrics.
Tracks with insufficient evidence are omitted. Mood mixes use genre and
available audio measurements. The labels are estimates. Weekly and daily
mixes, new releases from subscriptions and the other additional categories
appear only when enough eligible recordings are available.

Rust composes personal mixes from a single read-only snapshot. The original candidate sets share SQL with Go. The replay compares lists, cover selections and exact track ordering with 80 synthetic tracks, favorites, listening history and playback events. These fixtures write database rows only.

## Catalogue totals

The lyrics backfill preview uses a 14-day cooldown and reads PostgreSQL directly. Storage totals, codec counts and lyrics coverage use one database snapshot. Rust requests the last finished scan's health counters from the matching Go binary using YTMDL_SCHEDULER_UPSTREAM. Without this setting Go handles the stats route.

## Queue summary

Rust aggregates jobs and items in one SQL statement and calculates the ETA. It uses the authenticated Go runtime snapshot for worker previews, pause state, blocked error codes and storage availability. With no scheduler address the request falls back to Go.

## Job controls during migration

Set YTMDL_RUST_JOB_CONTROLS=1 on both local binaries for pause, resume and priority changes. Go uses a dedicated PostgreSQL listener. Rust checks the listener lock and the current account's rights before changing a job. PostgreSQL delivers the notification on commit. Go then rereads the job, publishes events and wakes the dispatcher when necessary. Notifications are transient. If the listener disconnects during commit, clients may need to reload. The listener rechecks unfinished jobs without items when reconnecting. Leave the switch off for the original control path.

The same controls switch enables cancellation, single-item and job retries, and administrator-only recovery of blocked failures. The tests keep every retried fixture paused. The Go worker process remains responsible for interrupting in-flight work and clearing staging. Live cancellation during actual downloads is unverified.

## Event streams

With the scheduler connection enabled, Rust shares a single Go event source across tabs of a session, applies each tab's job filter and closes slow streams when their 128-message buffer overflows. It rechecks session validity every 30 seconds. Disconnects, a minute without any producer frame and server shutdown close the stream so EventSource can reconnect. The local test opens filtered and unfiltered subscriptions concurrently and observes events for two synthetic jobs.

## Manual downloads during migration

With the controls switch and scheduler connection enabled, Rust accepts artist, release and track jobs. It obtains provider names, defaults and the current waiting limit from Go. Both processes serialize admissions on the account row and count waiting jobs using the same SQL. Go resolves new jobs after commit. Replay tests use a database trigger to cancel fixtures before workers can see them and check the regular account limit and administrator exemption.

## Address resolution

Native sessions can resolve Spotify and Deezer URIs and links, YouTube channel IDs and YouTube Music album links locally. YouTube handles and legacy channel names still use the configured Go resolver. Replay compares synthetic valid and invalid addresses without contacting providers.

## Local audio analysis

Set YTMDL_RUST_FFMPEG and YTMDL_RUST_FPCALC to absolute executable paths alongside YTMDL_LIBRARY_ROOT to route administrator analysis and reset through Rust. Use one entry point for all mutations. Go's original in-process lock does not coordinate with the Rust database lock. Results only identify candidates for manual review. The analysis reads an open local file, allows up to 512 MiB and 90 seconds of audio, limits tool output to 64 KiB, and stops after 60 seconds. It never writes to the source file.

The replay uses stub processes with synthetic measurements. Set YTMDL_TEST_FFMPEG to the local FFmpeg path for the silent WAV decoding test. It checks the raw byte count with a stub calculator. A real Chromaprint run is still outstanding.

The same listener and scheduler connection support administrator queue pause and resume. Rust persists the requested state, notifies on commit and waits up to three seconds for the dispatcher to report the desired state. If confirmation times out, the persisted change may still take effect. Reconnecting listeners reload the setting before reporting readiness.

## Runtime settings

With the scheduler connection and controls switch on both processes, Rust validates administrator PUT requests for settings before changing any value. It stores all fields in one transaction. Go reloads the committed settings through its listener. The Rust response waits for effective values from Go. A timeout after commit can leave a persisted update pending. GET still uses Go for the effective configuration. The replay covers all writable fields, invalid mixed requests and partial changes.

## Local compatibility checks and file moves

YTMDL_RUST_REORGANIZE=1 opts Unix test servers with a configured library root into both the compatibility report and confirmed reorganization. The report uses one ordered database query and reads local metadata. Only administrator selections from the last report in that process can move files. A changed track or file row, a pending track job or a destination conflict prevents the move.

Use an isolated library with no other writers and hard link support. Rust links the audio and existing sidecars without replacing any destination, commits the catalogue path, then removes the original links after checking their identities. An interrupted commit or cleanup can leave duplicate links. Empty source directories are retained. The local test compares the Go report, blocks a sidecar collision, rejects stale rows and verifies a confirmed move with inert files.

YTMDL_RUST_REMOVE_LYRICS=1 enables removal of both local sidecars, clearing lyrics state and deleting the search index entry. The same isolated library and hard link requirements apply. The test removes synthetic sidecars twice and checks the Go view, the index and CSRF handling. A process crash can leave hidden temporary links requiring inspection.

## Local reconciliation scans

On Unix, YTMDL_RUST_FFPROBE selects an absolute ffprobe executable for native library scans when the library root is set. Four concurrent probes read confined regular files. Symlinks and reserved directories are skipped. The catalogue snapshot excludes extra release placements from orphan detection. Only administrators can remove an orphan. Removal checks the recorded file identity and both catalogue tables again. Use an isolated library without other filesystem writers. Scan reports are held in memory and reset on restart.

Replay requires ffmpeg with libopus and ffprobe. It generates silent FLAC and Opus fixtures, checks duplicate, missing, invalid, orphan and metadata findings against Go, and verifies that replacing an orphan invalidates deletion. No output device is opened. Repeated tag fields and unusual containers have not been compared across all platforms.

## Deezer metadata

YTMDL_RUST_DEEZER enables the Rust client for explicit provider=deezer catalogue requests. The value is either the canonical HTTPS API origin or an HTTP loopback origin for isolated fixtures. Redirects are off and pagination must retain both origin and path. Search is restricted to that provider. Requests without an explicit provider still use the Go chain. The Rust client paces independently from Go, so the two processes do not yet share a provider rate budget.

Replay injects a synthetic catalogue into a separate Go test binary and compares handler responses on the same fixtures, including paged releases and disc totals. It exercises quota retries and rejects an off-origin page in Rust. No live provider access is needed.

Subscription matching accepts up to 50 nonempty names, deduplicates normalized requests and returns up to five candidates per name. Existing subscriptions are fetched in one batch. Only the requested provider's IDs are eligible. With explicit Deezer configuration it uses the local metadata client. Other searches use the authenticated Go provider chain. A failed search is reported for that name without aborting the batch.

## Subscription scheduling

For a matching local pair set YTMDL_RUST_SUBSCRIPTION_SCHEDULER=1 on both processes. Go then replaces its periodic timer with a dedicated listener. Rust schedules the oldest enabled, due subscriptions immediately and every 900 seconds by default. YTMDL_RUST_SUBSCRIPTION_INTERVAL_SECONDS overrides that interval. MUSICDL_SUBSCRIPTION_BATCH_SIZE defaults to 25 and is capped at 200. MUSICDL_SUBSCRIPTIONS_ENABLED=false on both disables periodic sync. The Rust timer does not load Go's YAML configuration.

Go rechecks eligibility before each run, handles provider calls one at a time and persists the next due time. Lost notifications stay eligible. The Rust timer retries worker discovery after five seconds. A Go listener without a Rust timer will not run periodic syncs. Replay uses unregistered synthetic providers to test the admission order, batch limit, disabled entries and scheduling after failures.

Set YTMDL_RUST_SUBSCRIPTION_SYNC=1 in Rust with YTMDL_RUST_DEEZER, job controls and the paired scheduler enabled to use Rust for manual and scheduled Deezer subscriptions. Use one Rust instance as the single entry point. Go handles other providers. Native reports are process-local. A page containing only Deezer subscriptions reads state from Rust and PostgreSQL. Mixed pages also read the authenticated Go snapshot.

At most 200 distinct native syncs can be pending with one active provider operation. The sync, retry and timeout intervals default to 24h, 1h and 30m. MUSICDL_SUBSCRIPTION_SYNC_INTERVAL, MUSICDL_SUBSCRIPTION_RETRY_INTERVAL and MUSICDL_SUBSCRIPTION_SYNC_TIMEOUT accept whole h, m and s units. Replay checks scheduling across both workers, duplicate starts, failed-match cooldown and job creation. The synthetic database cancels inserted jobs before commit. No live downloads were tested.

## Recording identities after restore

After validating an isolated import, stop writers and run `upgrade-identities-local` with the same local socket and database variables as `migrate-local`. Import itself preserves all rows exactly. The separate upgrade compares scheme 1 keys with both title readings, preserves live markers, and raises proven keys to scheme 2 in one transaction. Collisions and unverifiable keys remain at scheme 1. In that case the command commits safe changes, reports aggregate counts and exits with an error so the operator can review the remaining rows. Running it again skips upgraded rows. The live Go background migrator still owns its progress settings.

## Worker recording groups

For local artist and release jobs, point the Go server's `YTMDL_RUST_GROUPER` at the absolute path of the matching Rust binary. Go resolves provider metadata and passes the normalized records through a pipe once per catalogue. The child receives an empty environment. It returns sorted positions, keys and merge reasons. Go checks every input occurs exactly once and keeps the original provider records. A cancelled, malformed or oversized request fails the job. The input limit is 64 MiB. Without this variable, Go groups the catalogue itself.

## Loudness

On Unix, set `YTMDL_RUST_LOUDNESS` to an absolute FFmpeg executable and configure the library root to enable analysis for signed-in users. The decoder reads a confined descriptor with a two-minute timeout and no playback. Only one Rust measurement runs per database at once. Results are reused for the same file ID, size and nanosecond modification time. The replay uses a silent FLAC and verifies CSRF enforcement, cache invalidation, duration limits and invalid or missing files.

With Rust job controls enabled, a track redownload looks up the recorded metadata source, preserves the release and derives the label from the library. Concurrent Rust submissions lock the target before the redownload checks for unfinished jobs. The replay verifies the returned job against Go with a database fixture that cancels inserts before dispatch.

## Background genre lookup

Set `YTMDL_RUST_GENRES=1` on both processes with the Rust application pool and Deezer enabled. Use one background worker per catalogue. Go still enriches newly subscribed artists directly. Rust begins the periodic pass after two minutes (one second for loopback fixtures). It checks up to 1,000 artists in batches of 100, leaving two seconds between artists and reading at most two album pages each. Automatic updates preserve manually cleared genres. A failed pass retries after 15 minutes. A complete pass waits six hours.

## Release metadata

Set `YTMDL_RUST_UPDATES=https://api.github.com/` on the Rust process to serve the three administrator update routes. Local fixtures can use an HTTP loopback origin. The service reads only release metadata. It neither downloads assets nor executes the suggested commands. It uses the build-time `YTMDL_BUILD_VERSION`, defaults to the canonical repository and supports `MUSICDL_UPDATE_REPOSITORY`, `MUSICDL_UPDATE_CHECKS_ENABLED` and an integer interval in seconds, minutes or hours via `MUSICDL_UPDATE_CHECK_INTERVAL`. The interval is limited to five minutes through one year. Tags must be valid SemVer after removing an optional leading v. This excludes malformed tags that the historical Go parser accepted. After switching back to the Go routes restart the local Go process so it reads the stored channel.

## Storage probes

On macOS and Linux, `YTMDL_RUST_STORAGE=1` enables administrator storage status and probe with the library root, scheduler connection and an absolute `MUSICDL_STAGING_DIR`. Supply the same storage guard ID, library and staging byte thresholds as Go via the MUSICDL environment variables. Rust reads its own environment, not the Go YAML. The library status is cached for 30 seconds. A forced probe checks the marker, writes a temporary probe file inside the library and removes it. Staging usage is recomputed per request and counts partial items once. Queue pause state comes from the authenticated scheduler snapshot.

Even with the status routes disabled, Rust checks a configured `MUSICDL_STORAGE_GUARD_ID` before reorganizing files, removing lyrics or deleting a scanned orphan. A missing, nonregular, oversized or mismatched marker prevents those operations.

## Purging trash

On an isolated Unix library `YTMDL_RUST_TRASH_PURGE=1` enables confirmed administrator purges. Use one writer. Rust preflights every recorded path and rejects symlinks, changed files and paths outside the generated trash layout. It commits the purging state before removal. Repeating the operation finishes an interrupted purge. Other file mutations also check the configured minimum available space.

## Restoring a trashed recording

`YTMDL_RUST_TRASH_RESTORE=1` enables the administrator restore route on a Unix library with hard links and a single writer. The transaction restores the catalogue, sources, overrides, listening data, favorites and memberships for surviving playlists. It tries the saved neighboring tracks before the original playlist position. Rust links files without replacing destinations and can recognize links from an interrupted attempt. After commit the entry remains in the purging state until cleanup finishes. The same switch enables administrator recovery for interrupted Go preparation and restoration journals. Run it only when no other process is changing the library. Go retains its hourly maintenance pass.

## Reviewed duplicates

On an isolated single-writer library, enable `YTMDL_RUST_TRASH_DUPLICATES=1` with the restore switch and the original catalogue time zone. Removal requires an administrator's saved preference, matching group fingerprint and explicit confirmation. Rust locks selected rows, checks for active jobs and protects sidecars shared with retained tracks. The operation commits the selected set together and includes secondary album placements in the payload. Both Rust and the paired Go server check placement conflicts and restore placement rows. Older Go builds lack support for these additional rows. Hard links are required. Process interruption can leave extra links, so review the library scan before removing orphaned paths.

## Repair previews

`YTMDL_RUST_REPAIR_PREVIEW=1` enables administrator previews with a configured library root. The preview hashes regular files through the directory handle, checks that the evidence row has not changed and records the digest for later verification. It does not move files. The replay compares missing sources, existing files, adoption, quarantine and canonical destinations against Go and rejects paths outside the library.

## Track tags

On Unix, enable `YTMDL_RUST_RETAG=1` for signed-in track retagging in an isolated single-writer library. Rust rejects active downloads, prepares private copies, checks the rewritten title and duration, and keeps hard links to the originals until the transaction commits. Interrupted operations can leave temporary or backup files. Check these against the catalogue before cleanup. Each file is limited to 512 MiB. The replay verifies unchanged encoded packets in silent FLAC and Opus fixtures, multiple artists, source metadata, symlink rejection and a failed multi-file operation. Other containers and embedded artwork still require compatibility tests.

## Confirmed repairs

Enable `YTMDL_RUST_REPAIR_APPLY=1` with the preview switch on an isolated Unix library with a single writer. An administrator must submit a confirmed batch. Each action requires stored SHA-256 evidence from a preview and must match the suggested action. Rust locks and resolves findings individually. A tag repair applies only to the reviewed file. Adoption uses catalogue duration and requires an exact match. Canonical moves and quarantine require hard links. Destinations are never overwritten. Shared sidecars block a move and album extras stay in place. A crash can leave additional links. Run a fresh audit before retrying an interrupted batch.

## Integrity audits

Enable `YTMDL_RUST_AUDITS=1` with the library root and an absolute `YTMDL_RUST_FFPROBE`. Route all starts and cancellations to one server. Administrators can start quick and deep checks. Findings are committed together only if the run is still active. A cancelled run cannot publish partial results. After an abrupt exit, cancel a stale running record before restarting. The replay compares quick and deep findings with Go and exercises cancellation. Ambiguous source IDs and conflicting recording identifiers are excluded from exact matching. Metadata-only matches still need human review.

## Trash maintenance

Set `YTMDL_RUST_TRASH_MAINTENANCE=1` on both processes to hand the hourly task to Rust. The first run starts after 60 seconds by default. `YTMDL_TRASH_START_DELAY_SECONDS` accepts 1 through 3600. Each pass first recovers interrupted moves, then processes up to 100 expired or already purging entries. Expiry is rechecked under lock. A failed storage check or recovery stops the pass. On shutdown a running file operation can finish.

## Permanent library deletion

`YTMDL_RUST_LIBRARY_DELETE=1` routes administrator DELETE requests for tracks and releases to Rust on Unix. This is separate from the duplicate trash workflow. Use a single writer and a filesystem supporting hard links. Rust checks active jobs and paths, handles secondary placements, and protects text and covers shared with retained tracks. Failed transactions restore staged paths without overwriting a new file. A crash may leave hidden `.ytmdl-*.delete` links requiring manual reconciliation. Empty directories remain.

## Local lyrics index

Set `YTMDL_RUST_LYRICS_INDEX=1` on both processes. The Rust task waits 45 seconds before its first pass, configurable via `YTMDL_LYRICS_INDEX_DELAY_SECONDS` from 1 through 3600. It reads local sidecars, prefers timed text, strips timestamp prefixes for search, and stores up to 64 KiB at a UTF-8 boundary. It reads 200 candidates at a time, repeats after two seconds while full and otherwise prunes stale entries and waits ten minutes. Search uses the same Unicode folding as the reader.

## Lyrics refresh and backfill

With a Unix library root, `YTMDL_RUST_LRCLIB=https://lrclib.net/` enables manual refresh and the in-memory background backfill. This setting sends the requested track's title, first artist, album and duration to that service. The replay uses an HTTP loopback fixture only. Requests have a 15-second deadline, 4 MiB response limit and no redirects. Existing sidecars are preserved, including empty ones. Text is installed without overwrite and indexed with the state update. A batch has at most 500 entries, skips synced tracks and respects the 14-day cooldown. Rate limits stop the batch. Paired mode uses LRCLIB alone. Standalone can also query YouTube Music and Genius when configured.

## Online identity upgrade

`YTMDL_RUST_IDENTITIES=1` on both processes gives Rust the online identity migration and status endpoint. The worker honors `MUSICDL_LIBRARY_IDENTITY_MIGRATION=false`. Default startup delay is 15 seconds, configurable with `YTMDL_IDENTITY_DELAY_SECONDS` from 1 to 3600. The worker takes Go's schema-scoped advisory lock on a dedicated connection, processes 200 rows per page and checks the original title, artists, release and key before every update. Conflicts and unprovable identities stay unchanged. Up to 200 holds are recorded. The replay covers a second page, a rewritten key, a collision and edited metadata.

## Naming upgrade

`YTMDL_RUST_NAMING=1` on both processes selects Rust for the background naming upgrade and status endpoint. The worker honors `MUSICDL_LIBRARY_AUTO_RENAME=false`. The first run starts after 15 seconds by default, configurable via `YTMDL_NAMING_DELAY_SECONDS`. Use an isolated Unix library with one writer, hard links and permission to create PostgreSQL temporary tables. Rust moves exact legacy paths, retains existing source suffixes, verifies the journal digest and keeps conflicting files for review. A temporary inventory indexes sidecar ownership. Shared folders, conflicting extras and subdirectories require review. The replay covers a resumed journal, two renames, timed text, a cover and an occupied target. Back up files and database together before any real upgrade.

## Review incomplete releases

`YTMDL_RUST_COMPLETION=1` requires the Rust Deezer client, a library root and job controls. Enable it for Deezer catalogues. Other sources are counted as failed checks. Administrators can start, cancel and apply a review. Rust rejects ambiguous identity matches and recordings with incompatible measured duration. The 24-hour preview shows up to 200 releases. Applying the full result submits copies-only jobs to the paired worker. The replay verifies cancellation, known and missing files, duration checks, role enforcement and admission. Its trigger cancels jobs before worker execution.

## Release artwork repair

Set YTMDL_RUST_COVER=1 with the Rust library root, Deezer client and paired Go service to enable administrator previews and refreshes. Requests including other providers stay together on Go. Bulk requests accept at most 500 release IDs. Use one writer on a filesystem with hard links. Rust restricts image downloads to approved Deezer cover origins or the configured loopback fixture. Redirects are disabled. JPEG and PNG inputs are decoded under size limits and stored as JPEG.

Each existing, differing cover.jpg is preserved. New artwork is published before individual tracks are updated. Interruption can leave a sidecar or successfully retagged tracks in place. The database cover URL is changed after every track succeeds. The isolated replay verifies silent FLAC and Opus audio packet hashes, embedded picture readback and refusal to overwrite custom artwork. Other audio containers and live CDNs have not been verified.

## Staged audio processing

Set YTMDL_RUST_CONVERTER on the Unix Go worker to the absolute Rust server executable for staged remux, extraction and explicitly allowed Opus encoding. Go still selects the operation and verifies the result. The Rust helper runs in the private attempt directory with fixed output names and local media demuxers only. It replaces its own process with FFmpeg to preserve cancellation. The local integration test uses silent synthetic audio with black video and compares packet hashes for the copy paths.

## Standalone integration mode

YTMDL_RUST_STANDALONE=1 starts the local Rust HTTP listener with YTMDL_AUTH_DATABASE_URL and without a Go fallback. Omit YTMDL_SCHEDULER_UPSTREAM. Unimplemented endpoints return 404. YTMDL_RUST_MIGRATE=1 explicitly enables transactional startup migration in this mode. The low-level flag alone leaves admission closed. Use the serve command to configure and start the worker. Do not mix Go dispatch and standalone operation on a live database.

Standalone health, or YTMDL_RUST_HEALTH=1 in paired mode, checks the application database and caches local tool availability for 30 seconds. Only authenticated clients receive feature, version and tool details. The essential scope skips external programs. The local replay tests signed-out and expired sessions, missing tools and Go feature parity. It also checks a standalone instance with a disabled upstream, two 500-entry subscription pages, queue summary, library statistics and active event stream shutdown.

YTMDL_RUST_WEB_ROOT points at an absolute frontend build directory containing index.html and assets/. The Rust listener serves the app shell and static assets, including WASM, with separate document and API security policies. Hashed assets use immutable caching. Static files currently support single ranges. Enforce slow-client deadlines and HTTPS policy at the reverse proxy.
