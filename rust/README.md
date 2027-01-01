# Rust server preview

Local development only. The existing Go server still owns all application data, sessions, workers and migrations. This binary handles the version command and the public GET /api/v1/health?scope=essential check. It streams other HTTP/1 requests to Go. The probe checks PostgreSQL and whether the Go port accepts TCP connections. It does not check the Go event loop. Cookies, authorization headers and legacy control clients send health requests through Go.

Run from this directory with Rust stable, Python 3 and the locked dependencies.

```sh
cargo build --locked
python3 tests/entry.py
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

For differential tests, put PostgreSQL 18 tools (including pg_config), Go and rust-anything 6.5.0 on PATH and run `tests/replay.sh` as a regular user. It builds both servers and starts a disposable, socket-only database. Three HTTP fixtures cover the public probe, initial setup status and the signed-out subscriptions response. Only volatile request IDs and CSRF values vary. No provider or device is required.

For manual development, use a throwaway Go instance bound to loopback. YTMDL_GO_UPSTREAM defaults to 127.0.0.1:8080 and YTMDL_RUST_LISTEN to 127.0.0.1:8081. Set YTMDL_PROBE_DATABASE_URL to the same local test database using a role with no application write privileges. The probe uses at most three connections and requests read-only transactions. Run `cargo run --locked`. This preview uses plain HTTP, replaces forwarding headers with the local peer, and does not support TLS termination, protocol upgrades or tunnels. Do not expose it through a public proxy. Stop it to return to direct Go access.

[Migration scope](MAP.md) · [Decisions](DECISIONS.md) · [Terminology](GLOSSARY.md)
