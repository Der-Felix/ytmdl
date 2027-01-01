#!/bin/sh
# Build the three local components. No install or service management.
set -eu
cd "$(dirname "$0")"
cargo build --locked --release --bin ytmdl-server
cargo build --locked --release --manifest-path cli/Cargo.toml --bin ytmdlctl
web/build.sh
printf 'Server %s\nCLI %s\nWeb %s\n' "$PWD/target/release/ytmdl-server" "$PWD/cli/target/release/ytmdlctl" "$PWD/web/dist"
