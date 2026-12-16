package dbtest

import (
	"bytes"
	"context"
	"database/sql"
	"fmt"
	"image"
	"image/jpeg"
	"os"
	"strconv"
	"testing"

	"ytdm/backend/internal/matcher"
)

// EnvScale names the environment variable that sets the size of the synthetic
// library, as a fraction of the target size. Unset means DefaultScale, which
// keeps the ordinary test run short; 1 is the size response times are measured
// at (docs/development.md, "Measuring response times").
const EnvScale = "MUSICDL_LIBRARY_SCALE"

// The library size YTMDL is built for.
const (
	TargetTracks   = 250_000
	TargetReleases = 30_000
	TargetArtists  = 2_500

	DefaultScale = 0.04
)

// LibrarySize is the number of rows SeedLibrary creates.
type LibrarySize struct {
	Artists, Releases, Tracks int
}

// Full reports whether the library has the target size, so that measured times
// mean something.
func (s LibrarySize) Full() bool { return s.Tracks >= TargetTracks }

// LibraryScale returns the size asked for with EnvScale.
func LibraryScale(t testing.TB) LibrarySize {
	t.Helper()
	scale := DefaultScale
	if raw := os.Getenv(EnvScale); raw != "" {
		value, err := strconv.ParseFloat(raw, 64)
		if err != nil || value <= 0 || value > 10 {
			t.Fatalf("%s = %q, want a number above 0 and up to 10", EnvScale, raw)
		}
		scale = value
	}
	return LibrarySize{
		Artists:  max(50, int(scale*TargetArtists)),
		Releases: max(400, int(scale*TargetReleases)),
		Tracks:   max(3000, int(scale*TargetTracks)),
	}
}

// Queryer is what reading helpers need of a database.
type Queryer interface {
	Query(query string, args ...any) (*sql.Rows, error)
	QueryRow(query string, args ...any) *sql.Row
}

// LibraryID returns the identifier SeedLibrary gave the n-th (from 1) row of a
// kind: "artist", "release" or "track". Like real identifiers they are
// hexadecimal strings in no particular order, so index pages are hit at random.
func LibraryID(t testing.TB, db Queryer, kind string, n int) string {
	t.Helper()
	var id string
	if err := db.QueryRow(`SELECT md5($1::text || $2::int)`, kind, n).Scan(&id); err != nil {
		t.Fatal(err)
	}
	return id
}

// libraryWords is the vocabulary of the synthetic names: generated words of
// one to three syllables, and some that exercise case, accents, articles,
// digits and scripts other than Latin.
func libraryWords() []string {
	onsets := []string{"b", "br", "c", "ch", "d", "f", "fl", "g", "gr", "h", "k", "l", "m", "n", "p", "r", "s", "st", "t", "tr", "v", "w"}
	nuclei := []string{"a", "e", "i", "o", "u", "ai", "ea", "ou"}
	codas := []string{"", "n", "r", "st", "ll", "nd", "ck"}
	words := []string{
		"Über", "Größe", "Café", "Señor", "Björk", "Motörhead", "Été", "Ærlig", "Łódź", "Straße",
		"Кино", "Звезда", "坂本", "音楽", "Αθήνα", "99", "1984", "2nd", "(Remix)", "Don't",
	}
	for i := 0; len(words) < 3000; i++ {
		word := onsets[i%len(onsets)] + nuclei[(i/7)%len(nuclei)] + codas[(i/3)%len(codas)]
		if i%3 != 0 {
			word += onsets[(i*5+i/11)%len(onsets)] + nuclei[(i/5+3)%len(nuclei)] + codas[(i/13)%len(codas)]
		}
		if i%4 != 0 {
			word = string(word[0]-'a'+'A') + word[1:]
		}
		words = append(words, word)
	}
	return words
}

