package handlers

import (
	"bytes"
	"compress/gzip"
	"context"
	"encoding/json"
	"fmt"
	"image"
	"image/color"
	"image/jpeg"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/api/middleware"
	"ytdm/backend/internal/auth"
	coverservice "ytdm/backend/internal/covers"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
	"ytdm/backend/internal/storage"
)

// libraryTimeLimit is the server time a list or a search may take on the
// target library. It is enforced only at that size and without the race
// detector; the ordinary run uses a small library and checks the answers.
const libraryTimeLimit = 100 * time.Millisecond

// scaleRequest is one measured request. overLimit marks a request that is
// known to miss the limit: it is reported, not failed. Remove the mark with the
// change that makes the request fast, so that it stays fast.
type scaleRequest struct {
	name, path string
	overLimit  bool
}

// TestLibraryResponseTimes sends the requests of the library pages to the
// real handlers on the synthetic library and logs median and slowest server
// time of each (docs/development.md, "Measuring response times").
func TestLibraryResponseTimes(t *testing.T) {
	if testing.Short() {
		t.Skip("library scale test")
	}
	size := dbtest.LibraryScale(t)
	db := dbtest.Open(t)
	started := time.Now()
	dbtest.SeedLibrary(t, db.DB, size)
	t.Logf("library of %d tracks, %d releases and %d artists built in %v", size.Tracks, size.Releases, size.Artists, time.Since(started).Round(time.Millisecond))

	ctx := context.Background()
	if _, err := db.ExecContext(ctx, `INSERT INTO users(id,username,password_hash,role,enabled,created_at,updated_at) VALUES('scale_u','scale_u','hash','user',true,now(),now())`); err != nil {
		t.Fatal(err)
	}
	if _, err := db.ExecContext(ctx, `INSERT INTO favorite_tracks(user_id,track_id,created_at) SELECT 'scale_u', id, now() FROM tracks ORDER BY id LIMIT 1000`); err != nil {
		t.Fatal(err)
	}

	root := t.TempDir()
	lib, err := storage.NewLibrary(root)
	if err != nil {
		t.Fatal(err)
	}
	const covers = 24
	writeScaleCovers(t, db.DB, root, covers)

	h := NewForTest(Deps{Catalog: repository.NewCatalog(db), Files: repository.NewFiles(db), Library: lib,
		Covers: coverservice.New(coverservice.Options{Store: repository.NewCatalog(db), LibraryRoot: root, CacheDir: t.TempDir()})})
	router := chi.NewRouter()
	router.Use(func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			next.ServeHTTP(w, r.WithContext(middleware.ContextWithUser(r.Context(), &auth.User{ID: "scale_u", Enabled: true})))
		})
	})
	router.Route("/api/v1/library", func(lib chi.Router) {
		lib.Get("/search", h.LibrarySearch)
		lib.Get("/changes", h.LibraryChanges)
		lib.Get("/genres", h.LibraryGenres)
		lib.Get("/artists", h.LibraryArtists)
		lib.Get("/releases", h.LibraryReleases)
		lib.Get("/tracks", h.LibraryTracks)
		for _, kind := range []string{"artists", "releases", "tracks"} {
			lib.Get("/index/"+kind, h.LibraryListIndex(kind))
			lib.Get("/"+kind+"/{id}/artwork", h.LibraryArtwork(kind))
		}
		lib.Get("/releases/{id}/cover/{size}", h.LibraryCover("releases"))
	})

	lastPage := func(rows, limit int) int { return max(0, rows-limit) }
	requests := []scaleRequest{
		{"artists by name", "/artists?limit=24", false},
		{"artists by name, last page", fmt.Sprintf("/artists?limit=24&offset=%d", lastPage(size.Artists, 24)), false},
		{"artists by release count", "/artists?limit=24&sort=release_count", false},
		{"artists, search", "/artists?limit=24&q=bra", false},
		{"releases by date", "/releases?limit=24", false},
		{"releases by title", "/releases?limit=24&sort=title", false},
		{"releases by title, last page", fmt.Sprintf("/releases?limit=24&sort=title&offset=%d", lastPage(size.Releases, 24)), false},
		{"releases by artist", "/releases?limit=24&sort=artist", false},
		{"releases by year", "/releases?limit=24&sort=year", false},
		{"releases with tracks, albums", "/releases?limit=24&in_library=true&release_type=album", false},
		{"releases, genre", "/releases?limit=24&genre=Jazz", false},
		{"releases, search", "/releases?limit=24&q=bra", false},
		{"tracks by date", "/tracks?limit=50", false},
		{"tracks by title", "/tracks?limit=50&sort=title", false},
		{"tracks by title, middle", fmt.Sprintf("/tracks?limit=50&sort=title&offset=%d", size.Tracks/2), false},
		{"tracks by title, last page", fmt.Sprintf("/tracks?limit=50&sort=title&offset=%d", lastPage(size.Tracks, 50)), false},
		{"tracks by artist", "/tracks?limit=50&sort=artist", false},
		{"tracks by album", "/tracks?limit=50&sort=album", false},
		{"tracks by year", "/tracks?limit=50&sort=year", false},
		{"tracks by duration", "/tracks?limit=50&sort=duration", false},
		{"tracks, genre", "/tracks?limit=50&genre=Jazz", false},
		{"tracks, favourites", "/tracks?limit=50&favorite=true", false},
		{"tracks, search, common", "/tracks?limit=50&q=bra&sort=relevance", false},
		{"tracks, search, rare", "/tracks?limit=50&q=motörhead&sort=relevance", false},
		{"search, common", "/search?q=bra&limit=5&lyrics=false", false},
		{"search, two letters", "/search?q=br&limit=5&lyrics=false", false},
		{"search, rare", "/search?q=motörhead&limit=5&lyrics=false", false},
		{"search, nothing found", "/search?q=qqqzzz&limit=5&lyrics=false", false},
		{"genres", "/genres", false},
		{"index, artists by name", "/index/artists", false},
		{"index, releases by title", "/index/releases?sort=title", false},
		{"index, releases by date", "/index/releases", false},
		{"index, tracks by title", "/index/tracks?sort=title", true},
		{"index, tracks by artist", "/index/tracks?sort=artist", true},
		{"index, tracks by date", "/index/tracks", true},
		{"index, tracks, genre", "/index/tracks?sort=title&genre=Jazz", false},
		{"index, tracks, search", "/index/tracks?sort=title&q=bra", false},
	}

	// The same places as above, but by position.
	for _, window := range []struct{ name, path string }{
		{"window, releases by title", "/releases?limit=24&sort=title"},
		{"window, releases by year", "/releases?limit=24&sort=year"},
		{"window, tracks by title", "/tracks?limit=50&sort=title"},
		{"window, tracks by artist", "/tracks?limit=50&sort=artist"},
		{"window, tracks by date", "/tracks?limit=50&sort=recent"},
		{"window, tracks, genre", "/tracks?limit=50&sort=title&genre=Jazz"},
		{"window, tracks, search", "/tracks?limit=50&sort=title&q=bra"},
	} {
		requests = append(requests, scaleRequest{window.name + ", start", window.path + "&after=", false})
		kind, query, _ := strings.Cut(window.path, "?")
		rec := httptest.NewRecorder()
		router.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/api/v1/library/index"+kind+"?"+query, nil))
		var index struct{ Data repository.ListIndex }
		if err := json.Unmarshal(rec.Body.Bytes(), &index); err != nil || rec.Code != http.StatusOK {
			t.Fatalf("%s: status %d: %v", window.name, rec.Code, err)
		}
		if n := len(index.Data.Positions); n > 0 {
			requests = append(requests, scaleRequest{window.name + ", middle", window.path + "&offset=990&after=" + index.Data.Positions[n/2], false},
				scaleRequest{window.name + ", end", window.path + "&after=" + index.Data.Positions[n-1], false})
		}
	}

	const rounds = 7
	lines := []string{"", "| Request | Median ms | Slowest ms | Answer KiB |", "| :--- | ---: | ---: | ---: |"}
	measure := func(name, path string) time.Duration {
		t.Helper()
		times, bytesSent := make([]time.Duration, 0, rounds), 0
		for range rounds {
			req := httptest.NewRequest(http.MethodGet, "/api/v1/library"+path, nil)
			rec := httptest.NewRecorder()
			t0 := time.Now()
			router.ServeHTTP(rec, req)
			times = append(times, time.Since(t0))
			bytesSent = rec.Body.Len()
			if rec.Code != http.StatusOK {
				t.Errorf("%s: status %d: %.200s", name, rec.Code, rec.Body.String())
				return 0
			}
		}
		slices.Sort(times)
		lines = append(lines, fmt.Sprintf("| %s | %.1f | %.1f | %.1f |", name,
			float64(times[rounds/2].Microseconds())/1000, float64(times[rounds-1].Microseconds())/1000, float64(bytesSent)/1024))
		return times[rounds/2]
	}
	enforce := size.Full() && !raceEnabled
	for _, r := range requests {
		median := measure(r.name, r.path)
		switch {
		case !enforce:
		case median > libraryTimeLimit && !r.overLimit:
			t.Errorf("%s took %v, want at most %v", r.name, median, libraryTimeLimit)
		case median <= libraryTimeLimit && r.overLimit:
			t.Logf("%s meets the limit now (%v): remove its overLimit mark", r.name, median)
		}
	}
	for _, kind := range []string{"release", "artist", "track"} {
		path := "/" + kind + "s/" + scaleCoverOwner(t, db.DB, kind) + "/artwork"
		measure("cover by "+kind, path)
	}
	var uploaded string
	if err := db.QueryRowContext(t.Context(), `SELECT min(entity_id) FROM library_artwork WHERE kind = 'releases'`).Scan(&uploaded); err != nil {
		t.Fatal(err)
	}
	measure("cover, uploaded", "/releases/"+uploaded+"/artwork")
	// A cover is converted once; after that its address has a hash.
	for i, size := range coverservice.Sizes {
		path := fmt.Sprintf("/releases/%s/cover/%d", dbtest.LibraryID(t, db.DB, "release", 2+i), size)
		rec := httptest.NewRecorder()
		t0 := time.Now()
		router.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/api/v1/library"+path, nil))
		if rec.Code != http.StatusOK {
			t.Fatalf("small cover: status %d: %.200s", rec.Code, rec.Body.String())
		}
		lines = append(lines, fmt.Sprintf("| cover, %d px, first time | %.1f | | %.1f |", size, float64(time.Since(t0).Microseconds())/1000, float64(rec.Body.Len())/1024))
		hash, _, _ := strings.Cut(strings.Trim(rec.Header().Get("ETag"), `"`), "-")
		measure(fmt.Sprintf("cover, %d px", size), path+"?v="+hash)
	}

	// A whole copy of the library, then only what changed.
	cursor, pages, plain, zipped, copied := "", 0, 0, 0, time.Duration(0)
	var slowest time.Duration
	for more := true; more; pages++ {
		req := httptest.NewRequest(http.MethodGet, "/api/v1/library/changes?limit=5000&cursor="+cursor, nil)
		req.Header.Set("Accept-Encoding", "gzip")
		rec := httptest.NewRecorder()
		t0 := time.Now()
		router.ServeHTTP(rec, req)
		took := time.Since(t0)
		copied, slowest, zipped = copied+took, max(slowest, took), zipped+rec.Body.Len()
		unzipped, err := gzip.NewReader(rec.Body)
		if err != nil {
			t.Fatalf("copy: status %d: %v", rec.Code, err)
		}
		body, err := io.ReadAll(unzipped)
		if err != nil {
			t.Fatal(err)
		}
		plain += len(body)
		var answer struct {
			Meta struct {
				Cursor  string `json:"cursor"`
				HasMore bool   `json:"has_more"`
			} `json:"meta"`
		}
		if err := json.Unmarshal(body, &answer); err != nil || rec.Code != http.StatusOK {
			t.Fatalf("copy: status %d: %v", rec.Code, err)
		}
		cursor, more = answer.Meta.Cursor, answer.Meta.HasMore
	}
	lines = append(lines, fmt.Sprintf("| whole copy, %d pages (together, slowest) | %d | %d | %d, zipped %d |", pages, copied.Milliseconds(), slowest.Milliseconds(), plain/1024, zipped/1024))
	measure("changes, none", "/changes?cursor="+cursor)
	if _, err := db.Exec(`UPDATE tracks SET title = title || '.' WHERE id IN (SELECT id FROM tracks ORDER BY id LIMIT 1000)`); err != nil {
		t.Fatal(err)
	}
	measure("changes, 1,000 tracks", "/changes?cursor="+cursor)
	t.Log(strings.Join(lines, "\n"))
}

