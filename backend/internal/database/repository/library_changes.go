package repository

import (
	"context"
	"database/sql"
	"encoding/base64"
	"encoding/json"
	"errors"
	"time"

	"ytdm/backend/internal/apperr"
)

// ChangeRetention is how long changes are kept. A client that was away for
// longer fetches the library anew.
const ChangeRetention = 90 * 24 * time.Hour

const (
	changedArtist = iota + 1
	changedRelease
	changedTrack
	changeKinds
)

// A copy sends the tracks release by release, because equal names next to each
// other compress well, and those without a release last.
const (
	copyLooseTracks = changedTrack + 1
	copyDone        = changedTrack + 2
)

// SyncArtist is an artist as clients copy it.
type SyncArtist struct {
	ID        string    `json:"id"`
	Name      string    `json:"name"`
	SortKey   string    `json:"sort_key"`
	Genres    []string  `json:"genres,omitempty"`
	CoverHash string    `json:"cover_hash,omitempty"`
	CreatedAt time.Time `json:"created_at"`
}

// SyncRelease is a release as clients copy it.
type SyncRelease struct {
	ID          string    `json:"id"`
	ArtistID    string    `json:"artist_id,omitempty"`
	Title       string    `json:"title"`
	AlbumArtist string    `json:"album_artist"`
	ReleaseType string    `json:"release_type"`
	Year        int       `json:"year,omitempty"`
	TitleKey    string    `json:"title_key"`
	ArtistKey   string    `json:"artist_key"`
	CoverHash   string    `json:"cover_hash,omitempty"`
	CreatedAt   time.Time `json:"created_at"`
}

// SyncTrack is a track as clients copy it. Artists is nil when the album artist
// is the only one. Nothing is left out because the release has it: a client may
// get a track and its release at different moments.
type SyncTrack struct {
	ID          string    `json:"id"`
	ReleaseID   string    `json:"release_id,omitempty"`
	ArtistID    string    `json:"artist_id,omitempty"`
	Title       string    `json:"title"`
	Artists     []string  `json:"artists,omitzero"`
	Album       string    `json:"album,omitempty"`
	AlbumArtist string    `json:"album_artist,omitempty"`
	DiscNumber  int       `json:"disc_number,omitempty"`
	TrackNumber int       `json:"track_number,omitempty"`
	DurationMS  int       `json:"duration_ms"`
	Year        int       `json:"year,omitempty"`
	LyricsState string    `json:"lyrics_state"`
	Codec       string    `json:"codec,omitempty"`
	SizeBytes   int64     `json:"size_bytes,omitempty"`
	TitleKey    string    `json:"title_key"`
	AlbumKey    string    `json:"album_key,omitempty"`
	ArtistKey   string    `json:"artist_key,omitempty"`
	CreatedAt   time.Time `json:"created_at"`
}

// SyncDeleted names what is gone.
type SyncDeleted struct {
	Artists  []string `json:"artists"`
	Releases []string `json:"releases"`
	Tracks   []string `json:"tracks"`
}

// LibraryChanges is one answer to a client that copies the library.
type LibraryChanges struct {
	Artists  []SyncArtist  `json:"artists"`
	Releases []SyncRelease `json:"releases"`
	Tracks   []SyncTrack   `json:"tracks"`
	Deleted  SyncDeleted   `json:"deleted"`

	// Cursor is where the next request goes on, HasMore that there is already
	// more to fetch, and Full that this belongs to a complete copy.
	Cursor  string `json:"-"`
	HasMore bool   `json:"-"`
	Full    bool   `json:"-"`
}

// syncCursor is the place of a client. While it fetches the complete library,
// Kind and ID name the last row it got and XID the number its copy starts at:
// changes from there on follow when the copy is complete. After that, XID, Kind
// and ID name the last change it got. Release is the release of the last track
// while the tracks are copied.
type syncCursor struct {
	Start string `json:"s"`
	Mark  int64  `json:"m"`
	Full  bool   `json:"f,omitempty"`
	XID   int64  `json:"x"`
	Kind  int    `json:"k,omitempty"`
	ID    string `json:"i,omitempty"`

	Release string `json:"r,omitempty"`
}

