#!/bin/sh
set -eu
# Run once as the postgres OS user. Only the application role owns ytmdl.
psql -X -v ON_ERROR_STOP=1 --username postgres --dbname postgres <<'SQL'
\getenv app_password YTMDL_V2_DB_PASSWORD
CREATE ROLE ytmdl LOGIN PASSWORD :'app_password';
CREATE DATABASE ytmdl OWNER ytmdl;
SQL
