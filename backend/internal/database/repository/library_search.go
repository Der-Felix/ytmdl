package repository

import (
	"context"
	"database/sql"
	"strconv"
	"strings"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/discography"
	"ytdm/backend/internal/music"
)

// Searches read artist_index, release_index and track_index (migration 28).
// Their search column holds folded names, each between a mark of its own and a
// line break: tab for the title or artist name, vertical tab for the album
// artist, form feed for the album.

// foldedQuery is a search text in the form of the search columns.
type foldedQuery struct {
	text string
	isrc string
}

// foldQuery lets the database fold a search text, with the function that
// folded the names.
func (c *Catalog) foldQuery(ctx context.Context, query string) (foldedQuery, error) {
	if len(query) > 200 {
		return foldedQuery{}, apperr.New(apperr.CodeInvalidRequest, "Suchbegriff darf maximal 200 Zeichen lang sein.")
	}
	q := foldedQuery{isrc: strings.ToLower(discography.NormalizeISRC(query))}
	if q.isrc == "" {
		q.isrc = strings.ToLower(query)
	}
	if err := c.db.QueryRowContext(ctx, `SELECT library_fold($1)`, query).Scan(&q.text); err != nil {
		return foldedQuery{}, wrapDB("fold search text", err)
	}
	return q, nil
}

// contains is the LIKE pattern for the names that contain the search text. A
// text of which folding leaves nothing, such as a lone accent, finds nothing.
func (q foldedQuery) contains() string {
	if q.text == "" {
		return "\n\n"
	}
	return "%" + escapeLike(q.text) + "%"
}

// begins is the LIKE pattern for titles that begin with the search text.
func (q foldedQuery) begins() string { return "%\t" + escapeLike(q.text) + "%" }

// bestFirst runs a ranked search. Titles that begin with the text rank before
// all other hits, and the trigram index finds them quickly even for one or two
// letters. Only when they do not fill the page are all hits ranked.
func bestFirst[T any](q foldedQuery, limit int, search func(pattern string) ([]T, error)) ([]T, bool, error) {
	out, err := search(q.begins())
	if err == nil && len(out) <= limit {
		out, err = search(q.contains())
	}
	if err != nil {
		return nil, false, err
	}
	out, more := cutPage(out, limit)
	return out, more, nil
}

// searchRank orders hits: the name itself, names that begin with the text, then
// the same for the album artist and the album, then the rest. The folded text
// is argument number arg.
func searchRank(arg int) string {
	return strings.ReplaceAll(`CASE
		WHEN starts_with(search, E'\t' || $q || E'\n') THEN 1
		WHEN starts_with(search, E'\t' || $q) THEN 2
		WHEN strpos(search, E'\v' || $q || E'\n') > 0 THEN 3
		WHEN strpos(search, E'\v' || $q) > 0 THEN 4
		WHEN strpos(search, E'\f' || $q || E'\n') > 0 THEN 5
		WHEN strpos(search, E'\f' || $q) > 0 THEN 6
		ELSE 7 END`, "$q", "$"+strconv.Itoa(arg)+"::text")
}

// SearchArtists finds artists by a part of their name: equal names first, then
// names that begin with the text.
func (c *Catalog) SearchArtists(ctx context.Context, query string, limit int) ([]music.LibraryArtist, error) {
	q, err := c.foldQuery(ctx, query)
	if err != nil {
		return nil, err
	}
	out, _, err := c.searchArtists(ctx, q, clampLimit(limit, 5, 50))
	return out, err
}

func (c *Catalog) searchArtists(ctx context.Context, q foldedQuery, limit int) ([]music.LibraryArtist, bool, error) {
	if q.text == "" {
		return []music.LibraryArtist{}, false, nil
	}
	rows, err := c.db.QueryContext(ctx, `
		WITH hits AS (
			SELECT artist_id, sort_key, `+searchRank(2)+` AS rank
			FROM artist_index WHERE search LIKE $1
			ORDER BY rank, sort_key, artist_id LIMIT $3
		)
		SELECT '', `+artistListColumns+`
		FROM hits JOIN artists a ON a.id = hits.artist_id
		ORDER BY hits.rank, hits.sort_key, a.id`, q.contains(), q.text, limit+1)
	if err != nil {
		return nil, false, wrapDB("search artists", err)
	}
	out, _, err := scanListedArtists(rows)
	if err != nil {
		return nil, false, err
	}
	out, more := cutPage(out, limit)
	return out, more, fillArtistCovers(ctx, c.db, out)
}

// SearchReleases finds releases by a part of their title or album artist.
func (c *Catalog) SearchReleases(ctx context.Context, query string, limit int) ([]music.LibraryRelease, error) {
	q, err := c.foldQuery(ctx, query)
	if err != nil {
		return nil, err
	}
	out, _, err := c.searchReleases(ctx, q, clampLimit(limit, 5, 50))
	return out, err
}

