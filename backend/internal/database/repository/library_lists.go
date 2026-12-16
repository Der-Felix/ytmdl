package repository

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"hash/fnv"
	"slices"
	"strconv"
	"strings"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/music"
)

// Lists read artist_index, release_index and track_index (migration 28) for
// filtering and sorting, and fetch the complete rows of the one page they show.
//
// A page is named in one of two ways. With an offset, as old clients do, the
// answer has the total, and both cost more the further a list is paged. With a
// position, a page begins behind the row it names and costs the same
// everywhere; nothing is counted.

// TrackListFilter parameters for filtering library tracks.
type TrackListFilter struct {
	IDs          []string
	Genre        string
	GenreMissing bool
	Query        string
	ArtistID     string
	ReleaseID    string
	LyricsState  string
	Year         int
	FavoriteOnly bool
	UserID       string
	Sort         string
	Order        string
	Limit        int
	Offset       int
	// After is the position the page begins behind, used by TrackWindow.
	After string
}

// ReleaseListFilter parameters for filtering library releases.
type ReleaseListFilter struct {
	Genre        string
	GenreMissing bool
	Query        string
	ArtistID     string
	ReleaseType  string
	Year         int
	// InLibrary keeps only releases with at least one track in the library;
	// releases known only from a download attempt or a subscription stay out.
	InLibrary bool
	Sort      string
	Order     string
	Limit     int
	Offset    int
	After     string
}

// ArtistListFilter parameters for filtering library artists.
type ArtistListFilter struct {
	Genre        string
	GenreMissing bool
	Query        string
	Sort         string
	Order        string
	Limit        int
	Offset       int
	After        string
}

// Window tells how a list goes on behind a page.
type Window struct {
	More bool
	// Next is the position of the last row, empty for an empty page.
	Next string
}

// MaxSkip bounds how many rows a window may leave out behind its position.
// With one position every IndexStep rows, every row can be reached.
const (
	IndexStep = 1000
	MaxSkip   = IndexStep - 1
)

// ListIndex describes a whole list, so that a client can show its length, jump
// to a letter, and open any part of it without loading the rest.
type ListIndex struct {
	Total int `json:"total"`
	Step  int `json:"step"`
	// Positions holds the position of every Step-th row: Positions[i] is that
	// of row (i+1)*Step, counted from one.
	Positions []string `json:"positions"`
	// Letters is empty for lists that are not sorted by a name.
	Letters []ListLetter `json:"letters"`
}

// ListLetter is a group of names. Letter is "#" for digits and symbols, "A" to
// "Z", or "…" for other scripts.
type ListLetter struct {
	Letter string `json:"letter"`
	// Start is the number of rows before the group.
	Start int `json:"start"`
	Count int `json:"count"`
}

// --- the three lists --------------------------------------------------------

// sortKey is one of the values a list is sorted by. number marks integers; all
// others are text.
type sortKey struct {
	expr   string
	number bool
}

type libraryList struct {
	table string
	// id is the last sort key and makes every position unique.
	id    string
	where []string
	args  []any

	sort string
	desc bool
	keys []sortKey
	// byName: the first key is a name, so the list has letters.
	byName bool
	// orderArgs counts the last arguments, which only the sorting uses.
	orderArgs int
}

func (l *libraryList) arg(value any) string {
	l.args = append(l.args, value)
	return "$" + strconv.Itoa(len(l.args))
}

func (l *libraryList) filter(condition string, value any) {
	l.where = append(l.where, strings.ReplaceAll(condition, "$?", l.arg(value)))
}

func (l *libraryList) filterGenre(genre string, missing bool) error {
	index := len(l.args) + 1
	return appendGenreFilter(genre, missing, "i.artist_id", &l.where, &l.args, &index)
}

// listOrder is one way to sort a list.
type listOrder struct {
	keys   []sortKey
	desc   bool // the direction without an explicit one
	byName bool
}

func text(expr string) sortKey   { return sortKey{expr: expr} }
func number(expr string) sortKey { return sortKey{expr: expr, number: true} }