func (c syncCursor) encode() (string, error) {
	raw, err := json.Marshal(c)
	return base64.RawURLEncoding.EncodeToString(raw), wrapDB("write sync cursor", err)
}

func decodeSyncCursor(value string) (syncCursor, error) {
	var c syncCursor
	raw, err := base64.RawURLEncoding.DecodeString(value)
	if err != nil || json.Unmarshal(raw, &c) != nil || c.Start == "" || c.XID < 0 || c.Kind < 0 || c.Kind > copyDone {
		return c, apperr.New(apperr.CodeInvalidRequest, "Unbekannter cursor.")
	}
	return c, nil
}

func errSyncExpired() error {
	return apperr.New(apperr.CodeSyncCursorExpired, "Der Stand ist zu alt oder passt nicht mehr zu dieser Bibliothek. Bitte die Bibliothek neu laden.")
}

// Changes returns what changed since a cursor, at most limit rows. Without a
// cursor it returns the beginning of the whole library.
func (c *Catalog) Changes(ctx context.Context, value string, limit int) (*LibraryChanges, error) {
	limit = clampLimit(limit, 2000, 5000)
	out := &LibraryChanges{
		Artists: []SyncArtist{}, Releases: []SyncRelease{}, Tracks: []SyncTrack{},
		Deleted: SyncDeleted{Artists: []string{}, Releases: []string{}, Tracks: []string{}},
	}
	var at syncCursor
	if value != "" {
		var err error
		if at, err = decodeSyncCursor(value); err != nil {
			return nil, err
		}
	}
	// Everything of one answer is read at the same moment.
	tx, err := c.db.BeginTx(ctx, &sql.TxOptions{Isolation: sql.LevelRepeatableRead, ReadOnly: true})
	if err != nil {
		return nil, wrapDB("begin sync", err)
	}
	defer func() { _ = tx.Rollback() }()

	var (
		horizon, purgedBefore, mark int64
		start                       string
	)
	if err := tx.QueryRowContext(ctx, `
		SELECT pg_snapshot_xmin(pg_current_snapshot())::text::bigint + xid_offset, purged_before, mark,
			(SELECT token FROM library_sync_starts ORDER BY id DESC LIMIT 1)
		FROM library_sync_state`).Scan(&horizon, &purgedBefore, &mark, &start); err != nil {
		return nil, wrapDB("read sync state", err)
	}
	if value == "" {
		at = syncCursor{Full: true, XID: horizon, Kind: changedArtist}
	} else {
		// The last mark that answers before the next start can have, or the
		// last one given when there was no other start.
		var known int64
		err := tx.QueryRowContext(ctx, `
			SELECT COALESCE((SELECT n.mark FROM library_sync_starts n WHERE n.id > s.id ORDER BY n.id LIMIT 1), $2)
			FROM library_sync_starts s WHERE s.token = $1`, at.Start, mark).Scan(&known)
		if errors.Is(err, sql.ErrNoRows) || (err == nil && at.Mark > known) || at.XID < purgedBefore {
			return nil, errSyncExpired()
		}
		if err != nil {
			return nil, wrapDB("read sync starts", err)
		}
	}

	out.Full = at.Full
	if at.Full {
		err = c.copyLibrary(ctx, tx, &at, limit, out)
	} else {
		err = c.readChanges(ctx, tx, &at, horizon, limit, out)
	}
	if err != nil {
		return nil, err
	}
	if err := tx.Commit(); err != nil {
		return nil, wrapDB("finish sync", err)
	}

	// The answer is counted after it was read: a backup that has the count also
	// has everything the answer contains.
	if err := c.db.QueryRowContext(ctx, `
		UPDATE library_sync_state SET mark = mark + 1, horizon = GREATEST(horizon, $1) RETURNING mark`, horizon).Scan(&at.Mark); err != nil {
		return nil, wrapDB("count sync answer", err)
	}
	at.Start = start
	out.Cursor, err = at.encode()
	return out, err
}

