#!/bin/sh
set -eu
: "${PORT:?provided by rust-anything}"
: "${YTMDL_TEST_ROOT:?use the disposable replay harness}"
export MUSICDL_LIBRARY="$YTMDL_TEST_ROOT/library"
export MUSICDL_STAGING_DIR="$YTMDL_TEST_ROOT/staging"
export MUSICDL_LISTEN_ADDR="127.0.0.1:$PORT"
export MUSICDL_DATABASE_URL="postgresql://localhost/postgres?host=$YTMDL_TEST_ROOT&sslmode=disable"
exec "$YTMDL_TEST_ROOT/original" >"$YTMDL_TEST_ROOT/original.log" 2>&1