var trackOrders = map[string]listOrder{
	"recent":       {keys: []sortKey{text("i.created_at")}, desc: true},
	"title":        {keys: []sortKey{text("i.title_key")}, byName: true},
	"artist":       {keys: []sortKey{text("i.artist_key"), text("i.title_key")}, byName: true},
	"album":        {keys: []sortKey{text("i.album_key"), text("i.artist_key"), text("COALESCE(i.release_id, '')"), number("i.disc_number"), number("i.track_number")}, byName: true},
	"year":         {keys: []sortKey{number("i.year"), text("i.title_key")}, desc: true},
	"duration":     {keys: []sortKey{number("i.duration_ms"), text("i.title_key")}, desc: true},
	"track_number": {keys: []sortKey{number("i.disc_number"), number("i.track_number"), text("i.title_key")}},
}

var releaseOrders = map[string]listOrder{
	"recent": {keys: []sortKey{text("i.created_at")}, desc: true},
	"title":  {keys: []sortKey{text("i.title_key")}, byName: true},
	"artist": {keys: []sortKey{text("i.artist_key"), text("i.title_key")}, byName: true},
	"year":   {keys: []sortKey{number("i.year"), text("i.title_key")}, desc: true},
}

var artistOrders = map[string]listOrder{
	"name":          {keys: []sortKey{text("i.sort_key")}, byName: true},
	"recent":        {keys: []sortKey{text("i.created_at")}, desc: true},
	"release_count": {keys: []sortKey{number("i.release_count"), text("i.sort_key")}, desc: true},
}

func (l *libraryList) setOrder(orders map[string]listOrder, fallback, sort, order string) error {
	sort, order = strings.ToLower(strings.TrimSpace(sort)), strings.ToLower(strings.TrimSpace(order))
	if order != "" && order != "asc" && order != "desc" {
		return apperr.New(apperr.CodeInvalidRequest, "Invalid order: must be 'asc' or 'desc'.")
	}
	if sort == "" {
		sort = fallback
	}
	by, ok := orders[sort]
	if !ok {
		return apperr.Newf(apperr.CodeInvalidRequest, "Invalid sort field: %q.", sort)
	}
	l.sort, l.byName = sort, by.byName
	l.keys = append(slices.Clone(by.keys), text(l.id))
	l.desc = by.desc
	if order != "" {
		l.desc = order == "desc"
	}
	return nil
}

func (c *Catalog) trackList(ctx context.Context, filter TrackListFilter) (*libraryList, error) {
	l := &libraryList{table: "track_index", id: "i.track_id"}
	if filter.IDs != nil {
		if len(filter.IDs) > 100 {
			return nil, apperr.New(apperr.CodeInvalidRequest, "Maximal 100 Titel.")
		}
		l.filter("i.track_id = ANY($?)", filter.IDs)
	}
	if filter.ArtistID != "" {
		l.filter("i.artist_id = $?", filter.ArtistID)
	}
	if filter.ReleaseID != "" {
		l.filter("i.release_id = $?", filter.ReleaseID)
	}
	if filter.Year > 0 {
		l.filter("i.year = $?", filter.Year)
	}
	if filter.FavoriteOnly {
		l.filter("i.track_id IN (SELECT ft.track_id FROM favorite_tracks ft WHERE ft.user_id = $?)", filter.UserID)
	}
	if filter.LyricsState != "" {
		if !music.ValidLyricsState(filter.LyricsState) {
			return nil, apperr.Newf(apperr.CodeInvalidRequest, "Invalid lyrics_state filter: %q.", filter.LyricsState)
		}
		l.filter("i.lyrics_state = $?", filter.LyricsState)
	}
	if err := l.filterGenre(filter.Genre, filter.GenreMissing); err != nil {
		return nil, err
	}
	query := strings.TrimSpace(filter.Query)
	var folded foldedQuery
	if query != "" {
		var err error
		if folded, err = c.foldQuery(ctx, query); err != nil {
			return nil, err
		}
		l.where = append(l.where, "(i.search LIKE "+l.arg(folded.contains())+" OR (i.isrc <> '' AND i.isrc = "+l.arg(folded.isrc)+"))")
	}
	if strings.EqualFold(strings.TrimSpace(filter.Sort), "relevance") {
		if err := l.setOrder(trackOrders, "recent", "", filter.Order); err != nil {
			return nil, err
		}
		if query != "" {
			// Best hits first and the newest first among equals, or with
			// "desc" the worst hits first, still with the newest first.
			rank := "(" + searchRank(len(l.args)+1) + ")"
			l.arg(folded.text)
			worst := strings.EqualFold(strings.TrimSpace(filter.Order), "desc")
			if !worst {
				rank = "(-" + rank + ")"
			}
			// The rank depends on the direction and on what was searched, so a
			// position is only good for both.
			hash := fnv.New64a()
			_, _ = hash.Write([]byte(folded.text))
			l.sort, l.desc = fmt.Sprintf("relevance %t %x", worst, hash.Sum64()), true
			l.orderArgs = 1
			l.keys = append([]sortKey{number(rank)}, l.keys...)
		}
		return l, nil
	}
	return l, l.setOrder(trackOrders, "recent", filter.Sort, filter.Order)
}