func (c *Catalog) searchReleases(ctx context.Context, q foldedQuery, limit int) ([]music.LibraryRelease, bool, error) {
	if q.text == "" {
		return []music.LibraryRelease{}, false, nil
	}
	out, more, err := bestFirst(q, limit, func(pattern string) ([]music.LibraryRelease, error) {
		rows, err := c.db.QueryContext(ctx, `
			WITH hits AS (
				SELECT release_id, created_at, `+searchRank(2)+` AS rank
				FROM release_index WHERE search LIKE $1
				ORDER BY rank, created_at DESC, release_id DESC LIMIT $3
			)
			SELECT '', `+releaseListColumns+`
			FROM hits JOIN releases r ON r.id = hits.release_id
			ORDER BY hits.rank, hits.created_at DESC, r.id DESC`, pattern, q.text, limit+1)
		if err != nil {
			return nil, wrapDB("search releases", err)
		}
		out, _, err := scanListedReleases(rows)
		return out, err
	})
	if err != nil {
		return nil, false, err
	}
	return out, more, fillReleaseCovers(ctx, c.db, out)
}

// SearchTracks finds tracks by a part of their title, album artist or album,
// or by their ISRC.
func (c *Catalog) SearchTracks(ctx context.Context, query string, limit int) ([]music.LibraryTrack, error) {
	q, err := c.foldQuery(ctx, query)
	if err != nil {
		return nil, err
	}
	out, _, err := c.searchTracks(ctx, q, clampLimit(limit, 10, 50))
	return out, err
}

func (c *Catalog) searchTracks(ctx context.Context, q foldedQuery, limit int) ([]music.LibraryTrack, bool, error) {
	if q.text == "" {
		return []music.LibraryTrack{}, false, nil
	}
	out, more, err := bestFirst(q, limit, func(pattern string) ([]music.LibraryTrack, error) {
		// A hit by ISRC alone has the last rank, so it cannot take the place of
		// a title that begins with the text.
		rows, err := c.db.QueryContext(ctx, `
			WITH hits AS (
				SELECT track_id, created_at, `+searchRank(2)+` AS rank
				FROM track_index WHERE search LIKE $1 OR (isrc <> '' AND isrc = $4)
				ORDER BY rank, created_at DESC, track_id DESC LIMIT $3
			)
			SELECT '', `+trackListColumns+`
			FROM hits JOIN tracks t ON t.id = hits.track_id
			LEFT JOIN track_overrides o ON o.track_id = t.id
			`+primaryFileJoin+`
			ORDER BY hits.rank, hits.created_at DESC, t.id DESC`, pattern, q.text, limit+1, q.isrc)
		if err != nil {
			return nil, wrapDB("search tracks", err)
		}
		out, _, err := scanListedTracks(rows)
		return out, err
	})
	if err != nil {
		return nil, false, err
	}
	return out, more, fillTrackCovers(ctx, c.db, out)
}

// cutPage drops the one row that was read to see whether there is more.
func cutPage[T any](rows []T, limit int) ([]T, bool) {
	if len(rows) > limit {
		return rows[:limit], true
	}
	return rows, false
}

// SearchLibrary performs a combined ranked search across artists, releases, and tracks.
// Lyric hits come as their own group, as many as track hits (at most
// MaxLyricsHits).
func (c *Catalog) SearchLibrary(ctx context.Context, query string, limit int) (*music.LibrarySearchResults, error) {
	return c.SearchLibraryWithLyrics(ctx, query, limit, true)
}

// SearchLibraryWithLyrics is SearchLibrary; withLyrics=false leaves the
// lyrics group empty and skips its query.
func (c *Catalog) SearchLibraryWithLyrics(ctx context.Context, query string, limit int, withLyrics bool) (*music.LibrarySearchResults, error) {
	out := &music.LibrarySearchResults{
		Artists:  []music.LibraryArtist{},
		Releases: []music.LibraryRelease{},
		Tracks:   []music.LibraryTrack{},
		Lyrics:   []music.LyricsSearchHit{},
	}
	query = strings.TrimSpace(query)
	if query == "" {
		return out, nil
	}
	q, err := c.foldQuery(ctx, query)
	if err != nil {
		return nil, err
	}

	if limit <= 0 || limit > 50 {
		limit = 5
	}
	trackLimit := min(limit*2, 10)
	if limit > 5 {
		trackLimit = limit
	}
	if out.Artists, out.HasMore.Artists, err = c.searchArtists(ctx, q, limit); err != nil {
		return nil, err
	}
	if out.Releases, out.HasMore.Releases, err = c.searchReleases(ctx, q, limit); err != nil {
		return nil, err
	}
	if out.Tracks, out.HasMore.Tracks, err = c.searchTracks(ctx, q, trackLimit); err != nil {
		return nil, err
	}
	if withLyrics {
		if out.Lyrics, err = c.SearchLyrics(ctx, query, min(trackLimit, MaxLyricsHits)); err != nil {
			return nil, err
		}
	}
	return out, nil
}

