#!/bin/sh
set -eu
: "${PORT:?provided by rust-anything}"
: "${YTMDL_TEST_ROOT:?use the disposable replay harness}"
export YTMDL_RUST_LISTEN="127.0.0.1:$PORT"
export YTMDL_PROBE_DATABASE_URL="postgresql://localhost/postgres?host=$YTMDL_TEST_ROOT&sslmode=disable"
export YTMDL_AUTH_DATABASE_URL="$YTMDL_PROBE_DATABASE_URL"
export YTMDL_LIBRARY_ROOT="$YTMDL_TEST_ROOT/library"
YTMDL_CATALOG_TIME_ZONE=$(psql -XAtq -h "$YTMDL_TEST_ROOT" -d postgres -c "SHOW TIME ZONE")
export YTMDL_CATALOG_TIME_ZONE
exec "$YTMDL_TEST_ROOT/candidate"