func (c *Catalog) releaseList(ctx context.Context, filter ReleaseListFilter) (*libraryList, error) {
	l := &libraryList{table: "release_index", id: "i.release_id"}
	if filter.ArtistID != "" {
		l.filter("i.artist_id = $?", filter.ArtistID)
	}
	if filter.ReleaseType != "" {
		if !music.ReleaseType(filter.ReleaseType).Valid() {
			return nil, apperr.Newf(apperr.CodeInvalidRequest, "Invalid release_type filter: %q.", filter.ReleaseType)
		}
		l.filter("i.release_type = $?", filter.ReleaseType)
	}
	if filter.Year > 0 {
		l.filter("i.year = $?", filter.Year)
	}
	if filter.InLibrary {
		// The same tracks that track_count_in_library counts.
		l.where = append(l.where, "i.release_id IN (SELECT lt.release_id FROM track_index lt)")
	}
	if err := l.filterGenre(filter.Genre, filter.GenreMissing); err != nil {
		return nil, err
	}
	if err := c.filterText(ctx, l, filter.Query); err != nil {
		return nil, err
	}
	return l, l.setOrder(releaseOrders, "recent", filter.Sort, filter.Order)
}

func (c *Catalog) artistList(ctx context.Context, filter ArtistListFilter) (*libraryList, error) {
	l := &libraryList{table: "artist_index", id: "i.artist_id"}
	if err := l.filterGenre(filter.Genre, filter.GenreMissing); err != nil {
		return nil, err
	}
	if err := c.filterText(ctx, l, filter.Query); err != nil {
		return nil, err
	}
	if err := l.setOrder(artistOrders, "name", filter.Sort, filter.Order); err != nil {
		return nil, err
	}
	if l.sort == "release_count" {
		l.table = `(SELECT a.*, COALESCE(n.releases, 0) AS release_count FROM artist_index a
			LEFT JOIN (SELECT artist_id, COUNT(*) AS releases FROM release_index GROUP BY artist_id) n ON n.artist_id = a.artist_id)`
	}
	return l, nil
}

func (c *Catalog) filterText(ctx context.Context, l *libraryList, query string) error {
	if query = strings.TrimSpace(query); query == "" {
		return nil
	}
	folded, err := c.foldQuery(ctx, query)
	if err != nil {
		return err
	}
	l.filter("i.search LIKE $?", folded.contains())
	return nil
}

// --- positions --------------------------------------------------------------

// position is the content of a position string: where a row stands in a list
// with this sorting.
type position struct {
	Sort string   `json:"s"`
	Desc bool     `json:"d,omitempty"`
	Keys []string `json:"k"`
}

func (l *libraryList) encode(keys string) (string, error) {
	p := position{Sort: l.sort, Desc: l.desc}
	if err := json.Unmarshal([]byte(keys), &p.Keys); err != nil {
		return "", wrapDB("read list position", err)
	}
	raw, err := json.Marshal(p)
	if err != nil {
		return "", wrapDB("write list position", err)
	}
	return base64.RawURLEncoding.EncodeToString(raw), nil
}

