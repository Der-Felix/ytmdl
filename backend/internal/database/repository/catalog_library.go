package repository

import (
	"context"
	"database/sql"
	"errors"
	"path/filepath"
	"strings"

	"ytdm/backend/internal/music"
)

// escapeLike escapes SQL LIKE wildcard characters (_, %, \) so user input is treated literally.
func escapeLike(s string) string {
	var b strings.Builder
	b.Grow(len(s) + 8)
	for i := 0; i < len(s); i++ {
		c := s[i]
		if c == '\\' || c == '%' || c == '_' {
			b.WriteByte('\\')
		}
		b.WriteByte(c)
	}
	return b.String()
}

// GetLibraryArtistDetail returns full details of an artist with their local releases and tracks.
func (c *Catalog) GetLibraryArtistDetail(ctx context.Context, id string) (*music.LibraryArtistDetail, error) {
	artist, err := c.GetArtist(ctx, id)
	if err != nil {
		return nil, err
	}

	// Only releases with tracks in the library: the page lists what can be
	// played, and release_count below counts the same set.
	releases, _, err := c.ListReleasesFiltered(ctx, ReleaseListFilter{
		ArtistID:  id,
		InLibrary: true,
		Limit:     120,
		Sort:      "year",
		Order:     "desc",
	})
	if err != nil {
		return nil, err
	}

	tracks, _, err := c.ListTracksFiltered(ctx, TrackListFilter{
		ArtistID: id,
		Limit:    100,
		Sort:     "recent",
		Order:    "desc",
	})
	if err != nil {
		return nil, err
	}

	var custom bool
	if err := c.db.QueryRowContext(ctx, "SELECT EXISTS(SELECT 1 FROM library_artwork WHERE kind='artists' AND entity_id=$1)", id).Scan(&custom); err != nil {
		return nil, err
	}
	if custom {
		artist.ImageURL = "/api/v1/library/artists/" + id + "/artwork"
	}

	hashes, err := coverHashes(ctx, c.db, "artists", []string{id})
	if err != nil {
		return nil, err
	}
	artist.CoverHash = hashes[id]

	var totalSizeBytes int64
	for _, r := range releases {
		totalSizeBytes += r.TotalSizeBytes
	}

	var (
		subID      string
		subImage   string
		subscribed bool
	)
	// 1. Authoritative match via artist_sources (Schema 9+)
	err = c.db.QueryRowContext(ctx,
		`SELECT s.id, s.artist_image_url
		 FROM artist_subscriptions s
		 JOIN artist_sources src ON src.provider = s.provider AND src.source_id = s.artist_source_id
		 WHERE src.artist_id = $1
		 LIMIT 1`, id).Scan(&subID, &subImage)
	if err == nil {
		subscribed = true
		if artist.ImageURL == "" && strings.TrimSpace(subImage) != "" {
			artist.ImageURL = strings.TrimSpace(subImage)
		}
	} else if !errors.Is(err, sql.ErrNoRows) {
		return nil, wrapDB("check artist subscription via sources", err)
	} else {
		// 2. Direct match on (provider, source_id)
		err = c.db.QueryRowContext(ctx,
			`SELECT id, artist_image_url FROM artist_subscriptions
			 WHERE provider = $1 AND artist_source_id = $2`,
			artist.Provider, artist.SourceID).Scan(&subID, &subImage)
		if err == nil {
			subscribed = true
			if artist.ImageURL == "" && strings.TrimSpace(subImage) != "" {
				artist.ImageURL = strings.TrimSpace(subImage)
			}
		} else if !errors.Is(err, sql.ErrNoRows) {
			return nil, wrapDB("check artist subscription exact", err)
		} else if strings.HasPrefix(artist.SourceID, "artist:") && artist.Provider != "" {
			// 3. Restricted safe legacy fallback:
			// ONLY for synthetic legacy source IDs, ONLY within the same provider,
			// and ONLY if the pairing is demonstrably unique (no same-name ambiguities).
			var subCount, artistCount int
			_ = c.db.QueryRowContext(ctx,
				`SELECT COUNT(*) FROM artist_subscriptions
				 WHERE provider = $1 AND LOWER(artist_name) = LOWER($2)`,
				artist.Provider, artist.Name).Scan(&subCount)

			_ = c.db.QueryRowContext(ctx,
				`SELECT COUNT(*) FROM artists
				 WHERE provider = $1 AND LOWER(name) = LOWER($2)`,
				artist.Provider, artist.Name).Scan(&artistCount)

			if subCount == 1 && artistCount == 1 {
				err = c.db.QueryRowContext(ctx,
					`SELECT id, artist_image_url FROM artist_subscriptions
					 WHERE provider = $1 AND LOWER(artist_name) = LOWER($2)`,
					artist.Provider, artist.Name).Scan(&subID, &subImage)
				if err == nil {
					subscribed = true
					if artist.ImageURL == "" && strings.TrimSpace(subImage) != "" {
						artist.ImageURL = strings.TrimSpace(subImage)
					}
				}
			}
		}
	}

	return &music.LibraryArtistDetail{
		Artist:         *artist,
		Releases:       releases,
		Tracks:         tracks,
		ReleaseCount:   len(releases),
		TrackCount:     len(tracks),
		TotalSizeBytes: totalSizeBytes,
		Subscribed:     subscribed,
		SubscriptionID: subID,
	}, nil
}

