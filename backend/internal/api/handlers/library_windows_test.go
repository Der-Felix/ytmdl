package handlers_test

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/api/handlers"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
)

// TestLibraryListsByPosition checks the shape of both kinds of answers: old
// clients need meta.total, and a list read by position never has one.
func TestLibraryListsByPosition(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 30, Releases: 60, Tracks: 1200})
	h := handlers.New(handlers.Dependencies{Catalog: repository.NewCatalog(db)})
	router := chi.NewRouter()
	router.Get("/artists", h.LibraryArtists)
	router.Get("/releases", h.LibraryReleases)
	router.Get("/tracks", h.LibraryTracks)
	router.Get("/index/tracks", h.LibraryListIndex("tracks"))

	type answer struct {
		Data []struct{ ID string }
		Meta map[string]any
	}
	get := func(path string, want int, into any) {
		t.Helper()
		rec := httptest.NewRecorder()
		router.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, path, nil))
		if rec.Code != want {
			t.Fatalf("%s: status %d: %s", path, rec.Code, rec.Body)
		}
		if into != nil {
			if err := json.Unmarshal(rec.Body.Bytes(), into); err != nil {
				t.Fatal(err)
			}
		}
	}
	for _, list := range []string{"/artists?limit=5", "/releases?limit=5", "/tracks?limit=5"} {
		var old, first, second answer
		get(list+"&offset=5", http.StatusOK, &old)
		if old.Meta["total"] == nil || old.Meta["offset"] != 5.0 || old.Meta["limit"] != 5.0 || old.Meta["count"] != 5.0 || old.Meta["next"] != nil {
			t.Fatalf("%s by offset: meta %v", list, old.Meta)
		}
		get(list+"&after=", http.StatusOK, &first)
		if _, counted := first.Meta["total"]; counted || first.Meta["has_more"] != true || first.Meta["next"] == nil {
			t.Fatalf("%s by position: meta %v", list, first.Meta)
		}
		get(list+"&after="+first.Meta["next"].(string), http.StatusOK, &second)
		if len(second.Data) != 5 {
			t.Fatalf("%s: %d rows on the second page", list, len(second.Data))
		}
		for i := range second.Data {
			if second.Data[i] != old.Data[i] {
				t.Fatalf("%s: the second page differs from the one by offset", list)
			}
		}
	}

	// Open the list at row 1100, as docs/api.md describes it.
	var index struct{ Data repository.ListIndex }
	get("/index/tracks?sort=title", http.StatusOK, &index)
	if index.Data.Total != 1200 || index.Data.Step != 1000 || len(index.Data.Positions) != 1 || len(index.Data.Letters) == 0 {
		t.Fatalf("index: %+v", index.Data)
	}
	var old, jumped answer
	get("/tracks?sort=title&limit=3&offset=1100", http.StatusOK, &old)
	get("/tracks?sort=title&limit=3&offset=100&after="+index.Data.Positions[0], http.StatusOK, &jumped)
	if len(jumped.Data) != 3 || jumped.Data[0] != old.Data[0] {
		t.Fatalf("row 1100 is %v, want %v", jumped.Data, old.Data)
	}

	get("/tracks?after=&offset=1000", http.StatusBadRequest, nil)
	get("/tracks?after=nonsense", http.StatusBadRequest, nil)
	get("/tracks?sort=artist&after="+index.Data.Positions[0], http.StatusBadRequest, nil)
	get("/index/tracks?sort=nonsense", http.StatusBadRequest, nil)
}