// behind limits the list to the rows behind a position.
func (l *libraryList) behind(after string) error {
	invalid := apperr.New(apperr.CodeInvalidRequest, "Diese Position passt nicht zur Liste. Bitte von vorn beginnen.")
	raw, err := base64.RawURLEncoding.DecodeString(after)
	if err != nil {
		return invalid
	}
	var p position
	if json.Unmarshal(raw, &p) != nil || p.Sort != l.sort || p.Desc != l.desc || len(p.Keys) != len(l.keys) {
		return invalid
	}
	names, values := make([]string, len(l.keys)), make([]string, len(l.keys))
	for i, key := range l.keys {
		names[i] = key.expr
		switch {
		case key.number:
			n, err := strconv.ParseInt(p.Keys[i], 10, 64)
			if err != nil {
				return invalid
			}
			values[i] = l.arg(n) + "::bigint"
		case key.expr == "i.created_at":
			n, err := strconv.ParseInt(p.Keys[i], 10, 64)
			// Years 0 to 9999; what is outside PostgreSQL could refuse.
			if err != nil || n < -62167219200000000 || n > 253402300799999999 {
				return invalid
			}
			values[i] = "('epoch'::timestamptz + " + l.arg(n) + "::bigint * interval '1 microsecond')"
		default:
			if strings.ContainsRune(p.Keys[i], 0) {
				return invalid
			}
			values[i] = l.arg(p.Keys[i]) + "::text"
		}
	}
	compare := ">"
	if l.desc {
		compare = "<"
	}
	l.where = append(l.where, "("+strings.Join(names, ", ")+") "+compare+" ("+strings.Join(values, ", ")+")")
	return nil
}

// positionSQL is the JSON array of the sort values of a row, all as text. named
// gives the name of each value. A time becomes its microseconds since 1970,
// which loses nothing.
func (l *libraryList) positionSQL(named func(i int) string) string {
	out := make([]string, len(l.keys))
	for i, key := range l.keys {
		if key.expr == "i.created_at" {
			out[i] = "(extract(epoch FROM " + named(i) + ") * 1000000)::bigint::text"
		} else {
			out[i] = named(i) + "::text"
		}
	}
	return "json_build_array(" + strings.Join(out, ", ") + ")::text"
}

func (l *libraryList) orderBy() string {
	direction := ""
	if l.desc {
		direction = " DESC"
	}
	out := make([]string, len(l.keys))
	for i, key := range l.keys {
		out[i] = key.expr + direction
	}
	return strings.Join(out, ", ")
}

func (l *libraryList) whereSQL() string {
	if len(l.where) == 0 {
		return ""
	}
	return " WHERE " + strings.Join(l.where, " AND ")
}

// --- reading ----------------------------------------------------------------

// pageSQL is the WITH clause that finds one page: its ids, their order n and
// their sort values.
func (l *libraryList) pageSQL(limit, skip int, positions bool) string {
	keys := "''::text"
	if positions {
		keys = l.positionSQL(func(i int) string { return l.keys[i].expr })
	}
	return fmt.Sprintf(`WITH page AS MATERIALIZED (
		SELECT h.id, h.keys, row_number() OVER () AS n FROM (
			SELECT %s AS id, %s AS keys FROM %s i%s ORDER BY %s LIMIT %s OFFSET %s) h)`,
		l.id, keys, l.table, l.whereSQL(), l.orderBy(), l.arg(limit), l.arg(skip))
}

func (l *libraryList) total(ctx context.Context, c *Catalog) (int, error) {
	var total int
	err := c.db.QueryRowContext(ctx, "SELECT COUNT(*) FROM "+l.table+" i"+l.whereSQL(), l.whereArgs()...).Scan(&total)
	return total, wrapDB("count the list", err)
}

// whereArgs leaves out the arguments that only the sorting uses: PostgreSQL
// refuses a query that does not mention an argument it is given. It must be
// called before a position or a page adds further ones.
func (l *libraryList) whereArgs() []any {
	return l.args[:len(l.args)-l.orderArgs]
}

// readList reads one page. In offset mode (after is nil) it also counts.
func readList[T any](ctx context.Context, c *Catalog, l *libraryList, after *string, limit, skip int, rows func(page string) ([]T, []string, error)) ([]T, int, Window, error) {
	total, want := 0, limit
	if after == nil {
		var err error
		if total, err = l.total(ctx, c); err != nil {
			return nil, 0, Window{}, err
		}
	} else {
		if *after != "" {
			if err := l.behind(*after); err != nil {
				return nil, 0, Window{}, err
			}
		}
		want++
	}
	out, keys, err := rows(l.pageSQL(want, skip, after != nil))
	if err != nil {
		return nil, 0, Window{}, err
	}
	var window Window
	out, window.More = cutPage(out, limit)
	if after != nil && len(out) > 0 {
		if window.Next, err = l.encode(keys[len(out)-1]); err != nil {
			return nil, 0, Window{}, err
		}
	}
	return out, total, window, nil
}

