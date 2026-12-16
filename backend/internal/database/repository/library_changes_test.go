package repository_test

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"maps"
	"math/rand/v2"
	"reflect"
	"slices"
	"sync"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/database"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
)

// libraryCopy is a client that follows /library/changes.
type libraryCopy struct {
	db       *database.DB
	catalog  *repository.Catalog
	cursor   string
	artists  map[string]repository.SyncArtist
	releases map[string]repository.SyncRelease
	tracks   map[string]repository.SyncTrack
}

func newCopy(db *database.DB) *libraryCopy {
	return &libraryCopy{db: db, catalog: repository.NewCatalog(db), artists: map[string]repository.SyncArtist{}, releases: map[string]repository.SyncRelease{}, tracks: map[string]repository.SyncTrack{}}
}

// step fetches one answer and returns it.
func (l *libraryCopy) step(limit int) (*repository.LibraryChanges, error) {
	answer, err := l.catalog.Changes(context.Background(), l.cursor, limit)
	if err != nil {
		return nil, err
	}
	for _, a := range answer.Artists {
		l.artists[a.ID] = a
	}
	for _, r := range answer.Releases {
		l.releases[r.ID] = r
	}
	for _, t := range answer.Tracks {
		l.tracks[t.ID] = t
	}
	for _, id := range answer.Deleted.Artists {
		delete(l.artists, id)
	}
	for _, id := range answer.Deleted.Releases {
		delete(l.releases, id)
	}
	for _, id := range answer.Deleted.Tracks {
		delete(l.tracks, id)
	}
	l.cursor = answer.Cursor
	return answer, nil
}

// follow fetches until there is nothing more. It first waits for transactions
// that began before it: other tests share the server, and readers stop before
// the oldest one.
func (l *libraryCopy) follow(t *testing.T, limit int) (rows int) {
	t.Helper()
	var now string
	if err := l.db.QueryRow(`SELECT pg_current_xact_id()::text`).Scan(&now); err != nil {
		t.Fatal(err)
	}
	for deadline := time.Now().Add(time.Minute); ; time.Sleep(5 * time.Millisecond) {
		var over bool
		if err := l.db.QueryRow(`SELECT pg_snapshot_xmin(pg_current_snapshot()) > $1::text::xid8`, now).Scan(&over); err != nil {
			t.Fatal(err)
		}
		if over {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("an old transaction does not end")
		}
	}
	return l.followNow(t, limit)
}

func (l *libraryCopy) followNow(t *testing.T, limit int) (rows int) {
	t.Helper()
	for range 10000 {
		answer, err := l.step(limit)
		if err != nil {
			t.Fatal(err)
		}
		rows += len(answer.Artists) + len(answer.Releases) + len(answer.Tracks) +
			len(answer.Deleted.Artists) + len(answer.Deleted.Releases) + len(answer.Deleted.Tracks)
		if !answer.HasMore {
			return rows
		}
	}
	t.Fatal("the changes never end")
	return 0
}

// check compares the copy with one that is fetched from the beginning.
func (l *libraryCopy) check(t *testing.T, when string) {
	t.Helper()
	fresh := newCopy(l.db)
	fresh.follow(t, 5000)
	if !reflect.DeepEqual(l.artists, fresh.artists) || !reflect.DeepEqual(l.releases, fresh.releases) || !reflect.DeepEqual(l.tracks, fresh.tracks) {
		t.Fatalf("%s: the copy differs: %d/%d artists, %d/%d releases, %d/%d tracks", when,
			len(l.artists), len(fresh.artists), len(l.releases), len(fresh.releases), len(l.tracks), len(fresh.tracks))
	}
}

