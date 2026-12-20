package dbtest

import (
	"database/sql"
	"testing"
)

// UndoLibraryIndex takes migrations 29 and 28 back. Tests that take an older
// migration back need it first, because the library index and the triggers are
// built on the columns they drop. The next Migrate builds both again.
func UndoLibraryIndex(t *testing.T, db *sql.DB) {
	t.Helper()
	for _, statement := range []string{
		`DROP TABLE library_changes, library_sync_state, library_sync_starts`,
		`DROP FUNCTION note_artist_change, note_release_change, note_track_change, note_track_detail_change, note_cover_change CASCADE`,
		`DROP FUNCTION note_library_change`,
		`DROP INDEX idx_files_track_size`,
		`DROP VIEW artist_index_source, release_index_source, track_index_source`,
		`DROP TABLE artist_index, release_index, track_index`,
		`DROP FUNCTION write_artist_index, write_release_index, write_track_index CASCADE`,
		`DROP FUNCTION library_artist_key, library_title_key, library_sort_key, library_fold`,
		`DELETE FROM schema_migrations WHERE version IN (28, 29)`,
	} {
		if _, err := db.Exec(statement); err != nil {
			t.Fatalf("take the library index back (%s): %v", statement, err)
		}
	}
}
