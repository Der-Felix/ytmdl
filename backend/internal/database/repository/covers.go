package repository

import (
	"context"
	"database/sql"
	"errors"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/covers"
	"ytdm/backend/internal/database"
	"ytdm/backend/internal/music"
)

// CoverSource reads in one query everything needed to find the cover of an
// artist, a release or a track: what was recorded about it, the uploaded image
// if there is one, and otherwise one audio file of each folder to look in. A
// track shows the uploaded image of its release.
func (c *Catalog) CoverSource(ctx context.Context, kind, id string) (covers.Source, error) {
	owner := map[string]string{"artists": "t.artist_id", "releases": "t.release_id", "tracks": "t.id"}[kind]
	if owner == "" {
		return covers.Source{}, apperr.New(apperr.CodeInvalidRequest, "Unknown artwork kind.")
	}
	coverKind, coverID := "$2::text", "$1::text"
	if kind == "tracks" {
		coverKind, coverID = "'releases'", "(SELECT release_id FROM tracks WHERE id = $1)"
	}
	args := []any{id}
	if kind != "tracks" {
		args = append(args, kind)
	}
	var (
		src      covers.Source
		uploaded sql.NullTime
		paths    string
	)
	err := c.db.QueryRowContext(ctx, `
		SELECT COALESCE(c.hash, ''), COALESCE(c.source, ''), COALESCE(c.size_bytes, 0), COALESCE(c.mtime_ns, 0),
		       a.image, a.updated_at,
		       COALESCE(CASE WHEN a.image IS NULL THEN to_json(ARRAY(
		           SELECT MIN(f.path) FROM files f JOIN tracks t ON t.id = f.track_id
		           WHERE `+owner+` = $1 AND f.path != ''
		           GROUP BY regexp_replace(f.path, '/[^/]+$', '') ORDER BY MIN(f.path) LIMIT 64)) END, '[]')::text
		FROM (SELECT `+coverKind+` AS kind, `+coverID+` AS entity_id) e
		LEFT JOIN library_covers c ON c.kind = e.kind AND c.entity_id = e.entity_id
		LEFT JOIN library_artwork a ON a.kind = e.kind AND a.entity_id = e.entity_id`, args...).
		Scan(&src.Known.Hash, &src.Known.Path, &src.Known.Size, &src.Known.ModTimeNS, &src.Uploaded, &uploaded, &paths)
	if err != nil {
		return covers.Source{}, wrapDB("find the cover", err)
	}
	src.AudioPaths = decodeStrings(paths)
	if uploaded.Valid {
		src.UploadedAt = uploaded.Time
	}
	return src, nil
}

// RecordCover stores what was found out about a cover. For an uploaded image,
// uploadedAt names the version that was read: when it has been replaced since,
// nothing is stored.
func (c *Catalog) RecordCover(ctx context.Context, kind, id string, known covers.Known, uploadedAt time.Time) error {
	table := "releases"
	if kind == "artists" {
		table = "artists"
	}
	var err error
	if known.Path == "" {
		_, err = c.db.ExecContext(ctx, `
			INSERT INTO library_covers (kind, entity_id, hash)
			SELECT kind, entity_id, $3 FROM library_artwork WHERE kind = $1 AND entity_id = $2 AND updated_at = $4 FOR SHARE
			ON CONFLICT (kind, entity_id) DO UPDATE SET hash = EXCLUDED.hash, source = '', size_bytes = 0, mtime_ns = 0`,
			kind, id, known.Hash, uploadedAt)
	} else {
		// Only for an entity that still exists, as the row is removed with it,
		// and only while there is no uploaded image. SetCustomArtwork locks the
		// entity as well, so the second statement sees an upload that was
		// finished while this waited.
		err = c.db.WithTx(ctx, func(tx *sql.Tx) error {
			var found int
			err := tx.QueryRowContext(ctx, `SELECT 1 FROM `+table+` WHERE id = $1 FOR KEY SHARE`, id).Scan(&found)
			if errors.Is(err, sql.ErrNoRows) {
				return nil
			}
			if err != nil {
				return err
			}
			_, err = tx.ExecContext(ctx, `
				INSERT INTO library_covers (kind, entity_id, hash, source, size_bytes, mtime_ns)
				SELECT $1, $2, $3, $4, $5, $6
				WHERE NOT EXISTS (SELECT 1 FROM library_artwork WHERE kind = $1 AND entity_id = $2)
				ON CONFLICT (kind, entity_id) DO UPDATE SET hash = EXCLUDED.hash, source = EXCLUDED.source,
				    size_bytes = EXCLUDED.size_bytes, mtime_ns = EXCLUDED.mtime_ns`,
				kind, id, known.Hash, known.Path, known.Size, known.ModTimeNS)
			return err
		})
	}
	if err != nil {
		return wrapDB("record the cover", err)
	}
	return nil
}

// ForgetCover drops what is known about the cover of an artist or a release,
// for a release also that of the artists that may show it, and returns the
// hashes it dropped.
func (c *Catalog) ForgetCover(ctx context.Context, kind, id string) ([]string, error) {
	return c.forgetCovers(ctx, `DELETE FROM library_covers
		WHERE (kind = $1 AND entity_id = $2)
		   OR ($1 = 'releases' AND kind = 'artists' AND source <> '' AND entity_id IN (
		        SELECT artist_id FROM releases WHERE id = $2 UNION SELECT artist_id FROM tracks WHERE release_id = $2))
		RETURNING hash`, kind, id)
}

