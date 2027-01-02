# Server migration

The table maps the original 65 Go units to Rust responsibilities. Import waves are from the initial dependency survey. See [the launch modes](README.md) for runtime prerequisites and test limits. The legacy tree is retained for comparison, shared SQL and the paired bridge. A mapped package does not imply every edge case has been verified.

| Import wave | Go package | State |
| --- | --- | --- |
| 0 | `cmd/ytmdlctl/internal/redact/` | Rust CLI, differential command tests |
| 0 | `cmd/ytmdlctl/internal/config/` | Rust CLI, differential command tests |
| 0 | `cmd/ytmdlctl/internal/compose/` | Rust CLI, differential command tests |
| 0 | `internal/logging/` | Structured JSON and text worker reports |
| 0 | `cmd/ytmdlctl/internal/dotenv/` | Rust CLI, differential command tests |
| 0 | `internal/throughput/` | Hourly and shutdown counters, partial instrumentation |
| 0 | `internal/apperr/` | Rust policy tested against 57 codes, used for signed-out rejection |
| 0 | `cmd/ytmdlctl/internal/lock/` | Rust CLI, differential command tests |
| 0 | `internal/fingerprint/` | Rust analysis, alignment, candidate pairs and reset behind explicit tool paths |
| 0 | `cmd/ytmdlctl/internal/runner/` | Rust CLI, differential command tests |
| 0 | `internal/music/` | Rust data types and JSON contracts |
| 0 | `internal/update/` | Opt-in Rust release metadata, caching and update channel selection |
| 0 | `internal/config/` | YAML, environment overrides and validation |
| 1 | `internal/artistidentity/` | Rust ranking and classification |
| 1 | `internal/api/response/` | Rust envelopes used by native routes, Go handlers still active |
| 1 | `internal/ffmpeg/` | Rust audio analysis, loudness and opt-in staged conversion |
| 1 | `cmd/ytmdlctl/internal/state/` | Rust CLI, differential command tests |
| 1 | `internal/changes/` | Rust change tracking, retention and restore offset |
| 1 | `internal/bgmigration/` | Rust identity and naming workers with status and opt-in scheduling |
| 1 | `internal/database/` | Transactional schema migration and offline import |
| 1 | `internal/httpx/` | Bounded provider clients and transport |
| 1 | `internal/resolve/` | Rust parsing and standalone channel resolution via yt-dlp |
| 1 | `cmd/ytmdlctl/internal/manifest/` | Rust CLI, differential command tests |
| 1 | `internal/provider/` | Rust provider selection and worker adapter |
| 1 | `internal/covers/` | Native thumbnail cache and multi-provider artwork repair |
| 1 | `internal/auth/` | login, setup, profile, sessions, device pairing and administration tested against Go |
| 1 | `internal/storage/` | Rust paths, artist credits, conflict suffixes, storage guard, staging usage and health probe |
| 1 | `internal/ytdlp/` | Rust process management and channel lookup |
| 2 | `internal/auth/authtest/` | Go test support, Rust uses isolated fixtures |
| 2 | `cmd/ytmdlctl/internal/release/` | Rust CLI, differential command tests |
| 2 | `internal/provider/soundcloud/` | Rust provider adapter, simulated responses |
| 2 | `internal/lyrics/` | Local index, sidecars and configured lookup chain |
| 2 | `internal/api/middleware/` | native session, role and CSRF checks for ported operations |
| 2 | `internal/provider/youtube/` | Rust provider adapter, simulated responses |
| 2 | `internal/provider/spotify/` | Rust provider adapter, simulated responses |
| 2 | `cmd/ytmdlctl/internal/engine/` | Rust CLI, differential command tests |
| 2 | `internal/matcher/` | Rust scoring, ranking and selection |
| 2 | `internal/downloader/` | Staged transfer, recovery and FFmpeg processing |
| 2 | `internal/metadata/` | Rust tag writing and artwork handling |
| 2 | `internal/provider/deezer/` | Metadata, discography and worker resolution |
| 2 | `internal/mediasession/` | Native session pool, probes and cookies |
| 3 | `cmd/ytmdlctl/internal/staging/` | Rust CLI, differential command tests |
| 3 | `cmd/ytmdlctl/internal/backup/` | Rust CLI, differential command tests |
| 3 | `internal/webapp/` | Rust static serving, WASM and CSP |
| 3 | `cmd/ytmdlctl/internal/reconcile/` | Rust CLI, differential command tests |
| 3 | `internal/orchestrator/` | Rust dispatch, recovery, retries and admission |
| 3 | `cmd/ytmdlctl/internal/discovery/` | Rust CLI, differential command tests |
| 3 | `internal/database/dbtest/` | Go test support, Rust uses isolated fixtures |
| 3 | `internal/discography/` | Rust recording identity, grouping, release ownership and equivalence. Optional Rust grouping in Go jobs |
| 3 | `internal/provider/genius/` | Rust provider adapter, simulated responses |
| 3 | `internal/provider/ytmusic/` | Rust provider adapter, simulated responses |
| 4 | `cmd/ytmdlctl/internal/recovery/` | Rust CLI, differential command tests |
| 4 | `internal/identitymigration/` | Rust online and offline upgrade to scheme 2, status, collision and edit guards |
| 4 | `cmd/ytmdlctl/internal/orchestrator/` | Rust CLI, differential command tests |
| 4 | `internal/jobs/` | Native dispatch, list, controls, admission, events and provider pauses |
| 5 | `internal/settings/` | Native runtime settings, validation and reload |
| 5 | `cmd/ytmdlctl/` | Rust CLI, differential command tests |
| 5 | `internal/subscriptions/` | Native CRUD, batch updates, import and scheduled multi-provider sync |
| 6 | `internal/database/repository/` | partial, account and collection data, catalog reader, change feed, trash and analysis status, history |
| 7 | `internal/playlist/` | Rust playlists, smart rules and favorites tested against Go |
| 7 | `internal/artistgenres/` | Native genre enrichment and background pass |
| 7 | `internal/library/` | native lists, detail, search, streams, sidecars, compatibility, reorganization, scan, quick and deep audits, tag rewriting, confirmed repairs, trash restore and purge |
| 8 | `internal/api/handlers/` | Native handlers with optional fallback in bridge mode |
| 9 | `internal/api/` | Axum entry and native routing |
| 10 | `cmd/server/` | Standalone serve and development bridge |
