#!/bin/sh
set -eu
: "${PORT:?provided by rust-anything}"
: "${YTMDL_TEST_ROOT:?use the disposable replay harness}"
export YTMDL_RUST_LISTEN="127.0.0.1:$PORT"
export YTMDL_PROBE_DATABASE_URL="postgresql://localhost/postgres?host=$YTMDL_TEST_ROOT&sslmode=disable"
exec "$YTMDL_TEST_ROOT/candidate"