// ForgetCoverFile drops everything learned from one image file.
func (c *Catalog) ForgetCoverFile(ctx context.Context, path string) ([]string, error) {
	return c.forgetCovers(ctx, `DELETE FROM library_covers WHERE source = $1 AND source <> '' RETURNING hash`, path)
}

func (c *Catalog) forgetCovers(ctx context.Context, query string, args ...any) ([]string, error) {
	rows, err := c.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, wrapDB("forget covers", err)
	}
	defer rows.Close()
	var hashes []string
	for rows.Next() {
		var hash string
		if err := rows.Scan(&hash); err != nil {
			return nil, wrapDB("forget covers", err)
		}
		hashes = append(hashes, hash)
	}
	return hashes, rows.Err()
}

// CoverHashesInUse returns those of the given hashes that a cover still has.
func (c *Catalog) CoverHashesInUse(ctx context.Context, hashes []string) (map[string]bool, error) {
	rows, err := c.db.QueryContext(ctx, `SELECT DISTINCT hash FROM library_covers WHERE hash = ANY($1)`, hashes)
	if err != nil {
		return nil, wrapDB("look up cover hashes", err)
	}
	defer rows.Close()
	used := make(map[string]bool, len(hashes))
	for rows.Next() {
		var hash string
		if err := rows.Scan(&hash); err != nil {
			return nil, wrapDB("look up cover hashes", err)
		}
		used[hash] = true
	}
	return used, rows.Err()
}

// CoverFiles lists the image files covers were read from, after the given path.
func (c *Catalog) CoverFiles(ctx context.Context, after string, limit int) ([]covers.Known, error) {
	rows, err := c.db.QueryContext(ctx, `SELECT source, MIN(hash), MIN(size_bytes), MIN(mtime_ns) FROM library_covers
		WHERE source > $1 GROUP BY source ORDER BY source LIMIT $2`, after, limit)
	if err != nil {
		return nil, wrapDB("list cover files", err)
	}
	defer rows.Close()
	var out []covers.Known
	for rows.Next() {
		var k covers.Known
		if err := rows.Scan(&k.Path, &k.Hash, &k.Size, &k.ModTimeNS); err != nil {
			return nil, wrapDB("list cover files", err)
		}
		out = append(out, k)
	}
	return out, rows.Err()
}

// coverHashes looks up the known cover hashes of artists or releases.
func coverHashes(ctx context.Context, db *database.DB, kind string, ids []string) (map[string]string, error) {
	out := make(map[string]string, len(ids))
	if len(ids) == 0 {
		return out, nil
	}
	rows, err := db.QueryContext(ctx, `SELECT entity_id, hash FROM library_covers WHERE kind = $1 AND entity_id = ANY($2)`, kind, ids)
	if err != nil {
		return nil, wrapDB("look up covers", err)
	}
	defer rows.Close()
	for rows.Next() {
		var id, hash string
		if err := rows.Scan(&id, &hash); err != nil {
			return nil, wrapDB("look up covers", err)
		}
		out[id] = hash
	}
	return out, rows.Err()
}

// fillCoverHashes sets the cover hash of every item whose cover is known.
// entity returns the artist or release the cover belongs to, and the field.
func fillCoverHashes[T any](ctx context.Context, db *database.DB, kind string, items []T, entity func(*T) (string, *string)) error {
	ids, seen := make([]string, 0, len(items)), map[string]bool{}
	for i := range items {
		if id, _ := entity(&items[i]); id != "" && !seen[id] {
			seen[id] = true
			ids = append(ids, id)
		}
	}
	hashes, err := coverHashes(ctx, db, kind, ids)
	if err != nil {
		return err
	}
	for i := range items {
		id, field := entity(&items[i])
		*field = hashes[id]
	}
	return nil
}

func fillTrackCovers(ctx context.Context, db *database.DB, tracks []music.LibraryTrack) error {
	return fillCoverHashes(ctx, db, "releases", tracks, func(t *music.LibraryTrack) (string, *string) { return t.ReleaseID, &t.CoverHash })
}

func fillMixCovers(ctx context.Context, db *database.DB, mixes []PersonalMix) error {
	var ids []string
	for _, m := range mixes {
		ids = append(ids, m.CoverReleaseIDs...)
	}
	hashes, err := coverHashes(ctx, db, "releases", ids)
	if err != nil {
		return err
	}
	for i := range mixes {
		mixes[i].CoverHashes = make([]string, len(mixes[i].CoverReleaseIDs))
		for j, id := range mixes[i].CoverReleaseIDs {
			mixes[i].CoverHashes[j] = hashes[id]
		}
	}
	return nil
}

func fillReleaseCovers(ctx context.Context, db *database.DB, releases []music.LibraryRelease) error {
	return fillCoverHashes(ctx, db, "releases", releases, func(r *music.LibraryRelease) (string, *string) { return r.ID, &r.CoverHash })
}

func fillArtistCovers(ctx context.Context, db *database.DB, artists []music.LibraryArtist) error {
	return fillCoverHashes(ctx, db, "artists", artists, func(a *music.LibraryArtist) (string, *string) { return a.ID, &a.CoverHash })
}
