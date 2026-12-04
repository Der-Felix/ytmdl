package subscriptions

import (
	"context"
	"fmt"
	"testing"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/music"
)

func searchArtist(id, name string, fans int) music.Artist {
	return music.Artist{ID: id, SourceID: id, Name: name, Provider: "fake", Fans: fans}
}

func TestMatchNamesSortsNamesIntoTheirStatus(t *testing.T) {
	p := discoveryProvider()
	p.search = map[string][]music.Artist{
		// The exact name wins over a more relevant looking result.
		"Beyonce": {searchArtist("1", "Beyoncé Tribute Band", 50), searchArtist("2", "Beyoncé", 9_000_000)},
		// Two artists of that name, one far better known.
		"Juli": {searchArtist("3", "Juli", 400_000), searchArtist("4", "JULI", 1_000)},
		// Two artists of that name, similarly known.
		"Nova": {searchArtist("5", "Nova", 2_000), searchArtist("6", "Nova", 1_500)},
		// No result carries the name.
		"Simon and Garfunkle": {searchArtist("7", "Simon & Garfunkel", 3_000_000)},
		// Already subscribed.
		"Daft Punk": {searchArtist("27", "Daft Punk", 4_000_000)},
		// "&" and "and" are the same.
		"Simon and Garfunkel": {searchArtist("7", "Simon & Garfunkel", 3_000_000)},
	}
	h := newHarness(t, p)
	ctx := context.Background()
	if _, err := h.service.Create(ctx, NewSubscription{Provider: "fake", ArtistSourceID: "27", ArtistName: "Daft Punk"}); err != nil {
		t.Fatalf("subscribe: %v", err)
	}

	result, err := h.service.MatchNames(ctx, "fake", []string{
		"Beyonce", "Juli", "Nova", "Simon and Garfunkle", "Daft Punk", "Simon and Garfunkel", "Nobody Here",
	})
	if err != nil {
		t.Fatalf("match: %v", err)
	}

	want := []struct {
		name     string
		status   MatchStatus
		sourceID string
	}{
		{"Beyonce", MatchMatched, "2"},
		{"Juli", MatchMatched, "3"},
		{"Nova", MatchAmbiguous, "5"},
		{"Simon and Garfunkle", MatchAmbiguous, "7"},
		{"Daft Punk", MatchSubscribed, "27"},
		{"Simon and Garfunkel", MatchMatched, "7"},
		{"Nobody Here", MatchNotFound, ""},
	}
	if len(result.Matches) != len(want) {
		t.Fatalf("got %d matches, want %d: %+v", len(result.Matches), len(want), result.Matches)
	}
	for i, w := range want {
		got := result.Matches[i]
		if got.Name != w.name || got.Status != w.status {
			t.Errorf("match %d: got %q %s, want %q %s", i, got.Name, got.Status, w.name, w.status)
			continue
		}
		if w.sourceID == "" {
			if got.Selected != -1 || len(got.Candidates) != 0 {
				t.Errorf("%s: want no candidates, got %+v (selected %d)", w.name, got.Candidates, got.Selected)
			}
			continue
		}
		if got.Selected != 0 || got.Candidates[0].SourceID != w.sourceID {
			t.Errorf("%s: selected %+v, want source %s", w.name, got.Candidates, w.sourceID)
		}
	}
	if sub := result.Matches[4].Candidates[0].SubscriptionID; sub == "" {
		t.Error("the subscribed candidate carries no subscription id")
	}
	if result.Provider != "fake" {
		t.Errorf("provider = %q", result.Provider)
	}
}

func TestMatchNamesDropsRepeatedNames(t *testing.T) {
	p := discoveryProvider()
	p.search = map[string][]music.Artist{"Sean Paul": {searchArtist("1", "Sean Paul", 10)}}
	h := newHarness(t, p)

	result, err := h.service.MatchNames(context.Background(), "fake", []string{"Sean Paul", " sean paul ", "", "SEAN PAUL"})
	if err != nil {
		t.Fatalf("match: %v", err)
	}
	if len(result.Matches) != 1 || result.Duplicates != 2 {
		t.Fatalf("got %d matches and %d duplicates, want 1 and 2", len(result.Matches), result.Duplicates)
	}
}

func TestMatchNamesReportsAFailedSearchPerName(t *testing.T) {
	p := discoveryProvider()
	p.searchErr = apperr.New(apperr.CodeProviderUnavailable, "Deezer is not reachable.")
	h := newHarness(t, p)

	result, err := h.service.MatchNames(context.Background(), "fake", []string{"Sean Paul"})
	if err != nil {
		t.Fatalf("match: %v", err)
	}
	if got := result.Matches[0]; got.Status != MatchFailed || got.Error == "" {
		t.Fatalf("got %+v, want a failed match with a reason", got)
	}
}

func TestMatchNamesRejectsEmptyAndLongLists(t *testing.T) {
	h := newHarness(t, discoveryProvider())
	ctx := context.Background()

	if _, err := h.service.MatchNames(ctx, "fake", []string{" ", ""}); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Errorf("empty list: got %v, want INVALID_REQUEST", err)
	}
	long := make([]string, MaxMatchNames+1)
	for i := range long {
		long[i] = fmt.Sprintf("Artist %d", i)
	}
	if _, err := h.service.MatchNames(ctx, "fake", long); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Errorf("long list: got %v, want INVALID_REQUEST", err)
	}
}
