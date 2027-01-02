package discography

import (
	"context"
	"os"
	"reflect"
	"testing"
	"ytdm/backend/internal/music"
)

func TestInvalidSelections(t *testing.T) {
	i := 0
	one := selection{&i, "key", ReasonUnique, nil}
	for _, bad := range [][]selection{nil, {one}, {one, one}, {{&i, "key", ReasonISRC, []int{2}}}, {{&i, "key", ReasonMetadata, []int{-1}}}, {{&i, "key", ReasonUnique, []int{1}}}, {{nil, "key", ReasonMetadata, []int{1}}}} {
		if _, ok := applySelections(make([]music.Track, 2), bad); ok {
			t.Fatal("invalid selection accepted")
		}
	}
}
func TestRustGrouping(t *testing.T) {
	bin := os.Getenv("YTMDL_TEST_GROUPER")
	if bin == "" {
		t.Skip("run via Rust local suite")
	}
	tracks := []music.Track{
		{ID: "a", Title: "Test", Artists: []string{"One"}, Year: 2020, DurationMS: 9000, ReleaseType: "single"},
		{ID: "b", Title: "Test", Artists: []string{"One"}, Year: 2019, DurationMS: 10000, ReleaseType: "album"},
		{ID: "a", Title: "Test (Alternate)", Year: 2021, ReleaseType: "single"},
		{ID: "c", Title: "Other", Year: 2018, ReleaseType: "live"},
		{ID: "d", Title: "Test", Artists: []string{"One"}, Year: 2022, DurationMS: 16000, ReleaseType: "album"},
	}
	for _, tolerance := range []int{999, 1000, 7000} {
		s := Service{toleranceMS: tolerance}
		want, err := s.groups(context.Background(), tracks)
		if err != nil {
			t.Fatal(err)
		}
		s.rustBinary = bin
		got, err := s.groups(context.Background(), tracks)
		if err != nil || !reflect.DeepEqual(got, want) {
			t.Fatalf("grouping differs at tolerance %d, error %v", tolerance, err)
		}
		ctx, cancel := context.WithCancel(context.Background())
		cancel()
		if _, err := s.groups(ctx, tracks); err == nil {
			t.Fatal("ignored cancellation")
		}
	}
}
