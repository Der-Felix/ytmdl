package database_test

import (
	"context"
	"testing"

	"ytdm/backend/internal/database/dbtest"
)

// TestMigration0026AddsJobCreator pins the job owner migration: it applies to a
// schema 25 database that already holds jobs, leaves those jobs ownerless and
// otherwise unchanged, adds the index for the per-user count, and turns a
// deleted account's jobs ownerless instead of deleting them.
func TestMigration0026AddsJobCreator(t *testing.T) {
	db := dbtest.Open(t)
	ctx := context.Background()
	_, err := db.ExecContext(ctx, `DROP INDEX idx_jobs_created_by_unfinished;
 ALTER TABLE jobs DROP COLUMN created_by;
 DELETE FROM schema_migrations WHERE version = 26;
 INSERT INTO jobs (id, type, status, label, metadata_provider, media_provider, target_id,
   options_json, total, completed, failed, skipped, error_code, error_message,
   created_at, updated_at, priority, paused)
 VALUES ('job26a', 'artist', 'queued', 'Old artist', 'deezer', 'youtube', 'a1',
   '{}', 3, 1, 0, 0, '', '', now(), now(), 3, true),
  ('job26b', 'track', 'completed', 'Old track', 'deezer', 'youtube', 't1',
   '{}', 1, 1, 0, 0, '', '', now(), now(), 2, false);`)
	if err != nil {
		t.Fatal(err)
	}
	if err = db.Migrate(ctx); err != nil {
		t.Fatal(err)
	}
	var version int
	if err = db.QueryRowContext(ctx, `SELECT max(version) FROM schema_migrations`).Scan(&version); err != nil || version < 26 {
		t.Fatal("schema version", version, err)
	}

	var (
		label, status string
		paused        bool
		completed     int
		owned         int
	)
	if err = db.QueryRowContext(ctx, `SELECT label, status, paused, completed FROM jobs WHERE id = 'job26a'`).
		Scan(&label, &status, &paused, &completed); err != nil {
		t.Fatal(err)
	}
	if label != "Old artist" || status != "queued" || !paused || completed != 1 {
		t.Fatalf("existing job changed: %q %q %v %d", label, status, paused, completed)
	}
	if err = db.QueryRowContext(ctx, `SELECT count(*) FROM jobs WHERE created_by IS NOT NULL`).Scan(&owned); err != nil || owned != 0 {
		t.Fatalf("existing jobs got an owner: %d %v", owned, err)
	}

	var indexed bool
	if err = db.QueryRowContext(ctx, `SELECT EXISTS (SELECT 1 FROM pg_indexes
 WHERE tablename = 'jobs' AND indexname = 'idx_jobs_created_by_unfinished')`).Scan(&indexed); err != nil || !indexed {
		t.Fatalf("index missing: %v %v", indexed, err)
	}

	if _, err = db.ExecContext(ctx, `INSERT INTO users (id, username, password_hash, role, enabled, created_at, updated_at)
 VALUES ('u26', 'u26', 'hash', 'user', true, now(), now());
 UPDATE jobs SET created_by = 'u26' WHERE id = 'job26a';`); err != nil {
		t.Fatal(err)
	}
	if _, err = db.ExecContext(ctx, `UPDATE jobs SET created_by = 'no-such-user' WHERE id = 'job26b'`); err == nil {
		t.Fatal("a creator that is no account was accepted")
	}
	if _, err = db.ExecContext(ctx, `DELETE FROM users WHERE id = 'u26'`); err != nil {
		t.Fatal(err)
	}
	var creator *string
	if err = db.QueryRowContext(ctx, `SELECT created_by FROM jobs WHERE id = 'job26a'`).Scan(&creator); err != nil {
		t.Fatal("job of a deleted account is gone:", err)
	}
	if creator != nil {
		t.Fatalf("job of a deleted account still names it: %q", *creator)
	}
}
