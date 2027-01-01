#!/bin/sh
# Only called after replay has stopped every worker in the disposable cluster.
set -eu
test "$YTMDL_TEST_ROOT" -ef "$PWD"
test -f db/postmaster.pid
export PGHOST="$YTMDL_TEST_ROOT" PGDATABASE=postgres YTMDL_DB_SOCKET="$YTMDL_TEST_ROOT"
sql() { psql -XAtq -v ON_ERROR_STOP=1 "$@"; }
export YTMDL_DB_NAME=fresh
createdb fresh
./candidate migrate-local
./candidate migrate-local
schema() {
  pg_dump --schema-only --no-owner --no-acl "$1" > "$1.schema"
  sed '/^\\restrict /d;/^\\unrestrict /d' "$1.schema" > "$1.norm"
}
schema postgres
schema fresh
cmp postgres.norm fresh.norm
sql -d fresh -c "UPDATE schema_migrations SET name='unknown' WHERE version=1"
if ./candidate migrate-local 2>/dev/null; then exit 1; fi
createdb broken
sql -d broken -c 'CREATE TABLE tracks (id integer)'
if YTMDL_DB_NAME=broken ./candidate migrate-local 2>/dev/null; then exit 1; fi
test "$(sql -d broken -c "SELECT count(*) FROM pg_tables WHERE schemaname='public'")" = 1

sql <<'SQL'
BEGIN;
INSERT INTO artists (id,name,provider,source_id,created_at,updated_at)
 VALUES ('a','Synthetic','test','a',now(),now());
INSERT INTO tracks (id,artist_id,title,identity_key,created_at,updated_at)
 SELECT 't'||i,'a','Track '||i,'key'||i,now(),now() FROM generate_series(1,2) i;
INSERT INTO files (id,track_id,path,size_bytes,created_at,updated_at)
 VALUES ('f','t1','synthetic/test.bin',8,now(),now());
INSERT INTO playlists (id,user_id,name,created_at,updated_at)
 SELECT 'p',id,'Test',now(),now() FROM users WHERE username='tester';
INSERT INTO playlist_tracks VALUES ('p','t2',1,now()),('p','t1',2,now());
INSERT INTO favorite_tracks SELECT id,'t1',now() FROM users WHERE username='tester';
INSERT INTO artist_subscriptions (id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at)
 SELECT 's'||i,'test','a'||i,'Artist '||i,now()+interval '1 day',now(),now() FROM generate_series(1,1000) i;
INSERT INTO jobs (id,type,status,created_by,created_at,updated_at)
 SELECT 'j','track','queued',id,now(),now() FROM users WHERE username='tester';
INSERT INTO job_items(id,job_id,position,status,track_id,track_json,created_at,updated_at)
 VALUES ('item','j',1,'pending','t1','{}',now(),now());
COMMIT;
SQL
pg_dump -Fc -f synthetic.dump postgres
export YTMDL_DB_NAME=restored
./candidate import-local < synthetic.dump
if ./candidate import-local < synthetic.dump 2>/dev/null; then exit 1; fi
if YTMDL_DB_NAME=corrupt ./candidate import-local </dev/null 2>/dev/null; then exit 1; fi
test "$(sql -d corrupt -c "SELECT count(*) FROM pg_tables WHERE schemaname='public'")" = 0
test "$(sql -d restored -c 'SELECT count(*) FROM artist_subscriptions')" = 1000
test "$(sql -d restored -c "SELECT string_agg(track_id,',' ORDER BY position) FROM playlist_tracks")" = t2,t1
# Compare every column of every public table. No row contents enter test output.
sql -c "SELECT tablename FROM pg_tables WHERE schemaname='public' ORDER BY 1" > tables
while read -r table; do
  for db in postgres restored; do
    sql -d "$db" -c "SELECT to_jsonb(t)::text FROM \"$table\" t ORDER BY 1" > "$db.rows"
  done
  cmp -s postgres.rows restored.rows || { echo "Mismatch in $table"; exit 1; }
