package repository_test

import (
	"context"
	"encoding/base64"
	"fmt"
	"maps"
	"slices"
	"strings"
	"testing"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
)

// listView is one way to look at one of the three lists, by ids.
type listView struct {
	name   string
	offset func(limit, offset int) ([]string, int, error)
	window func(after string, limit, skip int) ([]string, repository.Window, error)
	index  func() (*repository.ListIndex, error)
}

func listViews(catalog *repository.Catalog, userID string) []listView {
	ctx := context.Background()
	var views []listView
	for _, order := range []string{"asc", "desc"} {
		for _, f := range []repository.TrackListFilter{
			{Sort: "recent"}, {Sort: "title"}, {Sort: "artist"}, {Sort: "album"}, {Sort: "year"}, {Sort: "duration"}, {Sort: "track_number"},
			{Sort: "relevance", Query: "a"}, {Sort: "title", Query: "e"}, {Sort: "title", LyricsState: "available_synced"},
			{Sort: "artist", FavoriteOnly: true, UserID: userID}, {Sort: "title", Genre: "Jazz"}, {Sort: "title", Year: 1999},
		} {
			f.Order = order
			views = append(views, listView{
				name: fmt.Sprintf("tracks %+v", f),
				offset: func(limit, offset int) ([]string, int, error) {
					f.Limit, f.Offset = limit, offset
					items, total, err := catalog.ListTracksFiltered(ctx, f)
					ids := []string{}
					for _, item := range items {
						ids = append(ids, item.ID)
					}
					return ids, total, err
				},
				window: func(after string, limit, skip int) ([]string, repository.Window, error) {
					f.Limit, f.Offset, f.After = limit, skip, after
					items, window, err := catalog.TrackWindow(ctx, f)
					ids := []string{}
					for _, item := range items {
						ids = append(ids, item.ID)
					}
					return ids, window, err
				},
				index: func() (*repository.ListIndex, error) { return catalog.TrackListIndex(ctx, f) },
			})
		}
		for _, f := range []repository.ReleaseListFilter{
			{Sort: "recent"}, {Sort: "title"}, {Sort: "artist"}, {Sort: "year"}, {Sort: "title", InLibrary: true}, {Sort: "title", Query: "a"}, {Sort: "year", ReleaseType: "album"},
		} {
			f.Order = order
			views = append(views, listView{
				name: fmt.Sprintf("releases %+v", f),
				offset: func(limit, offset int) ([]string, int, error) {
					f.Limit, f.Offset = limit, offset
					items, total, err := catalog.ListReleasesFiltered(ctx, f)
					ids := []string{}
					for _, item := range items {
						ids = append(ids, item.ID)
					}
					return ids, total, err
				},
				window: func(after string, limit, skip int) ([]string, repository.Window, error) {
					f.Limit, f.Offset, f.After = limit, skip, after
					items, window, err := catalog.ReleaseWindow(ctx, f)
					ids := []string{}
					for _, item := range items {
						ids = append(ids, item.ID)
					}
					return ids, window, err
				},
				index: func() (*repository.ListIndex, error) { return catalog.ReleaseListIndex(ctx, f) },
			})
		}
		for _, f := range []repository.ArtistListFilter{{Sort: "name"}, {Sort: "recent"}, {Sort: "release_count"}, {Sort: "name", Query: "a"}} {
			f.Order = order
			views = append(views, listView{
				name: fmt.Sprintf("artists %+v", f),
				offset: func(limit, offset int) ([]string, int, error) {
					f.Limit, f.Offset = limit, offset
					items, total, err := catalog.ListArtistsFiltered(ctx, f)
					ids := []string{}
					for _, item := range items {
						ids = append(ids, item.ID)
					}
					return ids, total, err
				},
				window: func(after string, limit, skip int) ([]string, repository.Window, error) {
					f.Limit, f.Offset, f.After = limit, skip, after
					items, window, err := catalog.ArtistWindow(ctx, f)
					ids := []string{}
					for _, item := range items {
						ids = append(ids, item.ID)
					}
					return ids, window, err
				},
				index: func() (*repository.ListIndex, error) { return catalog.ArtistListIndex(ctx, f) },
			})
		}
	}
	return views
}

