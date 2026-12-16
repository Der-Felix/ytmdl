package database_test

import (
	"context"
	"testing"

	"ytdm/backend/internal/database/dbtest"
)

// TestMigration0027AddsCovers applies the migration to a schema 26 database
// that already holds an uploaded picture, and checks that the clean-up for a
// deleted artist or release still covers it.
func TestMigration0027AddsCovers(t *testing.T) {
	db := dbtest.Open(t)
	ctx := context.Background()
	if _, err := db.ExecContext(ctx, `
 DROP TRIGGER forget_replaced_cover ON library_artwork;
 DROP FUNCTION forget_library_cover();
 DROP TABLE library_covers;
 CREATE OR REPLACE FUNCTION remove_library_artwork() RETURNS trigger AS $$
 BEGIN
  DELETE FROM library_artwork WHERE kind=TG_TABLE_NAME AND entity_id=OLD.id;
  RETURN OLD;
 END;
 $$ LANGUAGE plpgsql;
 DELETE FROM schema_migrations WHERE version >= 27;
 INSERT INTO artists (id, name, provider, source_id, created_at, updated_at) VALUES ('a27', 'Old', 'deezer', 'x', now(), now());
 INSERT INTO library_artwork (kind, entity_id, image) VALUES ('artists', 'a27', 'old picture');`); err != nil {
		t.Fatal(err)
	}
	if err := db.Migrate(ctx); err != nil {
		t.Fatal(err)
	}

	count := func(query string) int {
		t.Helper()
		var n int
		if err := db.QueryRowContext(ctx, query).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	if count(`SELECT count(*) FROM library_artwork WHERE image = 'old picture'`) != 1 || count(`SELECT count(*) FROM library_covers`) != 0 {
		t.Fatal("the migration changed existing pictures or invented covers")
	}
	if _, err := db.ExecContext(ctx, `INSERT INTO library_covers (kind, entity_id, hash) VALUES ('artists', 'a27', repeat('a', 32));
 UPDATE library_artwork SET image = 'new picture'`); err != nil {
		t.Fatal(err)
	}
	if count(`SELECT count(*) FROM library_covers`) != 0 {
		t.Fatal("a replaced picture kept its old hash")
	}
	if _, err := db.ExecContext(ctx, `INSERT INTO library_covers (kind, entity_id, hash) VALUES ('artists', 'a27', repeat('b', 32));
 DELETE FROM artists WHERE id = 'a27'`); err != nil {
		t.Fatal(err)
	}
	if count(`SELECT count(*) FROM library_covers`)+count(`SELECT count(*) FROM library_artwork`) != 0 {
		t.Fatal("a deleted artist left its picture behind")
	}
}