// scaleCoverOwner returns an entity whose release has a cover on disk.
func scaleCoverOwner(t *testing.T, db dbtest.Queryer, kind string) string {
	t.Helper()
	release := dbtest.LibraryID(t, db, "release", 1)
	column := map[string]string{"release": "release_id", "artist": "artist_id", "track": "id"}[kind]
	var id string
	if err := db.QueryRow(`SELECT `+column+` FROM tracks WHERE release_id = $1 ORDER BY track_number LIMIT 1`, release).Scan(&id); err != nil {
		t.Fatal(err)
	}
	var uploaded bool
	if err := db.QueryRow(`SELECT EXISTS (SELECT 1 FROM library_artwork WHERE entity_id = $1)`, id).Scan(&uploaded); err != nil || uploaded {
		t.Fatalf("the %s must show a cover from the disk, uploaded=%v err=%v", kind, uploaded, err)
	}
	return id
}

// writeScaleCovers puts a cover of 1200 by 1200 pixels, the size providers
// deliver, next to the files of the first n releases.
func writeScaleCovers(t *testing.T, db dbtest.Queryer, root string, n int) {
	t.Helper()
	img := image.NewRGBA(image.Rect(0, 0, 1200, 1200))
	for y := range 1200 {
		for x := range 1200 {
			grain := uint8((x*7919 ^ y*104729) % 23)
			img.Set(x, y, color.RGBA{uint8(x/6) + grain, uint8(y/6) + grain, uint8((x+y)/12) + grain, 255})
		}
	}
	var cover bytes.Buffer
	if err := jpeg.Encode(&cover, img, &jpeg.Options{Quality: 90}); err != nil {
		t.Fatal(err)
	}
	write := func(release string) {
		rows, err := db.Query(`SELECT DISTINCT regexp_replace(f.path, '/[^/]+$', '') FROM files f JOIN tracks t ON t.id = f.track_id WHERE t.release_id = $1`, release)
		if err != nil {
			t.Fatal(err)
		}
		defer rows.Close()
		for rows.Next() {
			var dir string
			if err := rows.Scan(&dir); err != nil {
				t.Fatal(err)
			}
			dir = filepath.Join(root, filepath.FromSlash(dir))
			if err := os.MkdirAll(dir, 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.WriteFile(filepath.Join(dir, "cover.jpg"), cover.Bytes(), 0o644); err != nil {
				t.Fatal(err)
			}
		}
		if err := rows.Err(); err != nil {
			t.Fatal(err)
		}
	}
	for i := 1; i <= n; i++ {
		write(dbtest.LibraryID(t, db, "release", i))
	}
}
