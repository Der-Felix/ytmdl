package repository_test

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"os"
	"slices"
	"sync"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/database"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
	"ytdm/backend/internal/music"
)

// TestLibraryFold checks the folded names and their sort keys against
// testdata/library_fold.json. The Apple app searches its copy of the library
// with a folding of its own, and its tests read the same file: whoever changes
// the functions here changes the file, and then the app's tests fail until it
// follows.
func TestLibraryFold(t *testing.T) {
	db := dbtest.Open(t)
	data, err := os.ReadFile("testdata/library_fold.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		Name      string `json:"name"`
		Fold      string `json:"fold"`
		ArtistKey string `json:"artist_key"`
		TitleKey  string `json:"title_key"`
	}
	if err := json.Unmarshal(data, &cases); err != nil {
		t.Fatal(err)
	}
	if len(cases) < 100 {
		t.Fatalf("only %d cases", len(cases))
	}
	for _, want := range cases {
		got := want
		if err := db.QueryRow(`SELECT library_fold($1), library_artist_key(library_fold($1)), library_title_key(library_fold($1))`, want.Name).
			Scan(&got.Fold, &got.ArtistKey, &got.TitleKey); err != nil {
			t.Fatal(err)
		}
		if got != want {
			t.Errorf("%q became %q, want %q", want.Name, got, want)
		}
	}
}

// TestLibrarySortKeys fixes the order a person expects: numbers by value,
// punctuation, case, accents and articles ignored, digits first and other
// scripts last.
func TestLibrarySortKeys(t *testing.T) {
	db := dbtest.Open(t)
	order := func(function string, names []string) []string {
		t.Helper()
		keys := map[string]string{}
		for _, name := range names {
			var key string
			if err := db.QueryRow(`SELECT `+function+`(library_fold($1))`, name).Scan(&key); err != nil {
				t.Fatal(err)
			}
			keys[name] = key
		}
		out := slices.Clone(names)
		slices.Reverse(out)
		slices.SortFunc(out, func(a, b string) int {
			if keys[a] < keys[b] {
				return -1
			}
			if keys[a] > keys[b] {
				return 1
			}
			t.Errorf("%q and %q have the same key %q", a, b, keys[a])
			return 0
		})
		return out
	}
	artists := []string{"!!!", "2Pac", "10cc", "1000 Robota", "a-ha", "Die Ärzte", "The Beatles", "Björk", "Élan", "Die", "Zaz", "Ólafur Zz", "Кино", "坂本龍一"}
	want := []string{"!!!", "2Pac", "10cc", "1000 Robota", "a-ha", "Die Ärzte", "The Beatles", "Björk", "Die", "Élan", "Ólafur Zz", "Zaz", "Кино", "坂本龍一"}
	if got := order("library_artist_key", artists); !slices.Equal(got, want) {
		t.Errorf("artists:\n got %q\nwant %q", got, want)
	}
	titles := []string{"(Remix)", "Vol. 10", "Vol. 2", "Vol. 002b", "No 12345678901", "No 22345678901", "Die Roboter", "The Wall", "...And Justice", "“Heroes”"}
	want = []string{"...And Justice", "Die Roboter", "“Heroes”", "No 12345678901", "No 22345678901", "(Remix)", "Vol. 2", "Vol. 002b", "Vol. 10", "The Wall"}
	if got := order("library_title_key", titles); !slices.Equal(got, want) {
		t.Errorf("titles:\n got %q\nwant %q", got, want)
	}
	var length int
	if err := db.QueryRow(`SELECT max(octet_length(library_title_key(library_fold(x)))) FROM (VALUES (repeat('龍', 5000)), (repeat('1 ', 5000))) v(x)`).Scan(&length); err != nil || length > 1000 {
		t.Fatalf("a long title has a key of %d bytes, too long for an index (%v)", length, err)
	}
}

// checkLibraryIndex compares the index tables with what they are made from.
func checkLibraryIndex(t *testing.T, db *database.DB, when string) {
	t.Helper()
	for _, kind := range []string{"artist", "release", "track"} {
		var wrong int
		if err := db.QueryRow(fmt.Sprintf(`SELECT count(*) FROM (
			(SELECT to_jsonb(i) FROM %[1]s_index i EXCEPT SELECT to_jsonb(s) FROM %[1]s_index_source s) UNION ALL
			(SELECT to_jsonb(s) FROM %[1]s_index_source s EXCEPT SELECT to_jsonb(i) FROM %[1]s_index i)) d`, kind)).Scan(&wrong); err != nil {
			t.Fatal(err)
		}
		if wrong != 0 {
			t.Fatalf("%s: %d rows of %s_index are out of date", when, wrong, kind)
		}
	}
}

