package repository

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"embed"
	"encoding/hex"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"

	"golang.org/x/sync/errgroup"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/music"
)

// Mix kinds.
const (
	MixKindGenre              = "genre"
	MixKindOnRepeat           = "on_repeat"
	MixKindRediscover         = "rediscover"
	MixKindUnheard            = "unheard"
	MixKindNew                = "new"
	MixKindArtist             = "artist"
	MixKindDecade             = "decade"
	MixKindFavorites          = "favorites"
	MixKindForgottenFavorites = "forgotten_favorites"
	MixKindDaypart            = "daypart"
)

// Mix groups let a client lay the mixes out in sections.
const (
	MixGroupMadeForYou = "made_for_you"
	MixGroupDiscover   = "discover"
	MixGroupRewind     = "rewind"
)

// mixGroups assigns every kind to its section.
var mixGroups = map[string]string{
	MixKindGenre:              MixGroupMadeForYou,
	MixKindDaypart:            MixGroupMadeForYou,
	MixKindArtist:             MixGroupMadeForYou,
	MixKindFavorites:          MixGroupMadeForYou,
	MixKindOnRepeat:           MixGroupMadeForYou,
	MixKindUnheard:            MixGroupDiscover,
	MixKindNew:                MixGroupDiscover,
	MixKindRediscover:         MixGroupRewind,
	MixKindForgottenFavorites: MixGroupRewind,
	MixKindDecade:             MixGroupRewind,
}

const (
	// maxGenreMixes is the number of "Dein Mix" mixes offered.
	maxGenreMixes = 6
	// maxArtistMixes is the number of "Mix: <artist>" mixes offered.
	maxArtistMixes = 3
	// maxDecadeMixes is the number of decade mixes offered.
	maxDecadeMixes = 2
)

// PersonalMix describes one automatic mix of the current user.
type PersonalMix struct {
	ID          string `json:"id"`
	Kind        string `json:"kind"`
	Title       string `json:"title"`
	Description string `json:"description"`
	// Group is the section the mix belongs to: made_for_you, discover or
	// rewind.
	Group string `json:"group,omitempty"`
	// Genre is set for genre mixes.
	Genre string `json:"genre,omitempty"`
	// ArtistID is set for artist mixes, Decade (e.g. 1990) for decade mixes
	// and Daypart (morning, afternoon, evening, night) for daypart mixes.
	ArtistID   string `json:"artist_id,omitempty"`
	Decade     int    `json:"decade,omitempty"`
	Daypart    string `json:"daypart,omitempty"`
	TrackCount int    `json:"track_count"`
	// CoverTrackIDs (up to four, different releases first) and
	// CoverReleaseIDs feed /library/{tracks|releases}/{id}/artwork.
	CoverTrackIDs   []string `json:"cover_track_ids"`
	CoverReleaseIDs []string `json:"cover_release_ids"`
	// CoverHashes belong to CoverReleaseIDs, in the same order; empty for a
	// cover that is not known yet.
	CoverHashes []string `json:"cover_hashes"`
	trackIDs    []string
}

// PersonalMixDetail is a mix with its tracks.
type PersonalMixDetail struct {
	PersonalMix
	Tracks []music.LibraryTrack `json:"tracks"`
}

// PersonalMixes computes the current user's mixes. They are stable for a
// calendar day and change the next.
func (c *Catalog) PersonalMixes(ctx context.Context, userID string) ([]PersonalMix, error) {
	return c.PersonalMixesOn(ctx, userID, time.Now())
}