// GetLibraryReleaseDetail returns full details of a release with its local tracks and files.
func (c *Catalog) GetLibraryReleaseDetail(ctx context.Context, id string) (*music.LibraryReleaseDetail, error) {
	release, err := c.GetRelease(ctx, id)
	if err != nil {
		return nil, err
	}

	var artist *music.Artist
	row := c.db.QueryRowContext(ctx, `
		SELECT a.id, a.name, a.provider, a.source_id, a.source_url, CASE WHEN EXISTS(SELECT 1 FROM library_artwork ar WHERE ar.kind='artists' AND ar.entity_id=a.id) THEN '/api/v1/library/artists/'||a.id||'/artwork' ELSE a.image_url END
		FROM artists a
		JOIN releases r ON r.artist_id = a.id
		WHERE r.id = $1`, id)
	var a music.Artist
	if err := row.Scan(&a.ID, &a.Name, &a.Provider, &a.SourceID, &a.SourceURL, &a.ImageURL); err == nil {
		artist = &a
	} else if !errors.Is(err, sql.ErrNoRows) {
		return nil, wrapDB("get release artist", err)
	}

	tracks, _, err := c.ListTracksFiltered(ctx, TrackListFilter{
		ReleaseID: id,
		Limit:     100,
		Sort:      "track_number",
		Order:     "asc",
	})
	if err != nil {
		return nil, err
	}

	hashes, err := coverHashes(ctx, c.db, "releases", []string{id})
	if err != nil {
		return nil, err
	}
	release.CoverHash = hashes[id]

	var totalSize int64
	for _, t := range tracks {
		totalSize += t.FileSizeBytes
	}

	return &music.LibraryReleaseDetail{
		Release:        *release,
		Artist:         artist,
		Tracks:         tracks,
		TotalSizeBytes: totalSize,
	}, nil
}

