package handlers

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"strconv"
	"testing"
	"time"

	"github.com/go-chi/chi/v5"
	"ytdm/backend/internal/discography"
	"ytdm/backend/internal/provider"
	"ytdm/backend/internal/provider/deezer"
)

// TestCatalogueReplay is invoked by rust/tests/replay.sh in a disposable
// directory. Inject a loopback-only fixture client into the provider. The
// production HTTP transport continues to reject all private destinations.
func TestCatalogueReplay(t *testing.T) {
	raw := os.Getenv("YTMDL_CATALOGUE_FIXTURE_PORT")
	if raw == "" {
		t.Skip("requires local catalogue fixture")
	}
	port, err := strconv.ParseUint(raw, 10, 16)
	if err != nil || port == 0 {
		t.Fatal("invalid fixture port")
	}
	base := "http://127.0.0.1:" + strconv.Itoa(int(port))
	client := &http.Client{Timeout: 3 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	registry := provider.NewRegistry()
	registry.RegisterMetadata(deezer.New(deezer.Config{APIBaseURL: base, HTTPClient: client}))
	svc, err := discography.NewService(discography.Options{Registry: registry})
	if err != nil {
		t.Fatal(err)
	}
	h := &Handlers{deps: Deps{Registry: registry, Discography: svc}}
	router := chi.NewRouter()
	router.Get("/search/artists", h.SearchArtists)
	router.Get("/artists/{id}", h.GetArtist)
	router.Get("/artists/{id}/discography", h.GetDiscography)
	router.Get("/releases/{id}", h.GetRelease)
	var paths []string
	if json.NewDecoder(os.Stdin).Decode(&paths) != nil {
		t.Fatal("invalid fixture")
	}
	results := make(map[string]any)
	for _, path := range paths {
		w := httptest.NewRecorder()
		router.ServeHTTP(w, httptest.NewRequest(http.MethodGet, "/"+path, nil))
		var data map[string]any
		if err := json.Unmarshal(w.Body.Bytes(), &data); err != nil {
			t.Fatal("unexpected response")
		}
		results[path] = []any{w.Code, data}
	}
	out, err := json.Marshal(results)
	if err != nil {
		t.Fatal(err)
	}
	t.Logf("catalogue=%s", out)
}