// PersonalMixesOn computes the mixes as seeded for the calendar day of day.
// Time windows (recent plays, skips, new files) always use the current time;
// day seeds the daily shuffle, and its clock time and location pick the
// daypart mix (pass the current time in the user's time zone).
func (c *Catalog) PersonalMixesOn(ctx context.Context, userID string, day time.Time) ([]PersonalMix, error) {
	b, err := c.newMixBuilder(ctx, userID, day)
	if err != nil {
		return nil, err
	}
	one := func(m *PersonalMix, err error) ([]PersonalMix, error) {
		if err != nil || m == nil {
			return nil, err
		}
		return []PersonalMix{*m}, nil
	}
	kind := func(k string) func(context.Context) ([]PersonalMix, error) {
		return func(ctx context.Context) ([]PersonalMix, error) { return one(b.kindMix(ctx, k)) }
	}
	// The steps are independent; they run side by side on a few
	// connections and keep this order in the answer.
	steps := []func(context.Context) ([]PersonalMix, error){
		b.genreMixes,
		func(ctx context.Context) ([]PersonalMix, error) { return one(b.daypartMix(ctx, daypartAt(day))) },
		b.artistMixes,
		kind(MixKindFavorites),
		kind(MixKindOnRepeat),
		kind(MixKindRediscover),
		kind(MixKindForgottenFavorites),
		b.decadeMixes,
		kind(MixKindUnheard),
		kind(MixKindNew),
	}
	results := make([][]PersonalMix, len(steps))
	g, gctx := errgroup.WithContext(ctx)
	g.SetLimit(mixParallelism)
	for i, step := range steps {
		g.Go(func() error {
			ms, err := step(gctx)
			results[i] = ms
			return err
		})
	}
	if err := g.Wait(); err != nil {
		return nil, err
	}
	mixes := []PersonalMix{}
	for _, ms := range results {
		mixes = append(mixes, ms...)
	}
	if err := fillMixCovers(ctx, c.db, mixes); err != nil {
		return nil, err
	}
	return mixes, nil
}

// mixParallelism bounds the database connections one mix list uses at once.
const mixParallelism = 3

// PersonalMix returns one mix with its tracks.
func (c *Catalog) PersonalMix(ctx context.Context, userID, id string) (*PersonalMixDetail, error) {
	return c.PersonalMixOn(ctx, userID, id, time.Now())
}

// PersonalMixOn is PersonalMix as seeded for the calendar day of day.
func (c *Catalog) PersonalMixOn(ctx context.Context, userID, id string, day time.Time) (*PersonalMixDetail, error) {
	if len(id) > 100 {
		return nil, mixNotFound()
	}
	b, err := c.newMixBuilder(ctx, userID, day)
	if err != nil {
		return nil, err
	}
	var found *PersonalMix
	switch {
	case strings.HasPrefix(id, MixKindGenre+"-"):
		found, err = b.genreMixByID(ctx, id)
	case strings.HasPrefix(id, MixKindArtist+"-"):
		found, err = b.artistMixByID(ctx, id)
	case strings.HasPrefix(id, MixKindDecade+"-"):
		found, err = b.decadeMixByID(ctx, id)
	case strings.HasPrefix(id, MixKindDaypart+"-"):
		if d, ok := daypartByKey(strings.TrimPrefix(id, MixKindDaypart+"-")); ok {
			found, err = b.daypartMix(ctx, d)
		}
	default:
		switch id {
		case MixKindOnRepeat, MixKindRediscover, MixKindUnheard, MixKindNew, MixKindFavorites, MixKindForgottenFavorites:
			found, err = b.kindMix(ctx, id)
		}
	}
	if err != nil {
		return nil, err
	}
	if found == nil {
		return nil, mixNotFound()
	}
	tracks, err := c.TracksByIDs(ctx, found.trackIDs)
	if err != nil {
		return nil, err
	}
	found.TrackCount = len(tracks)
	one := []PersonalMix{*found}
	if err := fillMixCovers(ctx, c.db, one); err != nil {
		return nil, err
	}
	return &PersonalMixDetail{PersonalMix: one[0], Tracks: tracks}, nil
}

func mixNotFound() error {
	return apperr.New(apperr.CodePlaylistNotFound, "Mix nicht gefunden. Die Auswahl ändert sich täglich; bitte die Übersicht neu laden.")
}

type mixBuilder struct {
	c    *Catalog
	user string
	day  string
	// clock is the request time in the user's time zone; it picks the
	// daypart and the weekday.
	clock time.Time
	now   time.Time
	excl  userExclusions
}

func (c *Catalog) newMixBuilder(ctx context.Context, userID string, day time.Time) (mixBuilder, error) {
	excl, err := c.loadExclusions(ctx, userID)
	if err != nil {
		return mixBuilder{}, err
	}
	return mixBuilder{c: c, user: userID, day: day.Format(time.DateOnly), clock: day, now: time.Now(), excl: excl}, nil
}

