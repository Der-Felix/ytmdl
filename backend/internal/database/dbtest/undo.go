package dbtest

import (
	"database/sql"
	"testing"
)

// UndoLibraryIndex takes migration 28 back. Tests that take an older migration
// back need it first, because the index is built from the columns they drop.
// The next Migrate builds it again from the rows there are.
func UndoLibraryIndex(t *testing.T, db *sql.DB) {
	t.Helper()
	for _, statement := range []string{
		`DROP VIEW artist_index_source, release_index_source, track_index_source`,
		`DROP TABLE artist_index, release_index, track_index`,
		`DROP FUNCTION write_artist_index, write_release_index, write_track_index CASCADE`,
		`DROP FUNCTION library_artist_key, library_title_key, library_sort_key, library_fold`,
		`DELETE FROM schema_migrations WHERE version = 28`,
	} {
		if _, err := db.Exec(statement); err != nil {
			t.Fatalf("take migration 28 back (%s): %v", statement, err)
		}
	}
}