func TestChangesCopyTheLibrary(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 20, Releases: 60, Tracks: 700})
	// Some tracks have no release, and some no artist at all.
	if _, err := db.Exec(`
		UPDATE tracks SET release_id = NULL WHERE id IN (SELECT id FROM tracks ORDER BY id LIMIT 150);
		UPDATE tracks SET artists_json = '[]' WHERE id IN (SELECT id FROM tracks ORDER BY id DESC LIMIT 5)`); err != nil {
		t.Fatal(err)
	}
	catalog := repository.NewCatalog(db)
	client := newCopy(db)
	client.follow(t, 97)
	if len(client.artists) != 20 || len(client.releases) != 60 || len(client.tracks) != 700 {
		t.Fatalf("copied %d artists, %d releases, %d tracks", len(client.artists), len(client.releases), len(client.tracks))
	}

	// The copy sorts like the server.
	ids := slices.Collect(maps.Keys(client.tracks))
	keys := func(id string) []string {
		track := client.tracks[id]
		return []string{track.AlbumKey, track.ArtistKey, track.ReleaseID, fmt.Sprintf("%05d%05d", track.DiscNumber, track.TrackNumber), id}
	}
	slices.SortFunc(ids, func(a, b string) int { return slices.Compare(keys(a), keys(b)) })
	var listed []string
	for after, more := "", true; more; {
		page, window, err := catalog.TrackWindow(context.Background(), repository.TrackListFilter{Sort: "album", Limit: 100, After: after})
		if err != nil {
			t.Fatal(err)
		}
		for _, track := range page {
			listed = append(listed, track.ID)
			copied := client.tracks[track.ID]
			artists := copied.Artists
			if artists == nil {
				artists = []string{copied.AlbumArtist}
			}
			if copied.Title != track.Title || copied.Album != track.Album || copied.AlbumArtist != track.AlbumArtist || !slices.Equal(artists, track.Artists) ||
				copied.Year != track.Year || int64(copied.DurationMS) != int64(track.DurationMS) || copied.Codec != track.Codec || copied.SizeBytes != track.FileSizeBytes {
				t.Fatalf("the copy says %+v, the list %+v", copied, track)
			}
		}
		after, more = window.Next, window.More
	}
	if !slices.Equal(ids, listed) {
		t.Fatal("the copy has another order than the list")
	}
	if rows := client.follow(t, 5000); rows != 0 {
		t.Fatalf("%d rows although nothing changed", rows)
	}
}

func TestChangesTellEveryChange(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 20, Releases: 60, Tracks: 500})
	client := newCopy(db)
	client.follow(t, 5000)
	for _, change := range []struct {
		sql  string
		rows int
	}{
		{`UPDATE artists SET name = 'New ' || name WHERE id = (SELECT min(id) FROM artists)`, 1},
		{`UPDATE artists SET genres_json = '["Polka"]' WHERE id = (SELECT min(id) FROM artists)`, 1},
		{`UPDATE artists SET updated_at = now()`, 0},
		{`UPDATE releases SET year = 1901 WHERE id = (SELECT min(id) FROM releases)`, 1},
		{`UPDATE releases SET updated_at = now(), track_count = track_count + 1`, 0},
		{`UPDATE tracks SET title = 'New' WHERE id = (SELECT min(id) FROM tracks)`, 1},
		{`UPDATE tracks SET lyrics_state = 'instrumental' WHERE id = (SELECT max(id) FROM tracks)`, 1},
		{`UPDATE tracks SET updated_at = now(), lyrics_checked_at = now()`, 0},
		{`UPDATE files SET size_bytes = 1 WHERE id = (SELECT min(id) FROM files)`, 1},
		{`UPDATE files SET updated_at = now()`, 0},
		{`DELETE FROM files WHERE id = (SELECT max(id) FROM files)`, 1},
		{`INSERT INTO track_overrides (track_id, album) SELECT min(id), 'Corrected' FROM tracks ON CONFLICT (track_id) DO UPDATE SET album = excluded.album`, 1},
		{`DELETE FROM track_overrides WHERE track_id = (SELECT min(id) FROM tracks)`, 1},
		{`DELETE FROM library_covers; INSERT INTO library_covers (kind, entity_id, hash) SELECT 'artists', min(id), repeat('a', 32) FROM artists`, 1},
		{`UPDATE library_covers SET mtime_ns = 5`, 0},
		{`UPDATE library_covers SET hash = repeat('b', 32)`, 1},
		{`DELETE FROM library_covers`, 1},
		{`DELETE FROM tracks WHERE id = (SELECT min(id) FROM tracks)`, 1},
	} {
		if _, err := db.Exec(change.sql); err != nil {
			t.Fatalf("%s: %v", change.sql, err)
		}
		if rows := client.follow(t, 5000); rows != change.rows {
			t.Fatalf("%s: %d rows, want %d", change.sql, rows, change.rows)
		}
		client.check(t, change.sql)
	}
	// Changes that concern others too.
	for _, change := range []string{
		`UPDATE releases SET title = 'Renamed' WHERE id IN (SELECT release_id FROM tracks ORDER BY id LIMIT 3)`,
		`UPDATE releases SET album_artist = 'Somebody' WHERE id IN (SELECT release_id FROM tracks ORDER BY id DESC LIMIT 3)`,
		`DELETE FROM releases WHERE id IN (SELECT release_id FROM tracks ORDER BY id LIMIT 3)`,
		`DELETE FROM artists WHERE id IN (SELECT artist_id FROM tracks ORDER BY id LIMIT 3)`,
	} {
		if _, err := db.Exec(change); err != nil {
			t.Fatalf("%s: %v", change, err)
		}
		client.follow(t, 5000)
		client.check(t, change)
	}
}

