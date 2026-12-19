package repository_test

import (
	"context"
	"fmt"
	"slices"
	"strings"
	"testing"
	"time"

	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
	"ytdm/backend/internal/music"
)

// libraryTriggers are the triggers of migrations 28 and 29 on the tables an
// import writes.
var libraryTriggers = map[string][]string{
	"artists":         {"index_new_artist", "index_changed_artist", "note_artist", "note_changed_artist"},
	"releases":        {"index_new_release", "index_changed_release", "note_release", "note_changed_release"},
	"tracks":          {"index_new_track", "index_changed_track", "note_track", "note_changed_track"},
	"files":           {"note_file", "note_changed_file"},
	"track_overrides": {"index_corrected_track", "index_changed_correction", "note_track_override"},
}

// TestLibraryTriggerCost imports tracks the way a finished download does, with
// and without the triggers, into a library of the size MUSICDL_LIBRARY_SCALE
// selects, and logs the time per track (docs/development.md, "Measuring
// response times").
func TestLibraryTriggerCost(t *testing.T) {
	if testing.Short() {
		t.Skip("library scale test")
	}
	size := dbtest.LibraryScale(t)
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, size)
	catalog, files, ctx := repository.NewCatalog(db), repository.NewFiles(db), context.Background()
	rounds, albums := 1, 5
	if size.Full() {
		rounds, albums = 3, 150
	}
	const tracksPerAlbum = 12
	number := 0
	importAlbums := func() time.Duration {
		t.Helper()
		started := time.Now()
		for range albums {
			number++
			name := fmt.Sprintf("Imported Artist %d", number%40)
			artist, err := catalog.UpsertArtist(ctx, music.Artist{Name: name, Provider: "test", SourceID: name})
			if err != nil {
				t.Fatal(err)
			}
			album := fmt.Sprintf("Imported Album %d", number)
			release, err := catalog.UpsertRelease(ctx, music.Release{Title: album, AlbumArtist: name, ReleaseType: music.ReleaseAlbum, Year: 2001, Provider: "test", SourceID: album}, artist.ID)
			if err != nil {
				t.Fatal(err)
			}
			for i := range tracksPerAlbum {
				track, err := catalog.UpsertTrack(ctx, music.Track{Title: fmt.Sprintf("Imported Song %d %d", number, i), Artists: []string{name}, Album: album, AlbumArtist: name,
					TrackNumber: i + 1, DiscNumber: 1, DurationMS: 180000, Year: 2001}, release.ID, artist.ID, 0)
				if err != nil {
					t.Fatal(err)
				}
				if _, err := files.Upsert(ctx, music.File{TrackID: track.ID, Path: fmt.Sprintf("import/%d/%d.opus", number, i), SizeBytes: 4 << 20, Codec: "opus", DurationMS: 180000}); err != nil {
					t.Fatal(err)
				}
			}
		}
		return time.Since(started) / time.Duration(albums*tracksPerAlbum)
	}
	rewriteAll := func() time.Duration {
		t.Helper()
		// What a pass over the whole library writes that changes nothing a
		// client sees, such as a check of every lyrics state.
		started := time.Now()
		if _, err := db.Exec(`UPDATE tracks SET lyrics_checked_at = now(), updated_at = now()`); err != nil {
			t.Fatal(err)
		}
		return time.Since(started)
	}
	set := func(state string) {
		t.Helper()
		for table, triggers := range libraryTriggers {
			for _, trigger := range triggers {
				if _, err := db.Exec(`ALTER TABLE ` + table + ` ` + state + ` TRIGGER ` + trigger); err != nil {
					t.Fatal(err)
				}
			}
		}
	}

	importAlbums() // to warm up
	times := map[string][]time.Duration{}
	for range rounds {
		for _, state := range []string{"ENABLE", "DISABLE"} {
			set(state)
			times["import "+state] = append(times["import "+state], importAlbums())
			times["rewrite "+state] = append(times["rewrite "+state], rewriteAll())
		}
	}
	median := func(name string) time.Duration {
		slices.Sort(times[name])
		return times[name][rounds/2]
	}
	lines := []string{"", "| Write | With triggers | Without |", "| :--- | ---: | ---: |",
		fmt.Sprintf("| import, per track | %v | %v |", median("import ENABLE").Round(time.Microsecond), median("import DISABLE").Round(time.Microsecond)),
		fmt.Sprintf("| %d tracks rewritten without a visible change | %v | %v |", size.Tracks, median("rewrite ENABLE").Round(time.Millisecond), median("rewrite DISABLE").Round(time.Millisecond))}
	t.Log(strings.Join(lines, "\n"))

	// The measured imports did write the index and the changes.
	var indexed, noted int
	if err := db.QueryRow(`SELECT (SELECT count(*) FROM track_index i JOIN tracks t ON t.id = i.track_id WHERE t.title LIKE 'Imported Song %'),
		(SELECT count(*) FROM library_changes c JOIN tracks t ON t.id = c.id WHERE c.kind = 3 AND t.title LIKE 'Imported Song %')`).Scan(&indexed, &noted); err != nil {
		t.Fatal(err)
	}
	if want := (rounds + 1) * albums * tracksPerAlbum; indexed != want || noted < want {
		t.Fatalf("%d tracks indexed and %d noted, want %d", indexed, noted, want)
	}
}
