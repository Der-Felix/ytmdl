# Server migration

See [decisions 001–003](DECISIONS.md). The current entry implements version reporting and an anonymous essential probe. All other HTTP operations still use Go. The list records the 65 Go units identified by rust-anything at the initial baseline. Wave numbers reflect import dependencies. No complete Go package has been retired.

Next, establish authenticated and signed-out comparison cases, then port the shared request and response middleware. Verify data import and recovery before switching schema ownership. Retire fallback only after replay and migration checks pass. Browser and Apple work follows the server.

| Import wave | Go package | State |
| --- | --- | --- |
| 0 | `cmd/ytmdlctl/internal/redact/` | open |
| 0 | `cmd/ytmdlctl/internal/config/` | open |
| 0 | `cmd/ytmdlctl/internal/compose/` | open |
| 0 | `internal/logging/` | open |
| 0 | `cmd/ytmdlctl/internal/dotenv/` | open |
| 0 | `internal/throughput/` | open |
| 0 | `internal/apperr/` | open |
| 0 | `cmd/ytmdlctl/internal/lock/` | open |
| 0 | `internal/fingerprint/` | open |
| 0 | `cmd/ytmdlctl/internal/runner/` | open |
| 0 | `internal/music/` | open |
| 0 | `internal/update/` | open |
| 0 | `internal/config/` | open |
| 1 | `internal/artistidentity/` | open |
| 1 | `internal/api/response/` | open |
| 1 | `internal/ffmpeg/` | open |
| 1 | `cmd/ytmdlctl/internal/state/` | open |
| 1 | `internal/changes/` | open |
| 1 | `internal/bgmigration/` | open |
| 1 | `internal/database/` | open |
| 1 | `internal/httpx/` | open |
| 1 | `internal/resolve/` | open |
| 1 | `cmd/ytmdlctl/internal/manifest/` | open |
| 1 | `internal/provider/` | open |
| 1 | `internal/covers/` | open |
| 1 | `internal/auth/` | open |
| 1 | `internal/storage/` | open |
| 1 | `internal/ytdlp/` | open |
| 2 | `internal/auth/authtest/` | open |
| 2 | `cmd/ytmdlctl/internal/release/` | open |
| 2 | `internal/provider/soundcloud/` | open |
| 2 | `internal/lyrics/` | open |
| 2 | `internal/api/middleware/` | open |
| 2 | `internal/provider/youtube/` | open |
| 2 | `internal/provider/spotify/` | open |
| 2 | `cmd/ytmdlctl/internal/engine/` | open |
| 2 | `internal/matcher/` | open |
| 2 | `internal/downloader/` | open |
| 2 | `internal/metadata/` | open |
| 2 | `internal/provider/deezer/` | open |
| 2 | `internal/mediasession/` | open |
| 3 | `cmd/ytmdlctl/internal/staging/` | open |
| 3 | `cmd/ytmdlctl/internal/backup/` | open |
| 3 | `internal/webapp/` | open |
| 3 | `cmd/ytmdlctl/internal/reconcile/` | open |
| 3 | `internal/orchestrator/` | open |
| 3 | `cmd/ytmdlctl/internal/discovery/` | open |
| 3 | `internal/database/dbtest/` | open |
| 3 | `internal/discography/` | open |
| 3 | `internal/provider/genius/` | open |
| 3 | `internal/provider/ytmusic/` | open |
| 4 | `cmd/ytmdlctl/internal/recovery/` | open |
| 4 | `internal/identitymigration/` | open |
| 4 | `cmd/ytmdlctl/internal/orchestrator/` | open |
| 4 | `internal/jobs/` | open |
| 5 | `internal/settings/` | open |
| 5 | `cmd/ytmdlctl/` | open |
| 5 | `internal/subscriptions/` | open |
| 6 | `internal/database/repository/` | open |
| 7 | `internal/playlist/` | open |
| 7 | `internal/artistgenres/` | open |
| 7 | `internal/library/` | open |
| 8 | `internal/api/handlers/` | open |
| 9 | `internal/api/` | open |
| 10 | `cmd/server/` | open |