// TestChangesDuringTheCopy changes the library while clients copy and follow
// it with small pages, in transactions that overlap, and tidies in between.
func TestChangesDuringTheCopy(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 10, Releases: 40, Tracks: 400})
	catalog := repository.NewCatalog(db)
	var writers sync.WaitGroup
	for worker := range 4 {
		writers.Go(func() {
			random := rand.New(rand.NewPCG(uint64(worker), 7))
			for i := range 60 {
				tx, err := db.Begin()
				if err != nil {
					t.Error(err)
					return
				}
				// Every writer keeps to its own tracks, or they would wait for each other.
				mine := fmt.Sprintf(`SELECT id FROM (SELECT id, row_number() OVER (ORDER BY id) AS n FROM tracks) x WHERE n %% 4 = %d`, worker)
				statement := `UPDATE tracks SET title = $1 WHERE id IN (` + mine + ` ORDER BY random() LIMIT 3)`
				switch random.IntN(10) {
				case 0:
					statement = `UPDATE tracks SET release_id = (SELECT id FROM releases WHERE title <> $1 ORDER BY random() LIMIT 1) WHERE id = (` + mine + ` ORDER BY random() LIMIT 1)`
				case 1:
					statement = `UPDATE releases SET title = $1 WHERE id = (SELECT id FROM (SELECT id, row_number() OVER (ORDER BY id) AS n FROM releases) x WHERE n % 4 = ` + fmt.Sprint(worker) + ` ORDER BY random() LIMIT 1)`
				case 2, 3:
					statement = `DELETE FROM tracks WHERE title <> $1 AND id = (` + mine + ` ORDER BY random() LIMIT 1)`
				}
				if _, err := tx.Exec(statement, fmt.Sprintf("Title %d %d", worker, i)); err != nil {
					_ = tx.Rollback()
					continue
				}
				time.Sleep(time.Duration(random.IntN(8)) * time.Millisecond)
				if random.IntN(6) == 0 {
					err = tx.Rollback()
				} else {
					err = tx.Commit()
				}
				if err != nil {
					t.Error(err)
					return
				}
				if i%20 == 19 {
					if _, err := catalog.TidyChanges(context.Background()); err != nil {
						t.Error(err)
					}
				}
			}
		})
	}
	finished := make(chan struct{})
	go func() { writers.Wait(); close(finished) }()
	client := newCopy(db)
	for running := true; running; {
		select {
		case <-finished:
			running = false
		default:
		}
		if _, err := client.step(7); err != nil {
			t.Fatal(err)
		}
	}
	client.follow(t, 7)
	client.check(t, "after everything")
}

// TestReleaseRenamedWhileATrackArrives: a track that another transaction adds
// to a release while it gets a new name must not take over that name.
func TestReleaseRenamedWhileATrackArrives(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 10, Tracks: 50})
	client := newCopy(db)
	client.follow(t, 5000)
	track, release := dbtest.LibraryID(t, db.DB, "track", 1), dbtest.LibraryID(t, db.DB, "release", 7)
	add, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := add.Exec(`UPDATE tracks SET release_id = $1, album = (SELECT title FROM releases WHERE id = $1) WHERE id = $2`, release, track); err != nil {
		t.Fatal(err)
	}
	rename, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := rename.Exec(`UPDATE releases SET title = 'Renamed' WHERE id = $1`, release); err != nil {
		t.Fatal(err)
	}
	if err := add.Commit(); err != nil {
		t.Fatal(err)
	}
	client.followNow(t, 5000)
	if err := rename.Commit(); err != nil {
		t.Fatal(err)
	}
	client.follow(t, 5000)
	if client.releases[release].Title != "Renamed" || client.tracks[track].Album == "Renamed" {
		t.Fatalf("release %q, album of the track %q", client.releases[release].Title, client.tracks[track].Album)
	}
	client.check(t, "after both")
}