func (c *Catalog) readTracks(ctx context.Context, filter TrackListFilter, after *string) ([]music.LibraryTrack, int, Window, error) {
	if (filter.IDs != nil && len(filter.IDs) == 0) || (filter.FavoriteOnly && filter.UserID == "") {
		return []music.LibraryTrack{}, 0, Window{}, nil
	}
	l, err := c.trackList(ctx, filter)
	if err != nil {
		return nil, 0, Window{}, err
	}
	out, total, window, err := readList(ctx, c, l, after, clampLimit(filter.Limit, 50, 100), clampOffset(filter.Offset), func(page string) ([]music.LibraryTrack, []string, error) {
		rows, err := c.db.QueryContext(ctx, page+` SELECT page.keys, `+trackListColumns+`
			FROM page JOIN tracks t ON t.id = page.id LEFT JOIN track_overrides o ON o.track_id = t.id
			`+primaryFileJoin+` ORDER BY page.n`, l.args...)
		if err != nil {
			return nil, nil, wrapDB("list tracks", err)
		}
		return scanListedTracks(rows)
	})
	if err != nil {
		return nil, 0, Window{}, err
	}
	return out, total, window, fillTrackCovers(ctx, c.db, out)
}

func (c *Catalog) readReleases(ctx context.Context, filter ReleaseListFilter, after *string) ([]music.LibraryRelease, int, Window, error) {
	l, err := c.releaseList(ctx, filter)
	if err != nil {
		return nil, 0, Window{}, err
	}
	out, total, window, err := readList(ctx, c, l, after, clampLimit(filter.Limit, 24, 120), clampOffset(filter.Offset), func(page string) ([]music.LibraryRelease, []string, error) {
		rows, err := c.db.QueryContext(ctx, page+` SELECT page.keys, `+releaseListColumns+`
			FROM page JOIN releases r ON r.id = page.id ORDER BY page.n`, l.args...)
		if err != nil {
			return nil, nil, wrapDB("list releases", err)
		}
		return scanListedReleases(rows)
	})
	if err != nil {
		return nil, 0, Window{}, err
	}
	return out, total, window, fillReleaseCovers(ctx, c.db, out)
}

func (c *Catalog) readArtists(ctx context.Context, filter ArtistListFilter, after *string) ([]music.LibraryArtist, int, Window, error) {
	l, err := c.artistList(ctx, filter)
	if err != nil {
		return nil, 0, Window{}, err
	}
	out, total, window, err := readList(ctx, c, l, after, clampLimit(filter.Limit, 24, 120), clampOffset(filter.Offset), func(page string) ([]music.LibraryArtist, []string, error) {
		rows, err := c.db.QueryContext(ctx, page+` SELECT page.keys, `+artistListColumns+`
			FROM page JOIN artists a ON a.id = page.id ORDER BY page.n`, l.args...)
		if err != nil {
			return nil, nil, wrapDB("list artists", err)
		}
		return scanListedArtists(rows)
	})
	if err != nil {
		return nil, 0, Window{}, err
	}
	return out, total, window, fillArtistCovers(ctx, c.db, out)
}

// ListTracksFiltered returns a page of tracks by offset, and the total.
func (c *Catalog) ListTracksFiltered(ctx context.Context, filter TrackListFilter) ([]music.LibraryTrack, int, error) {
	out, total, _, err := c.readTracks(ctx, filter, nil)
	return out, total, err
}

// ListReleasesFiltered returns a page of releases by offset, and the total.
func (c *Catalog) ListReleasesFiltered(ctx context.Context, filter ReleaseListFilter) ([]music.LibraryRelease, int, error) {
	out, total, _, err := c.readReleases(ctx, filter, nil)
	return out, total, err
}

// ListArtistsFiltered returns a page of artists by offset, and the total.
func (c *Catalog) ListArtistsFiltered(ctx context.Context, filter ArtistListFilter) ([]music.LibraryArtist, int, error) {
	out, total, _, err := c.readArtists(ctx, filter, nil)
	return out, total, err
}

// TrackWindow returns the tracks behind filter.After; Offset counts from there.
func (c *Catalog) TrackWindow(ctx context.Context, filter TrackListFilter) ([]music.LibraryTrack, Window, error) {
	out, _, window, err := c.readTracks(ctx, filter, &filter.After)
	return out, window, err
}

// ReleaseWindow returns the releases behind filter.After.
func (c *Catalog) ReleaseWindow(ctx context.Context, filter ReleaseListFilter) ([]music.LibraryRelease, Window, error) {
	out, _, window, err := c.readReleases(ctx, filter, &filter.After)
	return out, window, err
}