// copyLibrary reads the next rows of the whole library, ordered by kind and id.
func (c *Catalog) copyLibrary(ctx context.Context, tx *sql.Tx, at *syncCursor, limit int, out *LibraryChanges) error {
	out.HasMore = true
	for rest := limit; rest > 0; {
		var (
			count int
			err   error
		)
		switch at.Kind {
		case changedArtist:
			out.Artists, err = readSyncArtists(ctx, tx, `a.id > $1 ORDER BY a.id LIMIT $2`, at.ID, rest)
			if count = len(out.Artists); count > 0 {
				at.ID = out.Artists[count-1].ID
			}
		case changedRelease:
			out.Releases, err = readSyncReleases(ctx, tx, `r.id > $1 ORDER BY r.id LIMIT $2`, at.ID, rest)
			if count = len(out.Releases); count > 0 {
				at.ID = out.Releases[count-1].ID
			}
		case changedTrack:
			out.Tracks, err = readSyncTracks(ctx, tx, `(i.release_id, i.track_id) > ($1, $2) ORDER BY i.release_id, i.track_id LIMIT $3`, at.Release, at.ID, rest)
			if count = len(out.Tracks); count > 0 {
				at.Release, at.ID = out.Tracks[count-1].ReleaseID, out.Tracks[count-1].ID
			}
		case copyLooseTracks:
			var loose []SyncTrack
			loose, err = readSyncTracks(ctx, tx, `i.release_id IS NULL AND i.track_id > $1 ORDER BY i.track_id LIMIT $2`, at.ID, rest)
			if count = len(loose); count > 0 {
				at.ID = loose[count-1].ID
				out.Tracks = append(out.Tracks, loose...)
			}
		default:
			// The copy is complete. What changed meanwhile comes next.
			*at = syncCursor{XID: at.XID}
			return nil
		}
		if err != nil {
			return err
		}
		if count < rest {
			at.Kind, at.Release, at.ID = at.Kind+1, "", ""
		}
		rest -= count
	}
	return nil
}

// readChanges reads the next entries of library_changes and the rows they name.
func (c *Catalog) readChanges(ctx context.Context, tx *sql.Tx, at *syncCursor, horizon int64, limit int, out *LibraryChanges) error {
	rows, err := tx.QueryContext(ctx, `
		SELECT xid, kind, id FROM library_changes
		WHERE (xid, kind, id) > ($1::bigint, $2::smallint, $3::text) AND xid < $4
		ORDER BY xid, kind, id LIMIT $5`, at.XID, at.Kind, at.ID, horizon, limit+1)
	if err != nil {
		return wrapDB("read changes", err)
	}
	defer rows.Close()
	changed := [changeKinds]map[string]bool{{}, {}, {}, {}}
	for count := 0; rows.Next(); count++ {
		if count == limit {
			out.HasMore = true
			break
		}
		if err := rows.Scan(&at.XID, &at.Kind, &at.ID); err != nil {
			return wrapDB("read change", err)
		}
		changed[at.Kind][at.ID] = true
	}
	if err := rows.Err(); err != nil {
		return wrapDB("read changes", err)
	}
	if err := rows.Close(); err != nil {
		return wrapDB("read changes", err)
	}
	if !out.HasMore {
		// Everything before the horizon is told.
		*at = syncCursor{XID: max(at.XID, horizon)}
	}

	if ids := changed[changedArtist]; len(ids) > 0 {
		if out.Artists, err = readSyncArtists(ctx, tx, `a.id = ANY($1) ORDER BY a.id`, keysOf(ids)); err != nil {
			return err
		}
		for _, a := range out.Artists {
			delete(ids, a.ID)
		}
		out.Deleted.Artists = keysOf(ids)
	}
	if ids := changed[changedRelease]; len(ids) > 0 {
		if out.Releases, err = readSyncReleases(ctx, tx, `r.id = ANY($1) ORDER BY r.id`, keysOf(ids)); err != nil {
			return err
		}
		for _, r := range out.Releases {
			delete(ids, r.ID)
		}
		out.Deleted.Releases = keysOf(ids)
	}
	if ids := changed[changedTrack]; len(ids) > 0 {
		if out.Tracks, err = readSyncTracks(ctx, tx, `t.id = ANY($1) ORDER BY t.id`, keysOf(ids)); err != nil {
			return err
		}
		for _, t := range out.Tracks {
			delete(ids, t.ID)
		}
		out.Deleted.Tracks = keysOf(ids)
	}
	return nil
}