done < tables
echo "Schema, rollback and database import verified across $(wc -l <tables) tables"
export YTMDL_LIBRARY_SOURCE="$YTMDL_TEST_ROOT/library" YTMDL_LIBRARY_TARGET="$YTMDL_TEST_ROOT/copied"
if ./candidate copy-library-local 2>/dev/null; then exit 1; fi
mkdir -p library/synthetic
printf 12345678 >library/synthetic/test.bin
printf 'sidecar' >library/synthetic/test.txt
./candidate copy-library-local
cmp library/synthetic/test.bin copied/synthetic/test.bin
cmp library/synthetic/test.txt copied/synthetic/test.txt
if ./candidate copy-library-local 2>/dev/null; then exit 1; fi
if YTMDL_LIBRARY_TARGET="$YTMDL_LIBRARY_SOURCE/subdir" ./candidate copy-library-local 2>/dev/null; then exit 1; fi
ln -s "$YTMDL_TEST_ROOT" library/synthetic/link
if YTMDL_LIBRARY_TARGET="$YTMDL_TEST_ROOT/unsafe" ./candidate copy-library-local 2>/dev/null; then exit 1; fi

# A restored catalogue can carry transaction IDs far ahead of this cluster.
sql -d restored <<'SQL'
INSERT INTO library_changes(xid,kind,id,changed_at) VALUES
 (50000000,3,'expired',now()-interval '91 days'),
 (50000001,3,'repeated',now()),(50000002,3,'repeated',now());
INSERT INTO library_sync_starts(mark,started_at) VALUES
 (0,now()-interval '95 days'),(0,now()-interval '94 days');
SQL
./candidate prepare-sync-local
sql -d restored -c "UPDATE tracks SET title='Changed' WHERE id='t1'"
test "$(sql -d restored -c "SELECT max(xid)>50000002 FROM library_changes WHERE id='t1'")" = t
test "$(sql -d restored -c "SELECT count(*) FROM library_changes WHERE id='repeated'")" = 1
test "$(sql -d restored -c "SELECT purged_before>=50000001 FROM library_sync_state")" = t
test "$(sql -d restored -c "SELECT count(*) FROM library_changes WHERE id='expired'")" = 0
test "$(sql -d restored -c "SELECT count(*) FROM library_sync_starts WHERE started_at<now()-interval '90 days'")" = 1
echo 'Restored sync horizon and retention passed'

# Upgrade only proven keys. Simulate a collision, an edited title and a second page.
createdb identities
export YTMDL_DB_NAME=identities
./candidate migrate-local
sql -d identities <<'SQL'
INSERT INTO tracks(id,title,artists_json,identity_key,created_at,updated_at)
 SELECT 'row-'||n,'Track '||n,'["One"]','one'||chr(31)||'track '||n||chr(31),now(),now()
 FROM generate_series(1,201) n;
INSERT INTO tracks(id,title,artists_json,identity_key,created_at,updated_at) VALUES
 ('old','Example Demo Club Remix','["One"]','one'||chr(31)||'example'||chr(31)||'remix',now(),now()),
 ('other','Example Demo Club Remix','["One"]','one'||chr(31)||'example demo'||chr(31)||'remix',now(),now()),
 ('edited','Changed','["One"]','unrelated',now(),now());
SQL
if ./candidate upgrade-identities-local >report 2>/dev/null; then exit 1; fi
grep -qx 'unchanged=202 rewritten=0 collisions=1 not_derivable=1' report
test "$(sql -d identities -c "SELECT count(*) FROM tracks WHERE identity_scheme=1 AND id IN ('old','edited')")" = 2
sql -d identities -c "DELETE FROM tracks WHERE id IN ('other','edited')"
./candidate upgrade-identities-local > report
grep -qx 'unchanged=0 rewritten=1 collisions=0 not_derivable=0' report
test "$(sql -d identities -c "SELECT identity_key='one'||chr(31)||'example demo'||chr(31)||'remix' FROM tracks WHERE id='old'")" = t
./candidate upgrade-identities-local > report
grep -qx 'unchanged=0 rewritten=0 collisions=0 not_derivable=0' report
echo 'Identity upgrade, collision, hold and repeat verified'
