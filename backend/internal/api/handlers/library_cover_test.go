package handlers

import (
	"bytes"
	"context"
	"encoding/json"
	"image"
	"image/jpeg"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"testing"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/covers"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/storage"
)

// TestLibraryCoverAddresses follows one album from the first look at its cover
// to its deletion, through the handlers and a real database.
func TestLibraryCoverAddresses(t *testing.T) {
	db := dbtest.Open(t)
	ctx := context.Background()
	catalog, files := repository.NewCatalog(db), repository.NewFiles(db)
	artist, err := catalog.UpsertArtist(ctx, music.Artist{Name: "Kraftwerk", Provider: "deezer", SourceID: "a"})
	if err != nil {
		t.Fatal(err)
	}
	release, err := catalog.UpsertRelease(ctx, music.Release{Title: "Computerwelt", AlbumArtist: "Kraftwerk", ReleaseType: music.ReleaseAlbum, Year: 1981, Provider: "deezer", SourceID: "r"}, artist.ID)
	if err != nil {
		t.Fatal(err)
	}
	track, err := catalog.UpsertTrack(ctx, music.Track{Title: "Taschenrechner", Album: "Computerwelt", AlbumArtist: "Kraftwerk", DurationMS: 1000}, release.ID, artist.ID, 0)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := files.Upsert(ctx, music.File{TrackID: track.ID, Path: "Kraftwerk/Computerwelt/01.opus", SizeBytes: 1, Codec: "opus"}); err != nil {
		t.Fatal(err)
	}

	root := t.TempDir()
	dir := filepath.Join(root, "Kraftwerk", "Computerwelt")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	var cover bytes.Buffer
	if err := jpeg.Encode(&cover, image.NewGray(image.Rect(0, 0, 900, 900)), nil); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "cover.jpg"), cover.Bytes(), 0o644); err != nil {
		t.Fatal(err)
	}
	library, err := storage.NewLibrary(root)
	if err != nil {
		t.Fatal(err)
	}
	cache := t.TempDir()
	service := covers.New(covers.Options{Store: catalog, LibraryRoot: root, CacheDir: cache})
	h := NewForTest(Deps{Catalog: catalog, Files: files, Library: library, Covers: service})
	router := chi.NewRouter()
	router.Get("/releases", h.LibraryReleases)
	router.Get("/artists", h.LibraryArtists)
	router.Get("/tracks", h.LibraryTracks)
	router.Get("/releases/{id}", h.LibraryReleaseDetail)
	for _, kind := range []string{"artists", "releases"} {
		router.Get("/"+kind+"/{id}/cover/{size}", h.LibraryCover(kind))
	}
	router.Get("/tracks/{id}/artwork", h.LibraryArtwork("tracks"))

	get := func(path string, header ...string) *httptest.ResponseRecorder {
		t.Helper()
		req := httptest.NewRequest(http.MethodGet, path, nil)
		for i := 0; i+1 < len(header); i += 2 {
			req.Header.Set(header[i], header[i+1])
		}
		rec := httptest.NewRecorder()
		router.ServeHTTP(rec, req)
		return rec
	}
	listed := func(path string) string {
		t.Helper()
		var body struct {
			Data []struct {
				CoverHash string `json:"cover_hash"`
			} `json:"data"`
		}
		rec := get(path)
		if err := json.Unmarshal(rec.Body.Bytes(), &body); err != nil || len(body.Data) != 1 {
			t.Fatalf("%s: %v %s", path, err, rec.Body.String())
		}
		return body.Data[0].CoverHash
	}

	if hash := listed("/releases"); hash != "" {
		t.Fatalf("a cover nobody asked for has the hash %q", hash)
	}
	address := "/releases/" + release.ID + "/cover/384"
	first := get(address)
	if first.Code != http.StatusOK || first.Header().Get("Cache-Control") != "private, no-cache" || first.Header().Get("Content-Type") != "image/jpeg" {
		t.Fatalf("first look: %d %v", first.Code, first.Header())
	}
	if again := get(address, "If-None-Match", first.Header().Get("ETag")); again.Code != http.StatusNotModified {
		t.Fatalf("an unchanged cover was sent again: %d", again.Code)
	}

	// The lists of albums and of titles name the same address: it hangs on the album.
	hash := listed("/releases")
	if !covers.ValidHash(hash) || listed("/tracks") != hash {
		t.Fatalf("release hash %q, track hash %q", hash, listed("/tracks"))
	}
	if kept := get(address + "?v=" + hash); kept.Code != http.StatusOK || kept.Header().Get("Cache-Control") != "private, max-age=31536000, immutable" {
		t.Fatalf("address with hash: %d %v", kept.Code, kept.Header())
	}
	if rec := get("/artists/" + artist.ID + "/cover/128"); rec.Code != http.StatusOK || listed("/artists") != hash {
		t.Fatalf("artist cover: %d, hash %q", rec.Code, listed("/artists"))
	}

	for path, want := range map[string]int{
		"/releases/" + release.ID + "/cover/100":           http.StatusBadRequest,
		"/releases/" + release.ID + "/cover/x":             http.StatusBadRequest,
		address + "?v=../../etc/passwd":                    http.StatusBadRequest,
		"/releases/missing/cover/384":                      http.StatusNotFound,
		"/releases/missing/cover/384?v=" + hash[:31] + "0": http.StatusNotFound,
		"/tracks/" + track.ID + "/artwork":                 http.StatusOK,
		"/tracks/missing/artwork":                          http.StatusNotFound,
	} {
		if rec := get(path); rec.Code != want {
			t.Errorf("%s: %d, want %d", path, rec.Code, want)
		}
	}

	// An uploaded picture replaces the cover at once, removing it brings the file back.
	var uploaded bytes.Buffer
	if err := jpeg.Encode(&uploaded, image.NewGray(image.Rect(0, 0, 50, 50)), nil); err != nil {
		t.Fatal(err)
	}
	before, err := catalog.CoverSource(ctx, "releases", release.ID)
	if err != nil {
		t.Fatal(err)
	}
	if err := service.Replace(ctx, "releases", release.ID, func() error {
		return catalog.SetCustomArtwork(ctx, "releases", release.ID, uploaded.Bytes())
	}); err != nil {
		t.Fatal(err)
	}
	// A request that read the file before the upload reports it afterwards.
	if err := catalog.RecordCover(ctx, "releases", release.ID, before.Known, before.UploadedAt); err != nil {
		t.Fatal(err)
	}
	if got := listed("/releases"); got != "" {
		t.Fatalf("the cover file covers up the uploaded picture: %q", got)
	}
	if rec := get(address + "?v=" + hash); rec.Header().Get("Cache-Control") != "private, no-cache" {
		t.Fatalf("the uploaded cover is kept under the old address: %v", rec.Header())
	}
	if got := listed("/releases"); got != covers.Hash(uploaded.Bytes()) {
		t.Fatalf("hash after the upload: %q", got)
	}
	if err := catalog.SetCustomArtwork(ctx, "releases", release.ID, nil); err != nil {
		t.Fatal(err)
	}
	if got := listed("/releases"); got != "" {
		t.Fatalf("hash after removing the upload: %q", got)
	}
	if rec := get(address); rec.Code != http.StatusOK || listed("/releases") != hash {
		t.Fatalf("the cover file did not come back: %d %q", rec.Code, listed("/releases"))
	}

	// Deleting the album removes the record, whoever deletes it.
	if _, err := db.ExecContext(ctx, `DELETE FROM releases WHERE id = $1`, release.ID); err != nil {
		t.Fatal(err)
	}
	var left int
	if err := db.QueryRowContext(ctx, `SELECT count(*) FROM library_covers WHERE kind = 'releases'`).Scan(&left); err != nil || left != 0 {
		t.Fatalf("%d records left (%v)", left, err)
	}
}