func keysOf(set map[string]bool) []string {
	out := make([]string, 0, len(set))
	for key := range set {
		out = append(out, key)
	}
	return out
}

func readSyncArtists(ctx context.Context, tx *sql.Tx, which string, args ...any) ([]SyncArtist, error) {
	rows, err := tx.QueryContext(ctx, `
		SELECT a.id, a.name, i.sort_key, a.genres_json, COALESCE(c.hash, ''), a.created_at
		FROM artists a JOIN artist_index i ON i.artist_id = a.id
		LEFT JOIN library_covers c ON c.kind = 'artists' AND c.entity_id = a.id
		WHERE `+which, args...)
	if err != nil {
		return nil, wrapDB("read changed artists", err)
	}
	defer rows.Close()
	out := []SyncArtist{}
	for rows.Next() {
		var a SyncArtist
		var genres string
		if err := rows.Scan(&a.ID, &a.Name, &a.SortKey, &genres, &a.CoverHash, &a.CreatedAt); err != nil {
			return nil, wrapDB("read changed artist", err)
		}
		a.Genres, a.CreatedAt = decodeStrings(genres), a.CreatedAt.UTC()
		out = append(out, a)
	}
	return out, wrapDB("read changed artists", rows.Err())
}

func readSyncReleases(ctx context.Context, tx *sql.Tx, which string, args ...any) ([]SyncRelease, error) {
	rows, err := tx.QueryContext(ctx, `
		SELECT r.id, COALESCE(r.artist_id, ''), r.title, r.album_artist, r.release_type, r.year,
			i.title_key, i.artist_key, COALESCE(c.hash, ''), r.created_at
		FROM releases r JOIN release_index i ON i.release_id = r.id
		LEFT JOIN library_covers c ON c.kind = 'releases' AND c.entity_id = r.id
		WHERE `+which, args...)
	if err != nil {
		return nil, wrapDB("read changed releases", err)
	}
	defer rows.Close()
	out := []SyncRelease{}
	for rows.Next() {
		var r SyncRelease
		if err := rows.Scan(&r.ID, &r.ArtistID, &r.Title, &r.AlbumArtist, &r.ReleaseType, &r.Year,
			&r.TitleKey, &r.ArtistKey, &r.CoverHash, &r.CreatedAt); err != nil {
			return nil, wrapDB("read changed release", err)
		}
		r.CreatedAt = r.CreatedAt.UTC()
		out = append(out, r)
	}
	return out, wrapDB("read changed releases", rows.Err())
}

func readSyncTracks(ctx context.Context, tx *sql.Tx, which string, args ...any) ([]SyncTrack, error) {
	rows, err := tx.QueryContext(ctx, `
		SELECT t.id, COALESCE(t.release_id, ''), COALESCE(t.artist_id, ''), t.title,
			COALESCE(o.artists_json, t.artists_json), COALESCE(o.album, t.album), COALESCE(o.album_artist, t.album_artist),
			t.disc_number, t.track_number, t.duration_ms, COALESCE(o.year, t.year), t.lyrics_state,
			COALESCE(f.codec, ''), COALESCE(f.size_bytes, 0), i.title_key, i.album_key, i.artist_key, t.created_at
		FROM tracks t JOIN track_index i ON i.track_id = t.id
		LEFT JOIN track_overrides o ON o.track_id = t.id
		`+primaryFileJoin+`
		WHERE `+which, args...)
	if err != nil {
		return nil, wrapDB("read changed tracks", err)
	}
	defer rows.Close()
	out := []SyncTrack{}
	for rows.Next() {
		var t SyncTrack
		var artists string
		if err := rows.Scan(&t.ID, &t.ReleaseID, &t.ArtistID, &t.Title, &artists, &t.Album, &t.AlbumArtist,
			&t.DiscNumber, &t.TrackNumber, &t.DurationMS, &t.Year, &t.LyricsState, &t.Codec, &t.SizeBytes,
			&t.TitleKey, &t.AlbumKey, &t.ArtistKey, &t.CreatedAt); err != nil {
			return nil, wrapDB("read changed track", err)
		}
		if t.Artists = decodeStrings(artists); len(t.Artists) == 1 && t.Artists[0] == t.AlbumArtist {
			t.Artists = nil
		}
		t.CreatedAt = t.CreatedAt.UTC()
		out = append(out, t)
	}
	return out, wrapDB("read changed tracks", rows.Err())
}