// TestWindowsOffsetsAndIndexAgree walks through every list both ways. Each must
// show every row once and in the same order, and the index must lead to it.
func TestWindowsOffsetsAndIndexAgree(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 60, Releases: 260, Tracks: 2300})
	const userID = "u1"
	if _, err := db.Exec(`
		INSERT INTO users (id, username, password_hash, role, enabled, created_at, updated_at) VALUES ('u1', 'fixture', 'hash', 'user', true, now(), now());
		INSERT INTO favorite_tracks (user_id, track_id, created_at) SELECT 'u1', id, now() FROM tracks WHERE track_number % 3 = 0`); err != nil {
		t.Fatal(err)
	}
	long := 0
	for _, view := range listViews(repository.NewCatalog(db), userID) {
		t.Run(view.name, func(t *testing.T) {
			var paged []string
			for {
				ids, total, err := view.offset(100, len(paged))
				if err != nil {
					t.Fatal(err)
				}
				paged = append(paged, ids...)
				if len(ids) == 0 || len(paged) == total {
					break
				}
			}
			if len(paged) == 0 {
				t.Fatal("the list is empty, so it shows nothing")
			}
			var walked []string
			for after, more := "", true; more; {
				ids, window, err := view.window(after, 89, 0)
				if err != nil {
					t.Fatal(err)
				}
				walked = append(walked, ids...)
				after, more = window.Next, window.More
			}
			if !slices.Equal(paged, walked) {
				t.Fatalf("%d rows by offset, %d by position, or another order", len(paged), len(walked))
			}

			index, err := view.index()
			if err != nil {
				t.Fatal(err)
			}
			if index.Total != len(paged) || len(index.Positions) != len(paged)/index.Step {
				t.Fatalf("total %d and %d positions for %d rows", index.Total, len(index.Positions), len(paged))
			}
			for i, position := range index.Positions {
				long++
				start := (i+1)*index.Step + 17
				ids, _, err := view.window(position, 5, 17)
				if err != nil {
					t.Fatal(err)
				}
				if want := paged[min(start, len(paged)):min(start+5, len(paged))]; !slices.Equal(ids, want) {
					t.Fatalf("behind position %d: %v, want %v", i, ids, want)
				}
			}
			rows := 0
			for i, letter := range index.Letters {
				if letter.Start != rows || letter.Count < 1 || (i > 0 && letter.Letter == index.Letters[i-1].Letter) {
					t.Fatalf("letters do not follow each other: %+v", index.Letters)
				}
				rows += letter.Count
			}
			if named := strings.Contains(view.name, "Sort:title") || strings.Contains(view.name, "Sort:name") || strings.Contains(view.name, "Sort:artist") || strings.Contains(view.name, "Sort:album"); named != (rows == len(paged)) {
				t.Fatalf("letters cover %d of %d rows", rows, len(paged))
			}
		})
	}
	if long == 0 {
		t.Fatal("no list was long enough to have a position")
	}
}

// TestWindowIgnoresWhatHappensBeforeIt: rows added or removed before the
// position neither repeat nor hide rows behind it.
func TestWindowIgnoresWhatHappensBeforeIt(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 20, Tracks: 150})
	catalog, ctx := repository.NewCatalog(db), context.Background()
	all, _, err := catalog.ListTracksFiltered(ctx, repository.TrackListFilter{Sort: "title", Limit: 100})
	if err != nil {
		t.Fatal(err)
	}
	_, window, err := catalog.TrackWindow(ctx, repository.TrackListFilter{Sort: "title", Limit: 20})
	if err != nil {
		t.Fatal(err)
	}
	// The row the position names may go as well.
	if _, err := db.Exec(`DELETE FROM tracks WHERE id = ANY($1)`, []string{all[0].ID, all[7].ID, all[19].ID}); err != nil {
		t.Fatal(err)
	}
	next, _, err := catalog.TrackWindow(ctx, repository.TrackListFilter{Sort: "title", Limit: 20, After: window.Next})
	if err != nil {
		t.Fatal(err)
	}
	for i, track := range next {
		if track.ID != all[20+i].ID {
			t.Fatalf("row %d is %q, want %q", 20+i, track.Title, all[20+i].Title)
		}
	}
}