func (b mixBuilder) seed(mixID string) string {
	return b.user + "|" + b.day + "|" + mixID
}

func hashedMixID(kind, key string) string {
	sum := sha256.Sum256([]byte(key))
	return kind + "-" + hex.EncodeToString(sum[:6])
}

func genreMixID(genre string) string {
	return hashedMixID(MixKindGenre, strings.ToLower(strings.TrimSpace(genre)))
}

func artistMixID(artistID string) string {
	return hashedMixID(MixKindArtist, artistID)
}

func decadeMixID(decade int) string {
	return MixKindDecade + "-" + strconv.Itoa(decade)
}

func newMix(id, kind, title, description string, picked []MixCandidate) *PersonalMix {
	if len(picked) < MixMinTracks {
		return nil
	}
	m := &PersonalMix{ID: id, Kind: kind, Group: mixGroups[kind], Title: title, Description: description, TrackCount: len(picked)}
	for _, p := range picked {
		m.trackIDs = append(m.trackIDs, p.ID)
	}
	m.CoverTrackIDs, m.CoverReleaseIDs = mixCovers(picked)
	return m
}

// offerMixes builds the mixes of order in turn and keeps the first limit
// that reach MixMinTracks; n is the number the next offered mix gets.
func offerMixes[T any](order []T, limit int, build func(item T, n int) (*PersonalMix, error)) ([]PersonalMix, error) {
	mixes := []PersonalMix{}
	for _, item := range order {
		if len(mixes) == limit {
			break
		}
		m, err := build(item, len(mixes)+1)
		if err != nil {
			return nil, err
		}
		if m != nil {
			mixes = append(mixes, *m)
		}
	}
	return mixes, nil
}

// offeredMixByID builds the mix with this id exactly as offerMixes offers
// it, or nil when it is not offered. Its number, and whether it is offered
// at all, depend on which entries before it reach MixMinTracks, so those are
// composed (without loading their tracks); entries after it are not touched,
// and an id outside order costs no candidate query.
func offeredMixByID[T any](order []T, limit int, id string, idOf func(T) string, build func(item T, n int) (*PersonalMix, error)) (*PersonalMix, error) {
	target := slices.IndexFunc(order, func(item T) bool { return idOf(item) == id })
	if target < 0 {
		return nil, nil
	}
	offered, err := offerMixes(order[:target], limit, build)
	if err != nil || len(offered) == limit {
		return nil, err
	}
	return build(order[target], len(offered)+1)
}

// genreMixes builds up to maxGenreMixes genre mixes, trying the genres in
// genreOrder. A genre too small for a mix is passed over and does not take a
// number.
func (b mixBuilder) genreMixes(ctx context.Context) ([]PersonalMix, error) {
	order, err := b.genreOrder(ctx)
	if err != nil {
		return nil, err
	}
	return offerMixes(order, maxGenreMixes, func(g string, n int) (*PersonalMix, error) { return b.genreMix(ctx, g, n) })
}

func (b mixBuilder) genreMixByID(ctx context.Context, id string) (*PersonalMix, error) {
	order, err := b.genreOrder(ctx)
	if err != nil {
		return nil, err
	}
	return offeredMixByID(order, maxGenreMixes, id, genreMixID, func(g string, n int) (*PersonalMix, error) { return b.genreMix(ctx, g, n) })
}

// genreMix builds the mix of one genre as "Dein Mix n", or nil when the
// genre has too few tracks for a mix.
func (b mixBuilder) genreMix(ctx context.Context, genre string, n int) (*PersonalMix, error) {
	id := genreMixID(genre)
	cands, err := b.candidates(ctx, id, genreCandidatesSQL, genre)
	if err != nil {
		return nil, err
	}
	picked := composeGenreMix(cands, b.now)
	m := newMix(id, MixKindGenre, fmt.Sprintf("Dein Mix %d", n), genreMixDescription(genre, picked), picked)
	if m != nil {
		m.Genre = genre
	}
	return m, nil
}

// genreMixDescription names the user's favorites only when the mix has some;
// a cold-start mix is a plain selection from the library.
func genreMixDescription(genre string, picked []MixCandidate) string {
	if slices.ContainsFunc(picked, MixCandidate.Liked) {
		return "Deine Favoriten aus " + genre + " und Titel, die du kaum kennst"
	}
	return "Eine Auswahl aus " + genre + " in deiner Mediathek"
}