// The columns of a listed artist, release and track. Counts and sizes are
// looked up per row, so they cost only what a page shows.
const (
	artistListColumns = `a.id, a.name, a.provider, a.source_id, a.source_url,
		CASE WHEN EXISTS (SELECT 1 FROM library_artwork ar WHERE ar.kind = 'artists' AND ar.entity_id = a.id)
			THEN '/api/v1/library/artists/' || a.id || '/artwork' ELSE a.image_url END,
		a.genres_json, a.created_at,
		(SELECT COUNT(*) FROM releases ar WHERE ar.artist_id = a.id),
		(SELECT COUNT(*) FROM tracks ct WHERE ct.artist_id = a.id),
		(SELECT COALESCE(SUM(cf.size_bytes), 0) FROM track_index ct JOIN files cf ON cf.track_id = ct.track_id WHERE ct.artist_id = a.id)`

	releaseListColumns = `r.id, r.title, r.artists_json, r.album_artist, r.release_type, r.year,
		r.release_date, r.track_count, r.cover_url, r.provider, r.source_id, r.source_url,
		r.compilation, r.created_at,
		(SELECT COUNT(*) FROM tracks ct WHERE ct.release_id = r.id),
		(SELECT COALESCE(SUM(cf.size_bytes), 0) FROM tracks ct JOIN files cf ON cf.track_id = ct.id WHERE ct.release_id = r.id)`

	trackListColumns = `t.id, t.release_id, t.artist_id, t.title, COALESCE(o.artists_json, t.artists_json),
		COALESCE(o.album, t.album), COALESCE(o.album_artist, t.album_artist),
		t.track_number, t.track_total, t.disc_number, t.disc_total, t.duration_ms, COALESCE(o.year, t.year),
		t.isrc, t.cover_url, t.compilation, t.lyrics_state, t.lyrics_provider, t.lyrics_checked_at, t.created_at,
		COALESCE(f.path, ''), COALESCE(f.size_bytes, 0), COALESCE(f.codec, ''), COALESCE(f.bitrate_kbps, 0)`
)

// The rows of a list begin with the sort values of the row, see selectKeys;
// those of a search with an empty text.
func scanListedArtists(rows *sql.Rows) ([]music.LibraryArtist, []string, error) {
	defer rows.Close()
	out, keys := []music.LibraryArtist{}, []string{}
	for rows.Next() {
		var a music.LibraryArtist
		var key, genres string
		if err := rows.Scan(&key, &a.ID, &a.Name, &a.Provider, &a.SourceID, &a.SourceURL, &a.ImageURL, &genres, &a.CreatedAt,
			&a.ReleaseCount, &a.TrackCount, &a.TotalSizeBytes); err != nil {
			return nil, nil, wrapDB("scan artist", err)
		}
		a.Genres = decodeStrings(genres)
		a.CreatedAt = a.CreatedAt.UTC()
		out, keys = append(out, a), append(keys, key)
	}
	return out, keys, wrapDB("read artists", rows.Err())
}

func scanListedReleases(rows *sql.Rows) ([]music.LibraryRelease, []string, error) {
	defer rows.Close()
	out, keys := []music.LibraryRelease{}, []string{}
	for rows.Next() {
		var r music.LibraryRelease
		var key, artists, releaseType string
		if err := rows.Scan(&key, &r.ID, &r.Title, &artists, &r.AlbumArtist, &releaseType, &r.Year,
			&r.ReleaseDate, &r.TrackCount, &r.CoverURL, &r.Provider, &r.SourceID, &r.SourceURL,
			&r.Compilation, &r.CreatedAt, &r.TrackCountInLibrary, &r.TotalSizeBytes); err != nil {
			return nil, nil, wrapDB("scan release", err)
		}
		r.Artists = decodeStrings(artists)
		r.ReleaseType = music.ReleaseType(releaseType)
		r.CreatedAt = r.CreatedAt.UTC()
		out, keys = append(out, r), append(keys, key)
	}
	return out, keys, wrapDB("read releases", rows.Err())
}

func scanListedTracks(rows *sql.Rows) ([]music.LibraryTrack, []string, error) {
	defer rows.Close()
	out, keys := []music.LibraryTrack{}, []string{}
	for rows.Next() {
		var (
			t                    music.LibraryTrack
			releaseID, artistID  sql.NullString
			key, artists, lyrics string
			checkedAt            sql.NullTime
			createdAt            time.Time
		)
		if err := rows.Scan(&key, &t.ID, &releaseID, &artistID, &t.Title, &artists, &t.Album, &t.AlbumArtist,
			&t.TrackNumber, &t.TrackTotal, &t.DiscNumber, &t.DiscTotal, &t.DurationMS, &t.Year,
			&t.ISRC, &t.CoverURL, &t.Compilation, &lyrics, &t.LyricsProvider, &checkedAt, &createdAt,
			&t.FilePath, &t.FileSizeBytes, &t.Codec, &t.BitrateKbps); err != nil {
			return nil, nil, wrapDB("scan track", err)
		}
		t.ReleaseID, t.ArtistID = stringOf(releaseID), stringOf(artistID)
		t.Artists = decodeStrings(artists)
		t.LyricsState = music.LyricsState(lyrics)
		if checkedAt.Valid {
			at := checkedAt.Time.UTC()
			t.LyricsCheckedAt = &at
		}
		t.CreatedAt = createdAt.UTC()
		out, keys = append(out, t), append(keys, key)
	}
	return out, keys, wrapDB("read tracks", rows.Err())
}