// ArtistWindow returns the artists behind filter.After.
func (c *Catalog) ArtistWindow(ctx context.Context, filter ArtistListFilter) ([]music.LibraryArtist, Window, error) {
	out, _, window, err := c.readArtists(ctx, filter, &filter.After)
	return out, window, err
}

// TrackListIndex describes the whole list of tracks a filter selects.
func (c *Catalog) TrackListIndex(ctx context.Context, filter TrackListFilter) (*ListIndex, error) {
	if filter.FavoriteOnly && filter.UserID == "" {
		return &ListIndex{Step: IndexStep, Positions: []string{}, Letters: []ListLetter{}}, nil
	}
	l, err := c.trackList(ctx, filter)
	if err != nil {
		return nil, err
	}
	return c.listIndex(ctx, l)
}

// ReleaseListIndex describes the whole list of releases a filter selects.
func (c *Catalog) ReleaseListIndex(ctx context.Context, filter ReleaseListFilter) (*ListIndex, error) {
	l, err := c.releaseList(ctx, filter)
	if err != nil {
		return nil, err
	}
	return c.listIndex(ctx, l)
}

// ArtistListIndex describes the whole list of artists a filter selects.
func (c *Catalog) ArtistListIndex(ctx context.Context, filter ArtistListFilter) (*ListIndex, error) {
	l, err := c.artistList(ctx, filter)
	if err != nil {
		return nil, err
	}
	return c.listIndex(ctx, l)
}

// listIndex reads the whole list once, through an index where there is one.
func (c *Catalog) listIndex(ctx context.Context, l *libraryList) (*ListIndex, error) {
	out := &ListIndex{Step: IndexStep, Positions: []string{}, Letters: []ListLetter{}}
	initial := "''::text"
	if l.byName {
		initial = "left(" + l.keys[0].expr + ", 1)"
	}
	values := make([]string, len(l.keys))
	for i, key := range l.keys {
		values[i] = fmt.Sprintf("%s AS k%d", key.expr, i)
	}
	// Every row gets its number; what is kept are the rows at each step, and
	// the last row of each initial. Only those become positions. The inner
	// query names nothing but sort values, so that an index can answer it.
	rows, err := c.db.QueryContext(ctx, fmt.Sprintf(`
		SELECT n, initial, n %% %[1]d = 0, %[2]s FROM (
			SELECT row_number() OVER w AS n, %[3]s AS initial, lead(%[3]s) OVER w AS following, %[4]s
			FROM %[5]s i%[6]s WINDOW w AS (ORDER BY %[7]s ROWS UNBOUNDED PRECEDING)) r
		WHERE n %% %[1]d = 0 OR following IS DISTINCT FROM initial
		ORDER BY n`, IndexStep, l.positionSQL(func(i int) string { return "k" + strconv.Itoa(i) }), initial,
		strings.Join(values, ", "), l.table, l.whereSQL(), l.orderBy()), l.args...)
	if err != nil {
		return nil, wrapDB("index the list", err)
	}
	defer rows.Close()
	for rows.Next() {
		var (
			n             int
			initial, keys string
			step          bool
		)
		if err := rows.Scan(&n, &initial, &step, &keys); err != nil {
			return nil, wrapDB("index the list", err)
		}
		if step {
			at, err := l.encode(keys)
			if err != nil {
				return nil, err
			}
			out.Positions = append(out.Positions, at)
		}
		if l.byName {
			out.addLetter(letterOf(initial), n)
		}
		out.Total = n
	}
	return out, wrapDB("index the list", rows.Err())
}

// addLetter extends the list of letters to the first n rows.
func (x *ListIndex) addLetter(letter string, n int) {
	last := len(x.Letters) - 1
	if last < 0 || x.Letters[last].Letter != letter {
		x.Letters = append(x.Letters, ListLetter{Letter: letter, Start: x.Total})
		last++
	}
	x.Letters[last].Count = n - x.Letters[last].Start
}

// letterOf is the group a sort key belongs to. library_sort_key leaves a blank,
// a digit, a letter or a character of another script at the beginning.
func letterOf(initial string) string {
	switch {
	case initial == "" || initial < "a":
		return "#"
	case initial <= "z":
		return strings.ToUpper(initial)
	default:
		return "…"
	}
}