// genreOrder lists the genres genre mixes are tried in, without the genres
// the user excluded.
func (b mixBuilder) genreOrder(ctx context.Context) ([]string, error) {
	user, err := b.userGenres(ctx)
	if err != nil {
		return nil, err
	}
	var library []weightedGenre
	if countAffine(user) < maxGenreMixes {
		if library, err = b.libraryGenres(ctx); err != nil {
			return nil, err
		}
	}
	order := mixGenreOrder(user, library)
	return slices.DeleteFunc(order, func(g string) bool { return b.excl.genres[strings.ToLower(strings.TrimSpace(g))] }), nil
}

// weightedGenre is a genre with a weight: the user's affinity, or the
// library's track count.
type weightedGenre struct {
	Name   string
	Weight float64
}

// maxUserGenres bounds the user's own genres tried for mixes.
const maxUserGenres = 8

func countAffine(user []weightedGenre) int {
	n := 0
	for _, g := range user {
		if g.Weight > 0 {
			n++
		}
	}
	return min(n, maxUserGenres)
}

// mixGenreOrder orders genres for mixes: the user's genres with a positive
// affinity, strongest first (at most maxUserGenres), then the library's
// largest genres, which only fill in for a new user or too few such genres.
// A genre the user's affinity is negative for (mostly skipped) is never
// filled in from the library. Duplicates by mix id are dropped.
func mixGenreOrder(user, library []weightedGenre) []string {
	out := []string{}
	seen := map[string]bool{}
	for _, g := range user {
		if g.Weight < 0 {
			seen[genreMixID(g.Name)] = true
		}
	}
	for _, g := range user {
		if g.Weight > 0 && len(out) < maxUserGenres && !seen[genreMixID(g.Name)] {
			seen[genreMixID(g.Name)] = true
			out = append(out, g.Name)
		}
	}
	for _, g := range library {
		if !seen[genreMixID(g.Name)] {
			seen[genreMixID(g.Name)] = true
			out = append(out, g.Name)
		}
	}
	return out
}

func (b mixBuilder) kindMix(ctx context.Context, kind string) (*PersonalMix, error) {
	var (
		query, title, description string
		score                     func(MixCandidate, time.Time) float64
		jitter                    float64
	)
	switch kind {
	case MixKindOnRepeat:
		query, score, jitter = onRepeatCandidatesSQL, onRepeatScore, 1
		title, description = "In Dauerschleife", "Deine meistgespielten Titel der letzten 30 Tage"
	case MixKindRediscover:
		query, score, jitter = rediscoverCandidatesSQL, rediscoverScore, 3
		title, description = "Wiederentdecken", "Früher oft gehört, seit Wochen nicht mehr"
	case MixKindUnheard:
		query, score, jitter = unheardCandidatesSQL, discoveryScore, 4
		title, description = "Noch nicht gehört", "Unbekannte Titel deiner Künstler"
	case MixKindNew:
		query, score, jitter = newCandidatesSQL, newInLibraryScore, 3
		title, description = "Neu in der Mediathek", "In den letzten 30 Tagen hinzugekommen"
	case MixKindFavorites:
		query, score, jitter = favoritesCandidatesSQL, favoritesScore, 3
		title, description = "Favoriten-Mix", "Deine Favoriten, länger nicht Gehörtes zuerst"
	case MixKindForgottenFavorites:
		query, score, jitter = forgottenCandidatesSQL, forgottenScore, 3
		title, description = "Vergessene Favoriten", "Favoriten, die du seit Monaten nicht gehört hast"
	default:
		return nil, nil
	}
	cands, err := b.candidates(ctx, kind, query)
	if err != nil {
		return nil, err
	}
	return newMix(kind, kind, title, description, composeMix(cands, score, jitter, b.now)), nil
}

// topArtist is one of the user's most played artists.
type topArtist struct {
	ID, Name string
}