// TestIndexLettersFitTheNames compares the groups with the keys themselves.
func TestIndexLettersFitTheNames(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 60, Releases: 260, Tracks: 2300})
	if _, err := db.Exec(`UPDATE tracks SET title = CASE track_number % 4 WHEN 1 THEN '東京' WHEN 2 THEN '99 Luftballons' WHEN 3 THEN '!!!' ELSE title END WHERE release_id IN (SELECT id FROM releases ORDER BY id LIMIT 20)`); err != nil {
		t.Fatal(err)
	}
	index, err := repository.NewCatalog(db).TrackListIndex(context.Background(), repository.TrackListFilter{Sort: "title"})
	if err != nil {
		t.Fatal(err)
	}
	want := map[string]int{}
	rows, err := db.Query(`SELECT CASE WHEN title_key ~ '^[a-z]' THEN upper(left(title_key, 1)) WHEN title_key = '' OR title_key ~ '^[ 0-9]' THEN '#' ELSE '…' END, count(*)
		FROM track_index GROUP BY 1`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	for rows.Next() {
		var letter string
		var count int
		if err := rows.Scan(&letter, &count); err != nil {
			t.Fatal(err)
		}
		want[letter] = count
	}
	got := map[string]int{}
	for _, letter := range index.Letters {
		got[letter.Letter] = letter.Count
	}
	if !maps.Equal(got, want) || got["#"] == 0 || got["…"] == 0 {
		t.Fatalf("letters %v, want %v", got, want)
	}
}

// TestAlbumsWithTheSameNameStayApart: two releases with the same title and
// artist are listed one after the other, not track by track.
func TestAlbumsWithTheSameNameStayApart(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 20, Tracks: 300})
	if _, err := db.Exec(`
		UPDATE releases SET title = 'Greatest Hits', album_artist = 'Various Artists';
		UPDATE tracks SET album = 'Greatest Hits', album_artist = 'Various Artists';
		DELETE FROM track_overrides`); err != nil {
		t.Fatal(err)
	}
	seen, last := map[string]bool{}, ""
	for after, more := "", true; more; {
		tracks, window, err := repository.NewCatalog(db).TrackWindow(context.Background(), repository.TrackListFilter{Sort: "album", Limit: 100, After: after})
		if err != nil {
			t.Fatal(err)
		}
		for _, track := range tracks {
			if track.ReleaseID != last && seen[track.ReleaseID] {
				t.Fatalf("release %s is listed in two places", track.ReleaseID)
			}
			last = track.ReleaseID
			seen[last] = true
		}
		after, more = window.Next, window.More
	}
	if len(seen) < 10 {
		t.Fatalf("only %d releases in the list", len(seen))
	}
}

func TestWindowRefusesForeignPositions(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 20, Tracks: 150})
	catalog, ctx := repository.NewCatalog(db), context.Background()
	_, window, err := catalog.TrackWindow(ctx, repository.TrackListFilter{Sort: "title", Order: "asc", Limit: 20})
	if err != nil {
		t.Fatal(err)
	}
	_, ranked, err := catalog.TrackWindow(ctx, repository.TrackListFilter{Sort: "relevance", Query: "a", Limit: 20})
	if err != nil || ranked.Next == "" {
		t.Fatalf("no position by relevance: %v", err)
	}
	if _, _, err := catalog.TrackWindow(ctx, repository.TrackListFilter{Sort: "relevance", Query: " A ", Limit: 20, After: ranked.Next}); err != nil {
		t.Fatalf("the same search: %v", err)
	}
	encode := func(s string) string { return base64.RawURLEncoding.EncodeToString([]byte(s)) }
	for name, filter := range map[string]repository.TrackListFilter{
		"another sort":      {Sort: "artist", After: window.Next},
		"another direction": {Sort: "title", Order: "desc", After: window.Next},
		"another rank":      {Sort: "relevance", Query: "a", Order: "desc", After: ranked.Next},
		"another search":    {Sort: "relevance", Query: "e", After: ranked.Next},
		"not a position":    {Sort: "title", After: "abc!"},
		"no JSON":           {Sort: "title", After: encode("hello")},
		"too few values":    {Sort: "title", After: encode(`{"s":"title","k":["x"]}`)},
		"a zero byte":       {Sort: "title", After: encode(`{"s":"title","k":["a\u0000","x"]}`)},
		"no number":         {Sort: "year", After: encode(`{"s":"year","d":true,"k":["1; DROP TABLE tracks","a","x"]}`)},
		"a huge time":       {Sort: "recent", After: encode(`{"s":"recent","d":true,"k":["9223372036854775807","x"]}`)},
	} {
		if _, _, err := catalog.TrackWindow(ctx, filter); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
			t.Errorf("%s: %v, want a refusal", name, err)
		}
	}
	// A huge number is valid and simply has nothing behind or everything.
	if items, _, err := catalog.TrackWindow(ctx, repository.TrackListFilter{Sort: "year", After: encode(`{"s":"year","d":true,"k":["-9223372036854775808","a","x"]}`)}); err != nil || len(items) != 0 {
		t.Errorf("a huge number: %d rows, %v", len(items), err)
	}
}