// GetLibraryTrackDetail returns full metadata, associated file, and lyrics sidecar path for a track.
func (c *Catalog) GetLibraryTrackDetail(ctx context.Context, id string) (*music.LibraryTrackDetail, error) {
	track, err := c.GetTrack(ctx, id)
	if err != nil {
		return nil, err
	}

	if err := c.ApplyTrackOverride(ctx, track); err != nil {
		return nil, err
	}
	var (
		file       *music.File
		release    *music.Release
		artist     *music.Artist
		lyricsPath string
	)

	row := c.db.QueryRowContext(ctx, `SELECT `+fileColumns+` FROM files WHERE track_id = $1 ORDER BY `+fileDurationRankSQL("COALESCE((SELECT duration_ms FROM tracks WHERE id = $1), 0)", "files.duration_ms")+`, path LIMIT 1`, id)
	f, err := scanFile(row.Scan)
	if err == nil {
		file = &f
		if track.LyricsState == music.LyricsAvailableSynced {
			ext := filepath.Ext(f.Path)
			lyricsPath = strings.TrimSuffix(f.Path, ext) + ".lrc"
		} else if track.LyricsState == music.LyricsAvailablePlain {
			ext := filepath.Ext(f.Path)
			lyricsPath = strings.TrimSuffix(f.Path, ext) + ".txt"
		}
	} else if !errors.Is(err, sql.ErrNoRows) {
		return nil, wrapDB("get track file", err)
	}

	if track.ReleaseID != "" {
		rel, err := c.GetRelease(ctx, track.ReleaseID)
		if err == nil {
			release = rel
		}
	}

	var artistID string
	if err := c.db.QueryRowContext(ctx, `SELECT COALESCE(artist_id, '') FROM tracks WHERE id = $1`, id).Scan(&artistID); err == nil && artistID != "" {
		art, err := c.GetArtist(ctx, artistID)
		if err == nil {
			artist = art
		}
	}

	return &music.LibraryTrackDetail{
		Track:      *track,
		File:       file,
		Release:    release,
		Artist:     artist,
		LyricsPath: lyricsPath,
	}, nil
}

// GetLibraryAggregates computes high-level library statistics in fast database queries.
func (c *Catalog) GetLibraryAggregates(ctx context.Context) (
	artistCount, releaseCount, trackCount, fileCount int,
	totalBytes int64,
	lyricsCoverage map[music.LyricsState]int,
	codecBreakdown map[string]int,
	err error,
) {
	lyricsCoverage = make(map[music.LyricsState]int)
	codecBreakdown = make(map[string]int)

	err = c.db.QueryRowContext(ctx, `
		SELECT
			(SELECT COUNT(*) FROM artists),
			(SELECT COUNT(*) FROM releases),
			(SELECT COUNT(*) FROM tracks),
			(SELECT COUNT(*) FROM files),
			(SELECT COALESCE(SUM(size_bytes), 0) FROM files)
	`).Scan(&artistCount, &releaseCount, &trackCount, &fileCount, &totalBytes)
	if err != nil {
		return 0, 0, 0, 0, 0, nil, nil, wrapDB("get library counts", err)
	}

	lRows, err := c.db.QueryContext(ctx, `SELECT lyrics_state, COUNT(*) FROM tracks GROUP BY lyrics_state`)
	if err != nil {
		return 0, 0, 0, 0, 0, nil, nil, wrapDB("get lyrics coverage", err)
	}
	defer lRows.Close()
	for lRows.Next() {
		var (
			st  string
			cnt int
		)
		if err := lRows.Scan(&st, &cnt); err != nil {
			return 0, 0, 0, 0, 0, nil, nil, wrapDB("scan lyrics coverage", err)
		}
		lyricsCoverage[music.LyricsState(st)] = cnt
	}
	if err := lRows.Err(); err != nil {
		return 0, 0, 0, 0, 0, nil, nil, wrapDB("get lyrics coverage", err)
	}

	cRows, err := c.db.QueryContext(ctx, `SELECT codec, COUNT(*) FROM files WHERE codec != '' GROUP BY codec`)
	if err != nil {
		return 0, 0, 0, 0, 0, nil, nil, wrapDB("get codec breakdown", err)
	}
	defer cRows.Close()
	for cRows.Next() {
		var (
			codec string
			cnt   int
		)
		if err := cRows.Scan(&codec, &cnt); err != nil {
			return 0, 0, 0, 0, 0, nil, nil, wrapDB("scan codec breakdown", err)
		}
		codecBreakdown[codec] = cnt
	}
	if err := cRows.Err(); err != nil {
		return 0, 0, 0, 0, 0, nil, nil, wrapDB("get codec breakdown", err)
	}

	return artistCount, releaseCount, trackCount, fileCount, totalBytes, lyricsCoverage, codecBreakdown, nil
}
