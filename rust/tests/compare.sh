#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/internal/api" "$work/cmd/oracle"
cp backend/go.mod backend/go.sum "$work/"
cp -R backend/internal/apperr backend/internal/artistidentity backend/internal/music backend/internal/storage "$work/internal/"
cp -R backend/internal/api/response "$work/internal/api/"
mkdir -p "$work/internal/provider"
cp backend/internal/provider/*.go "$work/internal/provider/"
cp -R backend/internal/matcher backend/internal/discography backend/internal/logging "$work/internal/"
cp rust/tests/oracle/main.go "$work/cmd/oracle/"
(cd "$work" && go run ./cmd/oracle >cases.jsonl && go run ./cmd/oracle >repeat.jsonl && cmp cases.jsonl repeat.jsonl)
if [ "${1:-}" = "--record-only" ]; then
  wc -l < "$work/cases.jsonl"
  exit 0
fi
YTMDL_ORACLE="$work/cases.jsonl" cargo test --locked --manifest-path rust/Cargo.toml --test parity -- --ignored