func TestLibraryIndexFollowsEveryChange(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 20, Releases: 60, Tracks: 500})
	checkLibraryIndex(t, db, "after the import")
	for _, change := range []string{
		`UPDATE artists SET name = 'Ünder ' || name WHERE id IN (SELECT id FROM artists LIMIT 3)`,
		`UPDATE releases SET title = title || ' (Deluxe)', year = 2001 WHERE id IN (SELECT id FROM releases LIMIT 5)`,
		`UPDATE tracks SET title = 'Neu', lyrics_state = 'instrumental', duration_ms = 1 WHERE id IN (SELECT id FROM tracks ORDER BY id LIMIT 50)`,
		`INSERT INTO track_overrides (track_id, album, year) SELECT id, 'Höhen & Tiefen', 1999 FROM tracks ORDER BY id LIMIT 20
			ON CONFLICT (track_id) DO UPDATE SET album = excluded.album, year = excluded.year`,
		`UPDATE track_overrides SET album_artist = 'Die Ärzte' WHERE track_id IN (SELECT track_id FROM track_overrides ORDER BY track_id LIMIT 5)`,
		`DELETE FROM track_overrides WHERE track_id IN (SELECT track_id FROM track_overrides ORDER BY track_id LIMIT 3)`,
		`DELETE FROM tracks WHERE id IN (SELECT id FROM tracks ORDER BY id LIMIT 10)`,
		`DELETE FROM releases WHERE id IN (SELECT id FROM releases ORDER BY id LIMIT 4)`,
		`DELETE FROM artists WHERE id IN (SELECT id FROM artists ORDER BY id LIMIT 2)`,
	} {
		if _, err := db.Exec(change); err != nil {
			t.Fatalf("%s: %v", change, err)
		}
		checkLibraryIndex(t, db, change)
	}
}

// TestCorrectionWaitsForTheTrack: a correction that is made while its track is
// being changed sees the change, and one made while the track is being deleted
// does not keep the deletion waiting.
func TestCorrectionWaitsForTheTrack(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 2, Releases: 2, Tracks: 20})
	catalog, ctx := repository.NewCatalog(db), context.Background()
	id := dbtest.LibraryID(t, db.DB, "track", 3)
	for _, statement := range []string{
		`UPDATE tracks SET title = 'Changed meanwhile' WHERE id = $1`,
		`DELETE FROM tracks WHERE id = $1`,
	} {
		album := "First"
		if err := catalog.UpdateTrackMetadata(ctx, []string{id}, repository.MetadataPatch{Album: &album}); err != nil {
			t.Fatal(err)
		}
		tx, err := db.Begin()
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = tx.Rollback() }()
		var locked string
		if err := tx.QueryRow(`SELECT id FROM tracks WHERE id = $1 FOR UPDATE`, id).Scan(&locked); err != nil {
			t.Fatal(err)
		}
		corrected := make(chan error, 1)
		go func() {
			album := "Second"
			corrected <- catalog.UpdateTrackMetadata(ctx, []string{id}, repository.MetadataPatch{Album: &album})
		}()
		select {
		case err := <-corrected:
			t.Fatalf("the correction did not wait: %v", err)
		case <-time.After(300 * time.Millisecond):
		}
		if _, err := tx.Exec(statement, id); err != nil {
			t.Fatalf("%s: %v", statement, err)
		}
		if err := tx.Commit(); err != nil {
			t.Fatal(err)
		}
		if err := <-corrected; err != nil && apperr.CodeOf(err) != apperr.CodeTrackNotFound {
			t.Fatal(err)
		}
		checkLibraryIndex(t, db, statement)
	}
}

// TestLibraryIndexSeesBothOfTwoChanges: a track and its correction change at
// the same time, over and over. Whichever comes last must see the other.
func TestLibraryIndexSeesBothOfTwoChanges(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 2, Releases: 2, Tracks: 20})
	id := dbtest.LibraryID(t, db.DB, "track", 1)
	var wait sync.WaitGroup
	for _, change := range []string{
		`UPDATE tracks SET title = 'Title ' || $2::text WHERE id = $1`,
		`INSERT INTO track_overrides (track_id, album) VALUES ($1, 'Album ' || $2::text) ON CONFLICT (track_id) DO UPDATE SET album = excluded.album`,
	} {
		wait.Go(func() {
			for i := range 150 {
				if _, err := db.Exec(change, id, fmt.Sprint(i)); err != nil {
					t.Error(err)
					return
				}
			}
		})
	}
	wait.Wait()
	checkLibraryIndex(t, db, "after changes at the same time")
}

