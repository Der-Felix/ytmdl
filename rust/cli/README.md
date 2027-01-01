# ytmdlctl in Rust

Replaces `backend/cmd/ytmdlctl`: same commands, flags, messages, exit codes and
files (`.env`, `.ytmdl/`, `backups/`). Both versions exclude each other through
the same lock and read each other's state.

## Build

```sh
YTMDLCTL_VERSION=1.16.0 YTMDLCTL_COMMIT=<sha> YTMDLCTL_DATE=<utc> cargo build --locked --release
```

Without these variables the binary calls itself `dev`, like a plain `go build`.
The version matters: a prerelease is only installed by the ytmdlctl of the same
release. The release scripts still build the Go version.

## Test

```sh
cargo fmt --check && cargo clippy --locked --all-targets -- -D warnings && cargo test --locked
cargo build --locked
(cd ../../backend && go build -o /tmp/ytmdlctl-go ./cmd/ytmdlctl)
python3 tests/flow.py target/debug/ytmdlctl --reference /tmp/ytmdlctl-go \
    --postgres "$(pg_config --bindir)" --slow
```

`flow.py` runs every command against synthetic installations: `tests/engine.py`
stands in for docker and podman, a loopback server for GitHub and YTMDL, and a
temporary PostgreSQL without a network port for the artist and restore SQL. With
`--reference` it also compares output, exit code, changing engine commands and
files with the Go version. Without `--postgres` the SQL scenarios are left out.

## Intended differences from the Go version

- `recover resume` also continues an update that stopped while migrating or
  verifying, as `recover status` advises, and writes the target version to `.env`.
- A failed or interrupted `recover resume`/`restore` ends in `recovery_required`,
  never in `recovery_in_progress`, which would block every further command.
- `update --dry-run` reports `recovery_required` and an unreadable state file as
  blocked, because the update refuses both.
- A relative `--backup-dir` of `update` and `recover restore` starts at the
  project, as with `backup`, so that recovery finds the file again.
- `reconcile-artists` and `merge-artists` report how much really moved, start the
  backend again after a failed stop too, and never make up a version when
  `YTMDL_VERSION` is not configured.
- `manifest-gen` also knows schema 23, for which the Go version has no upgrade paths.
- `--db-url` takes a `postgres://` URL, not the `key=value` form.
- HTTP, JSON and operating system errors are worded differently.

Kept as it was: the integrity check after a merge also counts releases and tracks
that never had an artist, and then reports a failure although the merge is done.