// TestChangesWaitForOlderTransactions: a change that was made first and
// committed last is not skipped.
func TestChangesWaitForOlderTransactions(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 10, Tracks: 50})
	client := newCopy(db)
	client.follow(t, 5000)
	first, second := dbtest.LibraryID(t, db.DB, "track", 1), dbtest.LibraryID(t, db.DB, "track", 2)
	tx, err := db.Begin()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := tx.Exec(`UPDATE tracks SET title = 'slow' WHERE id = $1`, first); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`UPDATE tracks SET title = 'fast' WHERE id = $1`, second); err != nil {
		t.Fatal(err)
	}
	client.followNow(t, 5000)
	if err := tx.Commit(); err != nil {
		t.Fatal(err)
	}
	client.follow(t, 5000)
	if client.tracks[first].Title != "slow" || client.tracks[second].Title != "fast" {
		t.Fatalf("got %q and %q", client.tracks[first].Title, client.tracks[second].Title)
	}
}

func TestTidyChangesKeepsOneEntryEach(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 10, Tracks: 50})
	catalog, ctx := repository.NewCatalog(db), context.Background()
	late, early := newCopy(db), newCopy(db)
	early.follow(t, 5000)
	for i := range 5 {
		if _, err := db.Exec(`UPDATE tracks SET title = $1`, fmt.Sprint("Title ", i)); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := catalog.TidyChanges(ctx); err != nil {
		t.Fatal(err)
	}
	entries := func() (n int) {
		if err := db.QueryRow(`SELECT count(*) FROM library_changes WHERE kind = 3`).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	if n := entries(); n != 50 {
		t.Fatalf("%d entries for 50 tracks", n)
	}
	early.follow(t, 5000)
	early.check(t, "after tidying")
	late.follow(t, 5000)

	// Ninety days later the entries are gone, and so is the early cursor, while
	// one from after them is still good.
	tidied := early.cursor
	if _, err := db.Exec(`UPDATE library_changes SET changed_at = now() - interval '91 days'`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`INSERT INTO artists (id, name, provider, source_id, created_at, updated_at) VALUES ('new', 'New', 'test', 'new', now(), now())`); err != nil {
		t.Fatal(err)
	}
	if _, err := catalog.TidyChanges(ctx); err != nil {
		t.Fatal(err)
	}
	if n := entries(); n != 0 {
		t.Fatalf("%d old entries are left", n)
	}
	if answer, err := catalog.Changes(ctx, tidied, 10); err != nil || len(answer.Artists) != 1 {
		t.Fatalf("a cursor from after the removed entries: %v", err)
	}
}

func expectExpired(t *testing.T, catalog *repository.Catalog, cursor, what string) {
	t.Helper()
	if _, err := catalog.Changes(context.Background(), cursor, 10); apperr.CodeOf(err) != apperr.CodeSyncCursorExpired {
		t.Errorf("%s: %v, want it to be expired", what, err)
	}
}

func TestOldCursorsExpire(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 10, Tracks: 50})
	catalog := repository.NewCatalog(db)
	client, copying := newCopy(db), newCopy(db)
	client.follow(t, 5000)
	if _, err := copying.step(10); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`UPDATE tracks SET title = 'x'; UPDATE library_changes SET changed_at = now() - interval '91 days'`); err != nil {
		t.Fatal(err)
	}
	if _, err := catalog.TidyChanges(context.Background()); err != nil {
		t.Fatal(err)
	}
	expectExpired(t, catalog, client.cursor, "a cursor from before removed entries")
	expectExpired(t, catalog, copying.cursor, "a copy that began before removed entries")
	for _, cursor := range []string{"hello", "!", base64.RawURLEncoding.EncodeToString([]byte(`{"s":"x","k":9}`))} {
		if _, err := catalog.Changes(context.Background(), cursor, 10); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
			t.Errorf("cursor %q: %v", cursor, err)
		}
	}
}

// saved is what a backup has of the sync tables and one track.
type saved struct {
	State, Starts, Changes, Title string
}

