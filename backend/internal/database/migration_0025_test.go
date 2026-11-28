package database_test

import (
	"context"
	"strings"
	"testing"

	"ytdm/backend/internal/database/dbtest"
)

// TestMigration0025AddsMediaSessionAccount pins the account label migration:
// it applies to a database that already has sessions, gives them an empty
// label, keeps their other fields, and bounds the label to 254 characters.
func TestMigration0025AddsMediaSessionAccount(t *testing.T) {
	db := dbtest.Open(t)
	ctx := context.Background()
	_, err := db.ExecContext(ctx, `ALTER TABLE media_sessions DROP COLUMN account;
 DELETE FROM schema_migrations WHERE version = 25;
 INSERT INTO media_sessions(id,provider_family,name,cookie_ref,enabled,health_status)
 VALUES('25252525-0000-0000-0000-000000000001','youtube','Acc1','managed://cookies/m25',false,'healthy');`)
	if err != nil {
		t.Fatal(err)
	}
	if err = db.Migrate(ctx); err != nil {
		t.Fatal(err)
	}
	var version int
	if err = db.QueryRowContext(ctx, `SELECT max(version) FROM schema_migrations`).Scan(&version); err != nil || version < 25 {
		t.Fatal("schema version", version, err)
	}
	var (
		name, account, cookieRef, health string
		enabled                          bool
	)
	if err = db.QueryRowContext(ctx, `SELECT name,account,cookie_ref,enabled,health_status FROM media_sessions
 WHERE id='25252525-0000-0000-0000-000000000001'`).Scan(&name, &account, &cookieRef, &enabled, &health); err != nil {
		t.Fatal(err)
	}
	if name != "Acc1" || account != "" || cookieRef != "managed://cookies/m25" || enabled || health != "healthy" {
		t.Fatalf("existing session changed: %q %q %q %v %q", name, account, cookieRef, enabled, health)
	}
	if _, err = db.ExecContext(ctx, `UPDATE media_sessions SET account=$1 WHERE id='25252525-0000-0000-0000-000000000001'`, strings.Repeat("ä", 254)); err != nil {
		t.Fatal("254 characters refused:", err)
	}
	if _, err = db.ExecContext(ctx, `UPDATE media_sessions SET account=$1 WHERE id='25252525-0000-0000-0000-000000000001'`, strings.Repeat("a", 255)); err == nil {
		t.Fatal("255 characters accepted")
	}
}