// topArtists ranks the user's artists by plays (capped per track) and
// favorites; an artist needs a weight of at least six (six plays or a
// favorite and a play) to count. Excluded artists are left out.
func (b mixBuilder) topArtists(ctx context.Context) ([]topArtist, error) {
	rows, err := b.c.db.QueryContext(ctx, strings.ReplaceAll(mixSQL("topArtists"), "{{exclusions}}", exclusionCTE), b.user)
	if err != nil {
		return nil, wrapDB("mix artists", err)
	}
	defer rows.Close()
	out := []topArtist{}
	for rows.Next() {
		var a topArtist
		if err := rows.Scan(&a.ID, &a.Name); err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, rows.Err()
}

func (b mixBuilder) artistMixes(ctx context.Context) ([]PersonalMix, error) {
	order, err := b.topArtists(ctx)
	if err != nil {
		return nil, err
	}
	return offerMixes(order, maxArtistMixes, func(a topArtist, _ int) (*PersonalMix, error) { return b.artistMix(ctx, a) })
}

func (b mixBuilder) artistMixByID(ctx context.Context, id string) (*PersonalMix, error) {
	order, err := b.topArtists(ctx)
	if err != nil {
		return nil, err
	}
	return offeredMixByID(order, maxArtistMixes, id, func(a topArtist) string { return artistMixID(a.ID) },
		func(a topArtist, _ int) (*PersonalMix, error) { return b.artistMix(ctx, a) })
}

// artistMix builds "Mix: <artist>": the artist and related artists.
func (b mixBuilder) artistMix(ctx context.Context, a topArtist) (*PersonalMix, error) {
	id := artistMixID(a.ID)
	cands, err := b.candidates(ctx, id, artistCandidatesSQL, a.ID)
	if err != nil {
		return nil, err
	}
	m := newMix(id, MixKindArtist, "Mix: "+a.Name, a.Name+" und ähnliche Künstler", composeArtistMix(cands, a.ID, b.now))
	if m != nil {
		m.ArtistID = a.ID
	}
	return m, nil
}

// userDecades lists the decades the user listens to, most played first: at
// least five different tracks of the decade were played.
func (b mixBuilder) userDecades(ctx context.Context) ([]int, error) {
	rows, err := b.c.db.QueryContext(ctx, mixSQL("userDecades"), b.user)
	if err != nil {
		return nil, wrapDB("mix decades", err)
	}
	defer rows.Close()
	out := []int{}
	for rows.Next() {
		var d int
		if err := rows.Scan(&d); err != nil {
			return nil, err
		}
		out = append(out, d)
	}
	return out, rows.Err()
}

func (b mixBuilder) decadeMixes(ctx context.Context) ([]PersonalMix, error) {
	order, err := b.userDecades(ctx)
	if err != nil {
		return nil, err
	}
	return offerMixes(order, maxDecadeMixes, func(d int, _ int) (*PersonalMix, error) { return b.decadeMix(ctx, d) })
}

func (b mixBuilder) decadeMixByID(ctx context.Context, id string) (*PersonalMix, error) {
	order, err := b.userDecades(ctx)
	if err != nil {
		return nil, err
	}
	return offeredMixByID(order, maxDecadeMixes, id, decadeMixID, func(d int, _ int) (*PersonalMix, error) { return b.decadeMix(ctx, d) })
}

// decadeMix builds "Deine 90er": the user's tracks of the decade and tracks
// of the decade by their artists that they barely know.
func (b mixBuilder) decadeMix(ctx context.Context, decade int) (*PersonalMix, error) {
	id := decadeMixID(decade)
	cands, err := b.candidates(ctx, id, decadeCandidatesSQL, decade)
	if err != nil {
		return nil, err
	}
	description := fmt.Sprintf("Deine Titel aus den %der-Jahren und mehr aus dem Jahrzehnt", decade)
	m := newMix(id, MixKindDecade, decadeTitle(decade), description, composeGenreMix(cands, b.now))
	if m != nil {
		m.Decade = decade
	}
	return m, nil
}

// daypartMix builds the mix of what the user plays at daypart d, or nil when
// the last 120 days hold too few plays at that time of day.
func (b mixBuilder) daypartMix(ctx context.Context, d daypart) (*PersonalMix, error) {
	rows, err := b.c.db.QueryContext(ctx, `SELECT track_id,played_at FROM playback_events WHERE user_id=$1 AND played_at>now()-interval '120 days' ORDER BY played_at DESC LIMIT 20000`, b.user)
	if err != nil {
		return nil, wrapDB("daypart plays", err)
	}
	events := []playEvent{}
	for rows.Next() {
		var e playEvent
		if err := rows.Scan(&e.TrackID, &e.PlayedAt); err != nil {
			rows.Close()
			return nil, err
		}
		events = append(events, e)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return nil, err
	}
	weights := daypartWeights(events, d, b.clock)
	if weights == nil {
		return nil, nil
	}
	ids, ws := topWeights(weights, daypartPool)
	id := MixKindDaypart + "-" + d.Key
	cands, err := b.candidates(ctx, id, daypartCandidatesSQL, ids, ws)
	if err != nil {
		return nil, err
	}
	m := newMix(id, MixKindDaypart, d.Title, d.Description, composeMix(cands, daypartScore, 2, b.now))
	if m != nil {
		m.Daypart = d.Key
	}
	return m, nil
}

// userGenres ranks genres by this user's affinity: plays (capped per track)
// and favorites count for a genre, recent skips against it. Genres with a
// negative affinity are listed too, so the library fallback can leave them out.
func (b mixBuilder) userGenres(ctx context.Context) ([]weightedGenre, error) {
	return b.genreList(ctx, mixSQL("userGenres"), b.user)
}

// libraryGenres ranks genres by the number of local tracks.
func (b mixBuilder) libraryGenres(ctx context.Context) ([]weightedGenre, error) {
	return b.genreList(ctx, mixSQL("libraryGenres"))
}

func (b mixBuilder) genreList(ctx context.Context, query string, args ...any) ([]weightedGenre, error) {
	rows, err := b.c.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, wrapDB("mix genres", err)
	}
	defer rows.Close()
	out := []weightedGenre{}
	for rows.Next() {
		var g weightedGenre
		if err := rows.Scan(&g.Name, &g.Weight); err != nil {
			return nil, err
		}
		out = append(out, g)
	}
	return out, rows.Err()
}

