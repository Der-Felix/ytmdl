package repository

import (
	"context"
	"database/sql"
	"embed"
	"strings"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/music"
)

// Radio seed kinds.
const (
	RadioSeedTrack    = "track"
	RadioSeedArtist   = "artist"
	RadioSeedRelease  = "release"
	RadioSeedGenre    = "genre"
	RadioSeedPersonal = "personal"
)

const (
	// RadioDefaultLimit is how many tracks one radio request returns unless
	// asked for fewer or more.
	RadioDefaultLimit = 50
	// RadioMaxLimit bounds one radio computation; a station is at most this
	// long.
	RadioMaxLimit = 500
	// RadioMaxExclude bounds the track ids a client may exclude per request.
	RadioMaxExclude = 500
)

// RadioRequest selects a radio. At most one of TrackID, ArtistID and
// ReleaseID is the seed; Genre alone makes a genre radio and, with a seed,
// filters it. Without any of them the radio is personal.
type RadioRequest struct {
	User      string
	TrackID   string
	ArtistID  string
	ReleaseID string
	Genre     string
	// Nonce varies the shuffle; the same nonce gives the same order.
	Nonce string
	// Limit is the number of tracks (1–RadioMaxLimit, default 50).
	Limit int
	// Exclude lists track ids that must not be returned (already played or
	// queued by the client).
	Exclude []string
}

// RadioSeed describes what a radio started from.
type RadioSeed struct {
	Kind string `json:"kind"`
	// ID is the track, artist or release id; empty for genre and personal.
	ID   string `json:"id,omitempty"`
	Name string `json:"name"`
}

// RadioResult is a computed radio.
type RadioResult struct {
	Title    string
	Seed     RadioSeed
	TrackIDs []string
}

// LocalRadio uses only locally available songs and this user's preferences.
//
// Without a seed it is a personal radio (optionally limited to one genre):
// genre/artist affinity is balanced with variety, a penalty for recent plays
// and a penalty for tracks the user skipped (see SkipPenalty).
//
// With a seed (the web player's autoplay and song radio, the Apple app's
// radio) the result stays near the seed; see seedRadioSQL for the tiers.
func (c *Catalog) LocalRadio(ctx context.Context, user, seed, genre, nonce string) ([]music.LibraryTrack, error) {
	res, err := c.Radio(ctx, RadioRequest{User: user, TrackID: seed, Genre: genre, Nonce: nonce})
	if err != nil {
		return nil, err
	}
	return c.TracksByIDs(ctx, res.TrackIDs)
}

