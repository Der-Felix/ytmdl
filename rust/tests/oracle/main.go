// Run in a disposable copy of the Go module via tests/compare.sh.
package main

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http/httptest"
	"os"
	"regexp"
	"strings"
	"time"

	"ytdm/backend/internal/api/response"
	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/artistidentity"
	"ytdm/backend/internal/discography"
	"ytdm/backend/internal/matcher"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/provider"
	"ytdm/backend/internal/storage"
)

func main() {
	out := json.NewEncoder(os.Stdout)
	for _, title := range []string{"Example", "Example Demo Club Remix", "Example (feat. Two)", "Example - Live", "Example (Acoustic)"} {
		for _, kind := range []music.ReleaseType{"album", "live", "single"} {
			for _, delta := range []int{0, 4000, 4001, 30000} {
				rows := []music.Track{
					{ID: "first", Title: title, Artists: []string{"One"}, ReleaseType: kind, DurationMS: 90000, Year: 2020, SourceProvider: "fixture", ReleaseID: "release1"},
					{ID: "second", Title: title, Artists: []string{"One"}, ReleaseType: "album", DurationMS: 90000 + delta, Year: 2019, ISRC: "AA0000000001"},
					{ID: "third", Title: title, Artists: []string{"Two"}, ReleaseType: kind, DurationMS: 90000, Year: 2015},
					{ID: "fourth", Title: "Something else", Artists: []string{"Other"}, ISRC: "AA-0000000001"},
					{ID: "fifth", Title: "First extra", Artists: []string{"Other"}, SourceProvider: "fixture", SourceID: "repeat"},
					{ID: "sixth", Title: "Second extra", Artists: []string{"Someone"}, SourceProvider: "fixture", SourceID: "repeat"},
				}
				groups := discography.Deduplicate(rows, discography.DedupOptions{})
				var expected []any
				for _, group := range groups {
					ids := []string{}
					for _, duplicate := range group.Duplicates {
						ids = append(ids, duplicate.ID)
					}
					expected = append(expected, []any{group.Track.ID, group.Key, string(group.Reason), ids})
				}
				id := discography.IdentityOf(rows[0])
				out.Encode([]any{"identity", rows, id, expected})
				for _, key := range append(append(append(append([]string{"unrelated"}, id.Keys...), id.OlderSchemeKeys...), id.LegacyLiveKeys...), id.OlderSchemeLiveKeys...) {
					updated, verdict := discography.RereadRemixTitleKey(rows[0], key)
					out.Encode([]any{"reread", rows[0], key, updated, verdict})
				}
			}
		}
	}
	m := matcher.New(matcher.Options{})
	for _, title := range []string{"Sample", "Sample (feat. Mock & Test)", "Sample (Official Music Video)", "Sample - Unplugged", "Sample - Live (2024 Remastered)", "Sample Club Remix", "Sample (Cover) [Nightcore]", "Sample (ft. C) - Demo", "Sample - radio edit", "Sample slowed + reverb", "Sample Sped Up", "Sample Instrumental", "Sample - Karaoke Version", "Sample - Extended", "Sample +1", "Sample (Other)", "Sample (unclosed", "Sample - Akustik", "Sample [VIP Mix]", "Sample (In Concert)", "???", "★★", "Äéçß Æ Þ Ø", "기록", "Test × Demo"} {
		for _, legacy := range []bool{false, true} {
			info := matcher.Analyze(title)
			if legacy {
				info = matcher.AnalyzeLegacy(title)
			}
			out.Encode([]any{"title", title, legacy, info.Base, info.Versions.String(), info.Featured, matcher.NormalizeArtist(title)})
		}
		for _, release := range []music.ReleaseType{"album", "live"} {
			target := music.Track{Title: "Sample", Album: "Record", AlbumArtist: "The Example", Artists: []string{"Example", "Guest"}, ISRC: "AA0000000001", DurationMS: 180000, ReleaseType: release}
			for i, c := range []provider.MediaCandidate{
				{Artists: []string{"Example"}, DurationMS: 180000, Album: "Record"},
				{Artists: []string{"Guest"}, DurationMS: 180000},
				{Artists: []string{"Example"}, DurationMS: 195001, ISRC: "AA-0000000001"},
				{Artists: []string{"Example"}, DurationMS: 195000, ISRC: "AA-0000000002"},
				{Uploader: "Example - Topic", DurationMS: 175000, Album: "Live at Test"},
				{Uploader: "ExampleVEVO", DurationMS: 184001},
				{Artists: []string{"Example", "Guest"}, ISRC: "AA-0000000001"},
				{Artists: []string{"Guest", "Example"}, Album: "Alternate"},
			} {
				c.Title = title
				c.ID = fmt.Sprint(i)
				result := m.Score(target, c)
				out.Encode([]any{"score", target, c, result.Score, result.Breakdown})
			}
		}
	}
	for _, credit := range []string{"", "Foo & Bar", "Foo feat. Bar", "Foo und Bar", "Foo x Bar", "Foo + Bar", "Foo/Bar", "Foo, Bar", "foo", "Foo with Bar", "Foo ft. Baz"} {
		for _, names := range [][]string{{}, {"Foo & Bar"}, {"Foo", "Bar"}, {"Bar", "Foo"}, {"Foo feat. Bar", "foo"}} {
			out.Encode([]any{"credit", credit, names, music.ResolveAlbumArtist(credit, names)})
		}
	}
	for _, scheme := range []storage.NamingScheme{storage.NamingSchemeLegacy, storage.NamingSchemeFullwidth} {
		for _, name := range []string{"", "..", " .A: B./ ", "a\\b*?\"<>|", "nuL", "Con.flac", "lpt9", "A\x00\t\nB\u200b\u202e C", strings.Repeat("福", 100), strings.Repeat("X", 160), "e\u0301🎤"} {
			for _, kind := range []music.ReleaseType{"album", "single", "ep", "live", "compilation", "remix"} {
				for _, n := range []int{0, 2, 105} {
					r := music.Release{AlbumArtist: name, Title: name, ReleaseType: kind, Year: 2004}
					track := music.Track{Title: name, TrackNumber: n, DiscNumber: 2, DiscTotal: 2}
					file := storage.TrackFileNameFor(scheme, track, ".FLAC")
					suffix := storage.SourceSuffix("provider", name)
					out.Encode([]any{"path", scheme, name, kind, n, storage.TrackRelPathFor(scheme, r, track, ".FLAC"), storage.WithSourceSuffix(file, suffix)})
				}
			}
		}
	}
	src, err := os.ReadFile("internal/apperr/errors.go")
	if err != nil {
		panic(err)
	}
	codes := regexp.MustCompile(`Code\s*=\s*"([A-Z_]+)"`).FindAllSubmatch(src, -1)
	if len(codes) == 0 {
		panic("no codes")
	}
	for _, pair := range codes {
		c := apperr.Code(pair[1])
		e := apperr.Wrap(c, "prüfen <&>", fmt.Errorf("private cause"))
		w := httptest.NewRecorder()
		r := httptest.NewRequest("GET", "/", nil)
		r = r.WithContext(context.WithValue(r.Context(), response.RequestIDKey, "abcd"))
		response.Fail(w, r, c, apperr.MessageOf(e))
		out.Encode([]any{"error", c, w.Code, apperr.ScopeOf(e), apperr.Retryable(e), apperr.AllowsCandidateFallback(e), apperr.StopsCandidateFanout(e), apperr.ConsumesJobRetry(e), apperr.IsSessionWait(e), apperr.IsStorageWait(e), apperr.IsSpaceWait(e), w.Body.String()})
	}
	for _, r := range []music.Release{{}, {AlbumArtist: "One & Two"}, {Artists: []string{"Unknown Artist"}}, {ArtistIDs: []string{"two"}, Artists: []string{"One"}}, {AlbumArtist: "Other"}, {Title: "Disc", ReleaseType: "single"}} {
		for _, name := range []string{"One", "Two", "", "Other"} {
			out.Encode([]any{"ownership", r, "two", name, discography.ReleaseOwnership(r, "two", name)})
		}
		a := []music.Track{{Title: "Song", TrackNumber: 1, ISRC: "AA0000000001"}, {Title: "Song 2", TrackNumber: 2}}
		for _, b := range [][]music.Track{nil, {a[1], a[0]}, {{Title: "Song", TrackNumber: 1, DiscNumber: 1}, a[1]}, {{Title: "Song", TrackNumber: 1, ISRC: "AA0000000002"}, a[1]}, {a[0], a[0]}} {
			out.Encode([]any{"equivalent", r, a, b, discography.EquivalentReleases(r, a, r, b)})
		}
	}
	var artists []artistidentity.Candidate
	for _, provider := range []string{"", "alpha", "beta"} {
		for _, source := range []string{"", "  ", "artist:same", "artist:other", "123", "456", "\u2003artist:test"} {
			for _, sub := range []bool{false, true} {
				i := len(artists)
				a := artistidentity.Candidate{ID: fmt.Sprintf("a%02d", i), Provider: provider, SourceID: source, HasSub: sub, CreatedAt: time.Unix(int64(i%7), 0), TrackCount: i % 5, ReleaseCount: i % 3, ImageURL: []string{" ", "art"}[i/2%2]}
				if i%11 == 0 {
					a.SourceKind = music.SourceKindLegacySynthetic
				}
				artists = append(artists, a)
				out.Encode([]any{"artist", a.ID, a.Provider, a.SourceID, a.HasSub, a.SourceKind, a.CreatedAt.Unix(), a.TrackCount, a.ReleaseCount, a.ImageURL, a.IsSynthetic()})
			}
		}
	}
	for i, a := range artists {
		for j, b := range artists {
			out.Encode([]any{"pair", i, j, artistidentity.ClassifyCandidatePair(a, b).String(), artistidentity.IsBetterCandidate(a, b)})
		}
	}
}