//go:embed mixes/*.sql
var mixFiles embed.FS

func mixSQL(key string) string {
	data, err := mixFiles.ReadFile("mixes/" + key + ".sql")
	if err != nil {
		panic(err)
	}
	return string(data)
}

var (
	genreCandidatesSQL      = mixSQL("genre")
	rediscoverCandidatesSQL = mixSQL("rediscover")
	unheardCandidatesSQL    = mixSQL("unheard")
	onRepeatCandidatesSQL   = mixSQL("onRepeat")
	newCandidatesSQL        = mixSQL("new")
	favoritesCandidatesSQL  = mixSQL("favorites")
	forgottenCandidatesSQL  = mixSQL("forgotten")
	artistCandidatesSQL     = mixSQL("artist")
	decadeCandidatesSQL     = mixSQL("decade")
	daypartCandidatesSQL    = mixSQL("daypart")
)

func (b mixBuilder) candidates(ctx context.Context, mixID, candSQL string, extra ...any) ([]MixCandidate, error) {
	query := strings.NewReplacer(
		"{{candidates}}", candSQL, "{{exclusions}}", exclusionCTE, "{{filter}}", exclusionFilter("t"),
		"{{affinity_column}}", "COALESCE(aa.affinity,0),",
		"{{affinity_join}}", "LEFT JOIN ("+mixSQL("affinity")+") aa ON aa.artist_id=t.artist_id",
	).Replace(mixSQL("common"))
	args := append([]any{b.user, b.seed(mixID)}, extra...)
	rows, err := b.c.db.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, wrapDB("mix candidates", err)
	}
	defer rows.Close()
	out := []MixCandidate{}
	for rows.Next() {
		var m MixCandidate
		var lastPlayed, lastSkipped sql.NullTime
		if err := rows.Scan(&m.ID, &m.ArtistID, &m.TitleKey, &m.ReleaseID, &m.Plays, &lastPlayed, &m.Favorite, &m.Skips, &lastSkipped, &m.ArtistAffinity, &m.Weight, &m.Shuffle); err != nil {
			return nil, err
		}
		m.LastPlayed, m.LastSkipped = lastPlayed.Time, lastSkipped.Time
		out = append(out, m)
	}
	return out, rows.Err()
}
