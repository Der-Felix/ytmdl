package handlers_test

import (
	"compress/gzip"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"testing"

	"ytdm/backend/internal/api/handlers"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
)

func TestLibraryChangesAnswer(t *testing.T) {
	db := dbtest.Open(t)
	dbtest.SeedLibrary(t, db.DB, dbtest.LibrarySize{Artists: 5, Releases: 10, Tracks: 100})
	h := handlers.NewForTest(handlers.Deps{Catalog: repository.NewCatalog(db)})
	get := func(query, encoding string) *httptest.ResponseRecorder {
		t.Helper()
		req := httptest.NewRequest(http.MethodGet, "/library/changes?"+query, nil)
		if encoding != "" {
			req.Header.Set("Accept-Encoding", encoding)
		}
		rec := httptest.NewRecorder()
		h.LibraryChanges(rec, req)
		return rec
	}
	type answer struct {
		Data struct {
			Artists, Releases, Tracks []map[string]any
			Deleted                   struct{ Artists, Releases, Tracks []string }
		}
		Meta struct {
			Cursor  string
			HasMore bool `json:"has_more"`
			Full    bool
		}
		Error struct{ Code string }
	}
	read := func(rec *httptest.ResponseRecorder, body io.Reader, status int) (a answer) {
		t.Helper()
		if rec.Code != status {
			t.Fatalf("status %d: %s", rec.Code, rec.Body)
		}
		if err := json.NewDecoder(body).Decode(&a); err != nil {
			t.Fatal(err)
		}
		return a
	}

	plain := get("limit=60", "")
	if plain.Header().Get("Content-Encoding") != "" || plain.Header().Get("Cache-Control") != "no-store" {
		t.Fatalf("headers %v", plain.Header())
	}
	first := read(plain, plain.Body, http.StatusOK)
	if len(first.Data.Artists) != 5 || len(first.Data.Releases) != 10 || len(first.Data.Tracks) != 45 || !first.Meta.HasMore || !first.Meta.Full {
		t.Fatalf("first page: %d, %d, %d, %+v", len(first.Data.Artists), len(first.Data.Releases), len(first.Data.Tracks), first.Meta)
	}
	if first.Data.Tracks[0]["title_key"] == nil || first.Data.Deleted.Tracks == nil {
		t.Fatalf("track %v, deleted %v", first.Data.Tracks[0], first.Data.Deleted)
	}

	zipped := get("limit=500&cursor="+url.QueryEscape(first.Meta.Cursor), "br, gzip;q=0.8")
	if zipped.Header().Get("Content-Encoding") != "gzip" {
		t.Fatal("the answer is not compressed")
	}
	unzipped, err := gzip.NewReader(zipped.Body)
	if err != nil {
		t.Fatal(err)
	}
	if second := read(zipped, unzipped, http.StatusOK); len(second.Data.Tracks) != 55 {
		t.Fatalf("%d tracks on the second page", len(second.Data.Tracks))
	}
	if refused := get("limit=1", "gzip; q=0.00"); refused.Header().Get("Content-Encoding") != "" {
		t.Fatal("compressed although the client refuses it")
	}

	// Errors are never compressed.
	if bad := get("cursor=nonsense", "gzip"); read(bad, bad.Body, http.StatusBadRequest).Error.Code != "INVALID_REQUEST" {
		t.Fatal("a malformed cursor")
	}
	if _, err := db.Exec(`DELETE FROM library_sync_starts; INSERT INTO library_sync_starts DEFAULT VALUES`); err != nil {
		t.Fatal(err)
	}
	if old := get("cursor="+url.QueryEscape(first.Meta.Cursor), "gzip"); read(old, old.Body, http.StatusGone).Error.Code != "SYNC_CURSOR_EXPIRED" {
		t.Fatal("a cursor the database does not know")
	}
}