func backup(t *testing.T, db *database.DB, track string) (s saved) {
	t.Helper()
	if err := db.QueryRow(`SELECT (SELECT json_agg(s)::text FROM library_sync_state s), (SELECT json_agg(s)::text FROM library_sync_starts s),
		COALESCE((SELECT json_agg(c)::text FROM library_changes c), '[]'), (SELECT title FROM tracks WHERE id = $1)`, track).Scan(&s.State, &s.Starts, &s.Changes, &s.Title); err != nil {
		t.Fatal(err)
	}
	return s
}

// restore puts a backup back. shift is the distance of its transaction ids to
// those of this server: a database of another server has others.
func restore(t *testing.T, db *database.DB, track string, s saved, shift int64) {
	t.Helper()
	for _, step := range []struct {
		sql  string
		args []any
	}{
		{`UPDATE tracks SET title = $2 WHERE id = $1`, []any{track, s.Title}},
		{`TRUNCATE library_sync_state, library_sync_starts, library_changes`, nil},
		{`INSERT INTO library_sync_state SELECT * FROM json_populate_recordset(NULL::library_sync_state, $1::json)`, []any{s.State}},
		{`UPDATE library_sync_state SET horizon = horizon + $1`, []any{shift}},
		{`INSERT INTO library_sync_starts OVERRIDING SYSTEM VALUE SELECT * FROM json_populate_recordset(NULL::library_sync_starts, $1::json)`, []any{s.Starts}},
		{`INSERT INTO library_changes SELECT xid + $2, kind, id, changed_at FROM json_populate_recordset(NULL::library_changes, $1::json)`, []any{s.Changes, shift}},
	} {
		if _, err := db.Exec(step.sql, step.args...); err != nil {
			t.Fatalf("%s: %v", step.sql, err)
		}
	}
}

func shiftCursor(t *testing.T, cursor string, shift int64) string {
	t.Helper()
	raw, err := base64.RawURLEncoding.DecodeString(cursor)
	if err != nil {
		t.Fatal(err)
	}
	var c map[string]any
	if err := json.Unmarshal(raw, &c); err != nil {
		t.Fatal(err)
	}
	c["x"] = int64(c["x"].(float64)) + shift
	raw, _ = json.Marshal(c)
	return base64.RawURLEncoding.EncodeToString(raw)
}

// TestChangesAfterARestore: a client that knows more than a restored backup
// must start over, one that does not goes on, also when the backup moved to a
// PostgreSQL server whose transaction ids are far behind.
func TestChangesAfterARestore(t *testing.T) {
	for name, shift := range map[string]int64{"the same server": 0, "another server": 5_000_000_000} {
		t.Run(name, func(t *testing.T) {
			db := dbtest.Open(t)
			dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 10, Tracks: 50})
			catalog, ctx := repository.NewCatalog(db), context.Background()
			if err := catalog.StartChanges(ctx); err != nil {
				t.Fatal(err)
			}
			track := dbtest.LibraryID(t, db.DB, "track", 1)
			before, after := newCopy(db), newCopy(db)
			before.follow(t, 5000)
			after.follow(t, 5000)
			kept := backup(t, db, track)
			if _, err := db.Exec(`UPDATE tracks SET title = 'lost again' WHERE id = $1`, track); err != nil {
				t.Fatal(err)
			}
			after.follow(t, 5000)

			restore(t, db, track, kept, shift)
			if err := catalog.StartChanges(ctx); err != nil {
				t.Fatal(err)
			}
			before.cursor, after.cursor = shiftCursor(t, before.cursor, shift), shiftCursor(t, after.cursor, shift)
			// Others fetch meanwhile, so the restored server counts on.
			for range 5 {
				newCopy(db).follow(t, 5000)
			}
			expectExpired(t, catalog, after.cursor, "a client that saw what the backup does not have")
			if _, err := db.Exec(`UPDATE tracks SET title = 'after the restore' WHERE id = $1`, track); err != nil {
				t.Fatal(err)
			}
			before.follow(t, 5000)
			before.check(t, "a client from before the backup")
			if before.tracks[track].Title != "after the restore" {
				t.Fatalf("title %q", before.tracks[track].Title)
			}

			// A plain restart changes nothing.
			if err := catalog.StartChanges(ctx); err != nil {
				t.Fatal(err)
			}
			if rows := before.follow(t, 5000); rows != 0 {
				t.Fatalf("%d rows after a restart", rows)
			}
		})
	}
}