// StartChanges notes a start of the server. It must run before anything
// changes the library. In a database that was restored into another PostgreSQL
// server, transaction ids are lower than before; they are moved up, so that
// new changes still come after the old ones.
func (c *Catalog) StartChanges(ctx context.Context) error {
	return c.db.WithTx(ctx, func(tx *sql.Tx) error {
		if _, err := tx.ExecContext(ctx, `
			UPDATE library_sync_state SET xid_offset = GREATEST(xid_offset,
				GREATEST(horizon, purged_before, (SELECT COALESCE(max(xid), 0) + 1 FROM library_changes))
					- pg_current_xact_id()::text::bigint)`); err != nil {
			return wrapDB("prepare sync", err)
		}
		_, err := tx.ExecContext(ctx, `INSERT INTO library_sync_starts (mark) SELECT mark FROM library_sync_state`)
		return wrapDB("note server start", err)
	})
}

// ChangesHorizon is how far readers of the changes may see, and the next number
// there will be. When nothing is being written the two are the same.
func (c *Catalog) ChangesHorizon(ctx context.Context) (horizon, next int64, err error) {
	err = c.db.QueryRowContext(ctx, `SELECT pg_snapshot_xmin(s)::text::bigint, pg_snapshot_xmax(s)::text::bigint FROM pg_current_snapshot() s`).Scan(&horizon, &next)
	return horizon, next, wrapDB("read sync horizon", err)
}

// TidyChanges keeps the last entry of every artist, release and track, and
// nothing older than ChangeRetention.
func (c *Catalog) TidyChanges(ctx context.Context) (int64, error) {
	var removed int64
	err := c.db.WithTx(ctx, func(tx *sql.Tx) error {
		before := time.Now().Add(-ChangeRetention)
		result, err := tx.ExecContext(ctx, `
			WITH last AS (SELECT kind, id, max(xid) AS xid FROM library_changes GROUP BY kind, id HAVING count(*) > 1)
			DELETE FROM library_changes c USING last
			WHERE c.kind = last.kind AND c.id = last.id AND c.xid < last.xid`)
		if err != nil {
			return wrapDB("tidy changes", err)
		}
		removed, _ = result.RowsAffected()
		var old int64
		if err := tx.QueryRowContext(ctx, `
			WITH old AS (DELETE FROM library_changes WHERE changed_at < $1 RETURNING xid),
			known AS (UPDATE library_sync_state SET purged_before = GREATEST(purged_before, (SELECT max(xid) + 1 FROM old))
				WHERE EXISTS (SELECT 1 FROM old))
			SELECT count(*) FROM old`, before).Scan(&old); err != nil {
			return wrapDB("remove old changes", err)
		}
		removed += old
		// A start can go when the one after it is older than every cursor that
		// is still good.
		_, err = tx.ExecContext(ctx, `
			DELETE FROM library_sync_starts s WHERE EXISTS (
				SELECT 1 FROM library_sync_starts n WHERE n.id > s.id AND n.started_at < $1)`, before)
		return wrapDB("remove old server starts", err)
	})
	return removed, err
}