// Radio computes a radio: its title, its seed and the ordered track ids.
// Excluded artists, genres and recordings (see listening_exclusions) never
// appear, whatever the seed.
func (c *Catalog) Radio(ctx context.Context, req RadioRequest) (*RadioResult, error) {
	req.TrackID, req.ArtistID, req.ReleaseID = strings.TrimSpace(req.TrackID), strings.TrimSpace(req.ArtistID), strings.TrimSpace(req.ReleaseID)
	req.Genre = strings.TrimSpace(req.Genre)
	if len(req.TrackID) > 200 || len(req.ArtistID) > 200 || len(req.ReleaseID) > 200 || len(req.Nonce) > 100 {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Ungültige Radio-Auswahl.")
	}
	seeds := 0
	for _, s := range []string{req.TrackID, req.ArtistID, req.ReleaseID} {
		if s != "" {
			seeds++
		}
	}
	if seeds > 1 {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Bitte nur einen Ausgangspunkt für das Radio angeben.")
	}
	if _, err := NormalizeGenres([]string{req.Genre}); err != nil {
		return nil, err
	}
	if req.Limit <= 0 {
		req.Limit = RadioDefaultLimit
	}
	req.Limit = min(req.Limit, RadioMaxLimit)
	if len(req.Exclude) > RadioMaxExclude {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Zu viele ausgeschlossene Titel (höchstens 500).")
	}
	exclude := make([]string, 0, len(req.Exclude))
	for _, id := range req.Exclude {
		if id = strings.TrimSpace(id); id != "" && len(id) <= 200 {
			exclude = append(exclude, id)
		}
	}

	res := &RadioResult{}
	query, seedID := generalRadioSQL, ""
	switch {
	case req.TrackID != "":
		var title string
		err := c.db.QueryRowContext(ctx, `SELECT title FROM tracks WHERE id=$1 AND EXISTS(SELECT 1 FROM files WHERE track_id=$1)`, req.TrackID).Scan(&title)
		if err == sql.ErrNoRows {
			return nil, apperr.New(apperr.CodeTrackNotFound, "Ausgangstitel ist nicht mehr verfügbar.")
		}
		if err != nil {
			return nil, err
		}
		res.Seed = RadioSeed{Kind: RadioSeedTrack, ID: req.TrackID, Name: title}
		query, seedID = seedRadioQuery(trackSeedSQL), req.TrackID
	case req.ArtistID != "":
		var name string
		err := c.db.QueryRowContext(ctx, `SELECT name FROM artists WHERE id=$1`, req.ArtistID).Scan(&name)
		if err == sql.ErrNoRows {
			return nil, apperr.New(apperr.CodeArtistNotFound, "Künstler nicht gefunden.")
		}
		if err != nil {
			return nil, err
		}
		res.Seed = RadioSeed{Kind: RadioSeedArtist, ID: req.ArtistID, Name: name}
		query, seedID = seedRadioQuery(artistSeedSQL), req.ArtistID
	case req.ReleaseID != "":
		var title string
		err := c.db.QueryRowContext(ctx, `SELECT title FROM releases WHERE id=$1`, req.ReleaseID).Scan(&title)
		if err == sql.ErrNoRows {
			return nil, apperr.New(apperr.CodeReleaseNotFound, "Album nicht gefunden.")
		}
		if err != nil {
			return nil, err
		}
		res.Seed = RadioSeed{Kind: RadioSeedRelease, ID: req.ReleaseID, Name: title}
		query, seedID = seedRadioQuery(releaseSeedSQL), req.ReleaseID
	case req.Genre != "":
		res.Seed = RadioSeed{Kind: RadioSeedGenre, Name: req.Genre}
	default:
		res.Seed = RadioSeed{Kind: RadioSeedPersonal, Name: "Dein Radio"}
	}
	res.Title = "Radio: " + res.Seed.Name
	if res.Seed.Kind == RadioSeedPersonal {
		res.Title = res.Seed.Name
	}

	rows, err := c.db.QueryContext(ctx, query, req.User, seedID, req.Genre, req.Nonce, exclude, req.Limit)
	if err != nil {
		return nil, wrapDB("radio", err)
	}
	defer rows.Close()
	res.TrackIDs = []string{}
	for rows.Next() {
		var id string
		if err = rows.Scan(&id); err != nil {
			return nil, err
		}
		res.TrackIDs = append(res.TrackIDs, id)
	}
	return res, rows.Err()
}

//go:embed radio/*.sql
var radioFiles embed.FS

func radioPart(name string) string {
	data, err := radioFiles.ReadFile("radio/" + name + ".sql")
	if err != nil {
		panic(err)
	}
	return strings.TrimSpace(string(data))
}

func radioQuery(name, seed string) string {
	return strings.NewReplacer("{{exclusions}}", exclusionCTE, "{{filter}}", exclusionFilter("t"),
		"{{penalty}}", skipPenaltySQL, "{{seed}}", seed).Replace(radioPart(name))
}

var (
	generalRadioSQL = radioQuery("general", "")
	trackSeedSQL    = radioPart("track")
	artistSeedSQL   = radioPart("artist")
	releaseSeedSQL  = radioPart("release")
)

// seedRadioQuery is the radio around a seed. Parameters: $1 user, $2 seed id,
// $3 optional genre filter, $4 nonce, $5 excluded track ids, $6 limit.
//
// Genres live on the artist (at most three from Deezer, most frequent first,
// or as the user set them), so the first genre is the artist's main genre.
// Sharing any one genre is far too loose: a party schlager artist listed as
// "Schlager, Pop" shares "Pop" with half the library. Candidates are
// therefore artists in two tiers, and a tier-2 track only plays once tier 1
// is used up:
//
//  1. close: the seed's artist; artists whose main genre is the seed artist's
//     main genre; artists that share a release with the seed's artist (a
//     compilation, a feature, a placement), or appear on the seed release,
//     unless both have genres and the other one lacks the seed's main genre.
//  2. related: artists that list the seed's main genre, but not as their main
//     genre.
//
// Artists that share only a secondary genre, and everything else, are never
// played. A small library therefore yields fewer tracks rather than unrelated
// ones. When the seed's artist has no genres, only tier 1 by artist and
// shared releases remains.
//
// Within a tier, more shared genres, a shared release, a recording from the
// seed's era (track or release year within 5, softer within 10 years) and the
// user's own affinity rank higher; recent plays and skips rank lower. At most
// three tracks per artist come before any artist's fourth, and no artist gets
// more than five. The library carries no language data, so language is not a
// signal. Excluded artists (directly or by genre) are no candidates, and
// excluded recordings are left out.
//
// Cost: the artists table is read once (it is far smaller than tracks); at
// most 100 candidate artists are expanded through idx_tracks_artist, so the
// number of tracks scored does not grow with the library.
func seedRadioQuery(seedSQL string) string { return radioQuery("seeded", seedSQL) }