// SeedLibrary fills a migrated database with a synthetic library: skewed
// artist sizes, several artists per track, metadata corrections, placements,
// custom artwork, sources and a file for nearly every track. The same size
// always gives the same rows. It ends with ANALYZE.
func SeedLibrary(t testing.TB, db *sql.DB, size LibrarySize) {
	t.Helper()
	ctx := context.Background()

	// One connection, because the vocabulary lives in a temporary table.
	conn, err := db.Conn(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()

	words := libraryWords()
	// rnd(i, seed, n) is a repeatable pseudo-random number from 0 to n-1.
	rnd := func(i, seed, n string) string {
		return fmt.Sprintf(`((hashint8extended(%s, %s) & 1073741823) %% (%s))::int`, i, seed, n)
	}
	word := func(i string, seed int) string {
		return fmt.Sprintf(`(SELECT word FROM library_words WHERE n = 1 + %s)`, rnd(i, strconv.Itoa(seed), strconv.Itoa(len(words))))
	}
	// artist(i) gives most picks to four in ten artists, and among those to the
	// low numbers. In the target library the biggest artist has about 250
	// releases, more than half of the artists have three or fewer, one in ten none.
	artist := func(i string, seed int) string {
		pick := rnd(i, strconv.Itoa(seed), "1000000")
		return fmt.Sprintf(`(1 + CASE WHEN %s < 15 THEN %s ELSE floor(%d * power(%s / 1000000.0, 1.5)) END)::int`,
			rnd(i, strconv.Itoa(seed+100), "100"), rnd(i, strconv.Itoa(seed+200), strconv.Itoa(size.Artists)), size.Artists*4/10, pick)
	}
	// The last 3 % of the releases have no tracks: known, not in the library.
	filled := size.Releases * 97 / 100
	trackCount := func(release string) string {
		return fmt.Sprintf(`CASE WHEN %s <= %d THEN (%d - %s) / %d + 1 ELSE 8 END`, release, filled, size.Tracks, release, filled)
	}

	for _, step := range []struct {
		query string
		args  []any
	}{
		{`CREATE TEMPORARY TABLE library_words (n int PRIMARY KEY, word text NOT NULL)`, nil},
		{`INSERT INTO library_words SELECT n, word FROM unnest($1::text[]) WITH ORDINALITY AS v(word, n)`, []any{words}},
		{fmt.Sprintf(`CREATE TEMPORARY TABLE library_artists AS
			SELECT i, md5('artist'||i) AS id,
			       CASE WHEN i %% 9 = 0 THEN 'The ' ELSE '' END || %s || CASE WHEN i %% 3 = 0 THEN ' ' || %s ELSE '' END || CASE WHEN i %% 5 = 0 THEN ' ' || i ELSE '' END AS name
			FROM generate_series(1, %d) i`, word("i", 1), word("i", 2), size.Artists), nil},
		{`ALTER TABLE library_artists ADD PRIMARY KEY (i)`, nil},
		{`INSERT INTO artists (id, name, sort_key, provider, source_id, genres_json, created_at, updated_at)
			SELECT id, name, '', 'fixture', 'a'||i,
			       CASE WHEN i % 10 = 0 THEN '[]'::jsonb ELSE jsonb_build_array(
			           (ARRAY['Rock','Pop','Jazz','Schlager','Hip-Hop','Electronic','Folk','Metal','Klassik','Indie'])[1 + i % 10],
			           (ARRAY['Pop','Soul','Dance','Rap','House','Country','Punk','Oper','Alternative','Blues'])[1 + (i / 10) % 10]) END,
			       ts, ts
			FROM library_artists, LATERAL (SELECT timestamptz '2023-01-01' + i * interval '7 hours' AS ts) x`, nil},
		{`INSERT INTO artist_sources (id, artist_id, provider, source_id, is_primary, created_at, updated_at)
			SELECT md5('artist_source'||i), id, 'fixture', 'a'||i, true, now(), now() FROM library_artists`, nil},
		{fmt.Sprintf(`CREATE TEMPORARY TABLE library_releases AS
			SELECT i, md5('release'||i) AS id, %s AS artist,
			       %s || CASE WHEN i %% 2 = 0 THEN ' ' || %s ELSE '' END || CASE WHEN i %% 4 = 0 THEN ' ' || %s ELSE '' END AS title,
			       1960 + %s AS year,
			       -- Imports of forty releases share a moment, as large downloads do.
			       timestamptz '2023-01-01' + (i / 40) * interval '35 hours' AS ts
			FROM generate_series(1, %d) i`, artist("i", 3), word("i", 4), word("i", 5), word("i", 6), rnd("i", "7", "65"), size.Releases), nil},
		{`ALTER TABLE library_releases ADD PRIMARY KEY (i)`, nil},
		{`INSERT INTO releases (id, artist_id, title, artists_json, album_artist, release_type, year, track_count, cover_url, provider, source_id, created_at, updated_at)
			SELECT r.id, a.id, r.title, jsonb_build_array(a.name), a.name,
			       (ARRAY['album','album','album','single','ep','compilation','live','single','album','remix'])[1 + r.i % 10],
			       r.year, ` + trackCount("r.i") + `, 'https://covers.example/'||r.i||'.jpg', 'fixture', 'r'||r.i, r.ts, r.ts
			FROM library_releases r JOIN library_artists a ON a.i = r.artist`, nil},
		{fmt.Sprintf(`CREATE TEMPORARY TABLE library_tracks AS
			SELECT i, md5('track'||i) AS id, 1 + (i - 1) %% %d AS release, 1 + (i - 1) / %d AS number,
			       %s || ' ' || %s || CASE WHEN i %% 3 = 0 THEN ' ' || %s ELSE '' END || CASE WHEN i %% 11 = 0 THEN ' (Remix)' ELSE '' END AS title,
			       CASE WHEN i %% 5 = 0 THEN %s END AS guest
			FROM generate_series(1, %d) i`, filled, filled,
			word("i", 8), word("i", 9), word("i", 10), artist("i", 11), size.Tracks), nil},
		{fmt.Sprintf(`INSERT INTO tracks (id, release_id, artist_id, title, artists_json, album, album_artist, track_number, track_total, disc_number, disc_total,
			                    duration_ms, year, isrc, cover_url, identity_key, lyrics_state, created_at, updated_at)
			SELECT t.id, r.id, a.id, t.title,
			       CASE WHEN g.name IS NULL THEN jsonb_build_array(a.name) ELSE jsonb_build_array(a.name, g.name) END,
			       r.title, a.name, t.number, %s, 1, 1, 90000 + %s, r.year,
			       CASE WHEN t.i %% 7 = 0 THEN '' ELSE 'QZFIX' || lpad(t.i::text, 8, '0') END,
			       'https://covers.example/'||r.i||'.jpg', 'fixture:'||t.i,
			       (ARRAY['unknown','available_synced','available_plain','not_found'])[1 + t.i %% 4],
			       r.ts + t.number * interval '1 second', r.ts + t.number * interval '1 second'
			FROM library_tracks t
			JOIN library_releases r ON r.i = t.release
			JOIN library_artists a ON a.i = r.artist
			LEFT JOIN library_artists g ON g.i = t.guest`, trackCount("r.i"), rnd("t.i", "12", "300000")), nil},
		{`INSERT INTO files (id, track_id, path, size_bytes, codec, container, bitrate_kbps, sample_rate, channels, duration_ms, created_at, updated_at)
			SELECT md5('file'||t.i), t.id, 'artist-'||r.artist||'/'||r.year||' - release-'||r.i||'/'||lpad(t.number::text, 2, '0')||' - '||t.i||'.opus',
			       4000000 + t.i % 3000000, CASE WHEN t.i % 6 = 0 THEN 'aac' ELSE 'opus' END, 'ogg', 160, 48000, 2, 200000, r.ts, r.ts
			FROM library_tracks t JOIN library_releases r ON r.i = t.release WHERE t.i % 200 <> 0`, nil},
		{`INSERT INTO track_sources (id, track_id, provider, kind, source_id, created_at)
			SELECT md5('track_source'||i), id, 'fixture', 'media', 't'||i, now() FROM library_tracks`, nil},
		{`INSERT INTO track_overrides (track_id, album, album_artist, year)
			SELECT id, CASE WHEN n % 2 = 0 THEN 'Corrected Album ' || n % 300 END, CASE WHEN n % 3 < 2 THEN 'corrected artist ' || n % 90 END, CASE WHEN n % 5 < 4 THEN 1950 + n % 75 END
			FROM (SELECT id, i / 100 AS n FROM library_tracks WHERE i % 100 = 7) corrected`, nil},
		{`INSERT INTO library_artwork (kind, entity_id, image) SELECT 'releases', id, $1::bytea FROM library_releases WHERE i % 100 = 50`, []any{uploadedCover(t)}},
		{`INSERT INTO library_artwork (kind, entity_id, image) SELECT 'artists', id, $1::bytea FROM library_artists WHERE i % 50 = 20`, []any{uploadedCover(t)}},
		{`INSERT INTO track_placements (id, track_id, release_id, path, disc_number, track_number, title, created_at, updated_at)
			SELECT md5('placement'||t.i), t.id, r.id, 'placements/'||t.i||'.opus', 1, 20 + t.i % 30, t.title, r.ts, r.ts
			FROM library_tracks t JOIN library_releases r ON r.i = 1 + (t.release + 17) % (SELECT count(*) FROM library_releases)
			WHERE t.i % 40 = 3`, nil},
		{`ANALYZE`, nil},
	} {
		if _, err := conn.ExecContext(ctx, step.query, step.args...); err != nil {
			t.Fatalf("seed the library: %v\n%s", err, step.query)
		}
	}
	setArtistSortKeys(t, db)
	for _, table := range []string{"library_words", "library_artists", "library_releases", "library_tracks"} {
		if _, err := conn.ExecContext(ctx, `DROP TABLE `+table); err != nil {
			t.Fatal(err)
		}
	}
}

// setArtistSortKeys fills the column the way the catalogue does.
func setArtistSortKeys(t testing.TB, db *sql.DB) {
	t.Helper()
	rows, err := db.Query(`SELECT id, name FROM artists`)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var ids, keys []string
	for rows.Next() {
		var id, name string
		if err := rows.Scan(&id, &name); err != nil {
			t.Fatal(err)
		}
		ids, keys = append(ids, id), append(keys, matcher.NormalizeArtist(name))
	}
	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`UPDATE artists a SET sort_key = v.key FROM unnest($1::text[], $2::text[]) AS v(id, key) WHERE a.id = v.id`, ids, keys); err != nil {
		t.Fatal(err)
	}
	if _, err := db.Exec(`VACUUM ANALYZE artists`); err != nil {
		t.Fatal(err)
	}
}

// uploadedCover is a small valid image, as an administrator uploads one.
func uploadedCover(t testing.TB) []byte {
	t.Helper()
	img := image.NewGray(image.Rect(0, 0, 300, 300))
	for i := range img.Pix {
		img.Pix[i] = uint8(i / 400)
	}
	var out bytes.Buffer
	if err := jpeg.Encode(&out, img, nil); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}
