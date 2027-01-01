#!/bin/sh
set -eu
cd "$(dirname "$0")/../cli"
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(cd ../../backend && go build -o "$work/reference" ./cmd/ytmdlctl)
python3 tests/flow.py target/debug/ytmdlctl --reference "$work/reference" --postgres "$(pg_config --bindir)" --slow
