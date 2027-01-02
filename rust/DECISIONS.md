# Migration decisions

## 001 · Server first

Port the server and CLI to Rust before replacing the browser application with Rust/WASM. Defer Apple work while implementing these three components. Preserve existing features and supported targets. A major release can change wire formats, with changes documented and tested before switching clients.

## 002 · Route ownership

Use Tokio and Axum for HTTP and SQLx for PostgreSQL. Give each request one owner. Forward unported operations to Go once, including session handling, CSRF, job control and files. Never start a second worker or retry a write on uncertain delivery. See [HTTP notes](research/http.md).

## 003 · Data continuity

In paired mode Go owns the schema. A new schema requires a separately tested import of accounts, music and file references, playlists and their order, subscriptions and jobs. Restore into an isolated target, compare identities, counts, ownership and relationships, and exercise rollback before any cutover. See [database notes](research/sql.md).

## 004 · Local standalone runtime

The server now has a standalone launch command alongside the paired bridge.
Use one writer per data set. The standalone worker uses the same SQL schema
and catalogue definitions, PostgreSQL advisory locks and private staging.
Schema migration at startup is opt-in. The offline import and file verification
commands are for trusted snapshots with all source writers stopped.
Keep the original data until the restored instance has been independently
verified. Production deployment, changes to the release pipeline and work
on Apple clients are deferred.

## 005 · Browser and CLI

The native management CLI and the Yew application build independently.
The CLI retains the original management file formats and command behavior.
The browser uses generated JavaScript bindings for WebAssembly, the shared
offline service worker, and the same IndexedDB format for saved copies.
Keep queue playback behind a user action. The benchmark and database tests
cover different questions. One measures interface responsiveness against a
fixed fixture, the other verifies persistence and access to the actual API.