func TestLibrarySearchSaysWhetherThereIsMore(t *testing.T) {
	db := dbtest.Open(t)
	catalog := repository.NewCatalog(db)
	ctx := context.Background()
	add := func(artistName, title string) {
		t.Helper()
		artist, err := catalog.UpsertArtist(ctx, music.Artist{Name: artistName, Provider: "test", SourceID: artistName})
		if err != nil {
			t.Fatal(err)
		}
		release, err := catalog.UpsertRelease(ctx, music.Release{Title: title, AlbumArtist: artistName, ReleaseType: music.ReleaseAlbum, Provider: "test", SourceID: artistName + title}, artist.ID)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := catalog.UpsertTrack(ctx, music.Track{Title: title, Album: title, AlbumArtist: artistName, DurationMS: 1000}, release.ID, artist.ID, 0); err != nil {
			t.Fatal(err)
		}
	}
	add("Motörhead", "Überkill")
	add("Motorhead Tribute", "Overkill")
	add("Кино", "Группа крови")

	check := func(when string) {
		t.Helper()
		res, err := catalog.SearchLibrary(ctx, "MOTORHEAD", 1)
		if err != nil {
			t.Fatal(err)
		}
		if len(res.Artists) != 1 || res.Artists[0].Name != "Motörhead" || !res.HasMore.Artists || !res.HasMore.Releases || res.HasMore.Tracks || len(res.Tracks) != 2 {
			t.Fatalf("%s: %d artists %d releases %d tracks, more: %+v", when, len(res.Artists), len(res.Releases), len(res.Tracks), res.HasMore)
		}
		if res, err = catalog.SearchLibrary(ctx, "motörhead", 2); err != nil || len(res.Artists) != 2 || res.HasMore.Artists {
			t.Fatalf("%s: exactly as many hits as asked for: %+v %v", when, res.HasMore, err)
		}
		if res, err = catalog.SearchLibrary(ctx, "КРОВИ", 5); err != nil || len(res.Tracks) != 1 || len(res.Releases) != 1 {
			t.Fatalf("%s: other scripts: %+v %v", when, res, err)
		}
		if _, total, err := catalog.ListTracksFiltered(ctx, repository.TrackListFilter{Query: "uberkill", Sort: "relevance"}); err != nil || total != 1 {
			t.Fatalf("%s: the list finds %d: %v", when, total, err)
		}
	}
	check("with the trigram index")
	// Folding leaves nothing of a lone accent.
	if _, total, err := catalog.ListTracksFiltered(ctx, repository.TrackListFilter{Query: "\u0301"}); err != nil || total != 0 {
		t.Fatalf("a lone accent finds %d tracks: %v", total, err)
	}
	if _, err := db.Exec(`DROP INDEX IF EXISTS idx_track_index_search, idx_release_index_search`); err != nil {
		t.Fatal(err)
	}
	check("without it")
}

// TestLibrarySearchRanksAllHits compares searches, which look at titles that
// begin with the text first, with a ranking of every hit.
func TestLibrarySearchRanksAllHits(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 40, Releases: 200, Tracks: 2000})
	catalog := repository.NewCatalog(db)
	ctx := context.Background()
	short := 0
	for _, q := range []string{"b", "br", "bra", "e", "the", "1", "an", "a b", "zz", "%", "qqq"} {
		for _, limit := range []int{1, 7, 50} {
			var want []string
			rows, err := db.Query(`SELECT track_id FROM track_index WHERE strpos(search, $1) > 0 ORDER BY CASE
				WHEN starts_with(search, E'\t' || $1 || E'\n') THEN 1 WHEN starts_with(search, E'\t' || $1) THEN 2
				WHEN strpos(search, E'\v' || $1 || E'\n') > 0 THEN 3 WHEN strpos(search, E'\v' || $1) > 0 THEN 4
				WHEN strpos(search, E'\f' || $1 || E'\n') > 0 THEN 5 WHEN strpos(search, E'\f' || $1) > 0 THEN 6
				ELSE 7 END, created_at DESC, track_id DESC LIMIT $2`, q, limit)
			if err != nil {
				t.Fatal(err)
			}
			for rows.Next() {
				var id string
				if err := rows.Scan(&id); err != nil {
					t.Fatal(err)
				}
				want = append(want, id)
			}
			if err := rows.Err(); err != nil {
				t.Fatal(err)
			}
			found, err := catalog.SearchTracks(ctx, q, limit)
			if err != nil {
				t.Fatal(err)
			}
			var got []string
			for _, track := range found {
				got = append(got, track.ID)
			}
			if !slices.Equal(got, want) {
				t.Errorf("%q, limit %d:\n got %v\nwant %v", q, limit, got, want)
			}
			if len(want) > 0 && len(want) < limit {
				short++
			}
		}
	}
	if short == 0 {
		t.Error("no search had fewer hits than asked for")
	}
}

// TestMigration0028FillsTheIndex starts from a schema 27 database with a
// library in it.
func TestMigration0028FillsTheIndex(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 20, Releases: 60, Tracks: 500})
	dbtest.UndoLibraryIndex(t, db.DB)
	if err := db.Migrate(context.Background()); err != nil {
		t.Fatal(err)
	}
	checkLibraryIndex(t, db, "after the migration")
	var name sql.NullString
	if err := db.QueryRow(`SELECT to_regclass('idx_track_index_search')::text`).Scan(&name); err != nil || !name.Valid {
		t.Fatalf("the trigram index is missing: %v", err)
	}
}
