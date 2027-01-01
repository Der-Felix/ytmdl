# Migration decisions

## 001 · Server first

Port the server and CLI to Rust before replacing the browser application with Rust/WASM. Move shared Apple logic to Rust while keeping native platform integration. Preserve existing features and supported targets. A major release can change wire formats, with changes documented and tested before switching clients.

## 002 · Route ownership

Use Tokio and Axum for HTTP and SQLx for PostgreSQL. Give each request one owner. Forward unported operations to Go once, including session handling, CSRF, job control and files. Never start a second worker or retry a write on uncertain delivery. See [HTTP notes](research/http.md).

## 003 · Data continuity

Go owns the schema during the transition. A new schema requires a separately tested import of accounts, music and file references, playlists and their order, subscriptions and jobs. Restore into an isolated target, compare identities, counts, ownership and relationships, and exercise rollback before any cutover. See [database notes](research/sql.md). No import or deployment is included in this stage.
