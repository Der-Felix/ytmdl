// Package youtube resolves audio sources on YouTube and YouTube Music through
// yt-dlp. The same implementation serves both platforms; they differ only in
// how a search is addressed, which is what SearchMode selects.
package youtube

import (
	"context"
	"fmt"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/httpx"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/provider"
	"ytdm/backend/internal/ytdlp"
)

// ProviderName is the identifier of the plain YouTube media provider.
const ProviderName = "youtube"

// SearchMode selects how candidates are looked up.
type SearchMode string

const (
	// SearchVideos uses YouTube's general video search.
	SearchVideos SearchMode = "videos"
	// SearchMusic uses the YouTube Music search page, which returns songs
	// rather than videos.
	SearchMusic SearchMode = "music"
)

// allowedHosts are the only hosts a media URL may point at.
var allowedHosts = []string{"youtube.com", "youtu.be", "music.youtube.com", "youtube-nocookie.com"}

// musicSongsFilter restricts a YouTube Music search to songs. It is the
// parameter the web client itself sends for the "Songs" tab.
const musicSongsFilter = "EgWKAQIIAWoKEAoQCRADEAQQBQ%3D%3D"

// Config configures a media provider instance.
type Config struct {
	// Name is the provider identifier reported to the rest of the backend.
	Name string
	// Mode selects the search backend.
	Mode SearchMode
	// Client is the yt-dlp adapter.
	Client *ytdlp.Client
	// Limit bounds how many candidates a search returns.
	Limit int
	// EnrichLimit bounds how many candidates without a runtime are looked up
	// in full. Without a runtime the matching engine cannot judge a candidate,
	// so a small number of extra lookups is worth it.
	EnrichLimit int
	// MusicService marks candidates as coming from a dedicated music
	// catalogue, which the matcher uses to break ties.
	MusicService bool
	// RequestsPerSecond paces search and resolve operations. Zero or negative disables pacing.
	RequestsPerSecond float64
	// Burst is the token bucket burst capacity.
	Burst int
	// CombinedAudioFallback permits resolving an item that offers no audio
	// only stream to a combined audio/video stream whose audio the downloader
	// then copies out. Off by default: it transfers video bytes that are
	// discarded, and it holds the session for the whole transfer.
	CombinedAudioFallback bool
}

// limiter paces requests across concurrent workers.
type limiter struct {
	mu       sync.Mutex
	interval time.Duration
	burst    float64
	tokens   float64
	last     time.Time
}

func newLimiter(ratePerSecond float64, burst int) *limiter {
	if ratePerSecond <= 0 {
		return nil
	}
	interval := time.Duration(float64(time.Second) / ratePerSecond)
	if interval <= 0 {
		interval = time.Nanosecond
	}
	b := float64(max(burst, 1))
	return &limiter{
		interval: interval,
		burst:    b,
		tokens:   b,
	}
}

func (l *limiter) Wait(ctx context.Context) error {
	if l == nil || l.interval <= 0 {
		return nil
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	delay := l.reserve()
	if delay <= 0 {
		return nil
	}
	timer := time.NewTimer(delay)
	defer timer.Stop()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-timer.C:
		return nil
	}
}

func (l *limiter) reserve() time.Duration {
	l.mu.Lock()
	defer l.mu.Unlock()

	now := time.Now()
	if l.last.IsZero() {
		l.last = now
	}
	if elapsed := now.Sub(l.last); elapsed > 0 {
		l.tokens = min(l.burst, l.tokens+float64(elapsed)/float64(l.interval))
		l.last = now
	}
	l.tokens--
	if l.tokens >= 0 {
		return 0
	}
	return time.Duration(-l.tokens * float64(l.interval))
}

// MediaProvider finds and resolves audio sources through yt-dlp.
type MediaProvider struct {
	name         string
	mode         SearchMode
	client       *ytdlp.Client
	limit        int
	enrichLimit  int
	musicService bool
	limiter      *limiter

	// combinedFallback permits offering the audio of a combined audio/video
	// stream when an item has no audio only stream. It is off unless the
	// operator switched it on.
	combinedFallback bool
}

var (
	_ provider.MediaProvider = (*MediaProvider)(nil)
	_ provider.Availability  = (*MediaProvider)(nil)
)

// New builds a media provider.
func New(cfg Config) (*MediaProvider, error) {
	if cfg.Client == nil {
		return nil, apperr.New(apperr.CodeInternal, "The media provider needs a yt-dlp client.")
	}
	name := strings.TrimSpace(cfg.Name)
	if name == "" {
		name = ProviderName
	}
	mode := cfg.Mode
	if mode == "" {
		mode = SearchVideos
	}
	limit := cfg.Limit
	if limit <= 0 {
		limit = 10
	}
	enrich := cfg.EnrichLimit
	if enrich < 0 {
		enrich = 0
	}
	if cfg.EnrichLimit == 0 {
		enrich = 3
	}
	p := &MediaProvider{
		name:             name,
		mode:             mode,
		limit:            limit,
		enrichLimit:      enrich,
		musicService:     cfg.MusicService,
		limiter:          newLimiter(cfg.RequestsPerSecond, cfg.Burst),
		combinedFallback: cfg.CombinedAudioFallback,
	}
	p.client = p.paced(cfg.Client)
	return p, nil
}

// paced binds the provider's request pacing to client. Pacing happens at the
// process start, so a search or extraction answered from the yt-dlp query
// cache costs neither time nor request budget.
func (p *MediaProvider) paced(client *ytdlp.Client) *ytdlp.Client {
	if p.limiter == nil || client == nil {
		return client
	}
	return client.WithPacer(p.limiter)
}

// Name returns the provider identifier.
func (p *MediaProvider) Name() string { return p.name }

// Family returns the platform family (YouTube platform family).
func (p *MediaProvider) Family() provider.Family { return provider.FamilyYouTube }

// WithClient returns an immutable copy of MediaProvider bound to client.
func (p *MediaProvider) WithClient(client *ytdlp.Client) *MediaProvider {
	clone := *p
	clone.client = p.paced(client)
	return &clone
}

// WithCookieFile returns an immutable copy of MediaProvider using the specified cookie file.
func (p *MediaProvider) WithCookieFile(cookieFile string) *MediaProvider {
	if p.client == nil {
		return p
	}
	return p.WithClient(p.client.WithCookieFile(cookieFile))
}

// WithExecutionGate returns an immutable provider copy whose yt-dlp process
// starts use the supplied managed-session gate.
func (p *MediaProvider) WithExecutionGate(gate ytdlp.ExecutionGate) *MediaProvider {
	if p.client == nil {
		return p
	}
	return p.WithClient(p.client.WithExecutionGate(gate))
}

var youtubeVideoIDRe = regexp.MustCompile(`^[A-Za-z0-9_-]{11}$`)

func isYouTubeVideoID(id string) bool {
	return youtubeVideoIDRe.MatchString(strings.TrimSpace(id))
}

func isChannelOrPlaylistURL(rawURL string) bool {
	lower := strings.ToLower(rawURL)
	return strings.Contains(lower, "/channel/") ||
		strings.Contains(lower, "/c/") ||
		strings.Contains(lower, "/@") ||
		strings.Contains(lower, "/user/") ||
		strings.Contains(lower, "/playlist") ||
		strings.Contains(lower, "list=")
}

func isWatchURL(rawURL string) bool {
	if ValidateMediaURL(rawURL) != nil {
		return false
	}
	lower := strings.ToLower(rawURL)
	return (strings.Contains(lower, "watch?v=") || strings.Contains(lower, "youtu.be/")) &&
		!isChannelOrPlaylistURL(rawURL)
}

// Available reports whether yt-dlp can be executed.
func (p *MediaProvider) Available(ctx context.Context) error {
	return p.client.Available(ctx)
}

// Search returns the candidates that might carry the wanted track.
func (p *MediaProvider) Search(ctx context.Context, track music.Track) ([]provider.MediaCandidate, error) {
	// 1. Direct-ID Fast Path: If track carries a known video ID from ytmusic/youtube
	if candidate, ok, err := p.probeDirectID(ctx, track); err != nil {
		return nil, err
	} else if ok {
		return []provider.MediaCandidate{candidate}, nil
	}

	query := provider.SearchQuery(track)
	if strings.TrimSpace(query) == "" {
		return nil, apperr.New(apperr.CodeInvalidRequest, "The track has neither an artist nor a title to search for.")
	}

	var (
		results []ytdlp.Info
		err     error
	)
	switch p.mode {
	case SearchMusic:
		results, err = p.client.Query(ctx, musicSearchURL(query),
			"--flat-playlist", "--playlist-items", "1:"+strconv.Itoa(p.limit))
	default:
		results, err = p.client.Search(ctx, "ytsearch", query, p.limit)
	}
	if err != nil {
		return nil, err
	}

	candidates := make([]provider.MediaCandidate, 0, len(results))
	for _, info := range results {
		candidate, ok := p.toCandidate(info)
		if !ok {
			continue
		}
		candidates = append(candidates, candidate)
		if len(candidates) >= p.limit {
			break
		}
	}

	if err := p.enrichDurations(ctx, track.Title, candidates); err != nil {
		return nil, err
	}
	return candidates, nil
}

// probeDirectID attempts to directly resolve the track if its SourceID is a valid YouTube video ID.
func (p *MediaProvider) probeDirectID(ctx context.Context, track music.Track) (provider.MediaCandidate, bool, error) {
	sourceProvider := strings.TrimSpace(track.SourceProvider)
	if sourceProvider != "ytmusic" && sourceProvider != "youtube" {
		return provider.MediaCandidate{}, false, nil
	}
	sourceID := strings.TrimSpace(track.SourceID)
	if !isYouTubeVideoID(sourceID) {
		return provider.MediaCandidate{}, false, nil
	}

	target := watchURL(sourceID)
	results, err := p.client.Query(ctx, target, "--no-playlist")
	if err != nil {
		// Let the orchestrator retain candidate-specific causes while searching
		// alternatives. Swallowing an age gate here turned it into MATCH_FAILED
		// after a flat result with missing artist/duration was ranked.
		return provider.MediaCandidate{}, false, err
	}
	if len(results) == 0 {
		return provider.MediaCandidate{}, false, nil
	}

	candidate, ok := p.toCandidate(results[0])
	if !ok {
		return provider.MediaCandidate{}, false, nil
	}
	// Resolve addresses the candidate by exactly the URL that was probed, so
	// it reuses this extraction instead of starting a second, identical one.
	candidate.URL = target

	// Validate plausibility: if track duration is known and candidate duration is known,
	// ensure they don't deviate wildly (e.g. max 15 seconds)
	if !music.CompatibleDuration(track.DurationMS, candidate.DurationMS) {
		return provider.MediaCandidate{}, false, nil
	}

	return candidate, true, nil
}

// Resolve turns a candidate into a downloadable source including its formats.
func (p *MediaProvider) Resolve(ctx context.Context, candidate provider.MediaCandidate) (*provider.MediaSource, error) {
	target := strings.TrimSpace(candidate.URL)
	if target == "" && candidate.ID != "" {
		target = watchURL(candidate.ID)
	}
	if err := ValidateMediaURL(target); err != nil {
		return nil, err
	}

	results, err := p.client.Query(ctx, target, "--no-playlist")
	if err != nil {
		return nil, err
	}
	if len(results) == 0 {
		return nil, apperr.Newf(apperr.CodeTrackNotFound, "No media could be resolved for %q.", target)
	}
	info := results[0]

	source := &provider.MediaSource{
		Provider:   p.name,
		ID:         info.ID,
		URL:        info.PageURL(),
		Title:      info.DisplayTitle(),
		Uploader:   info.UploaderName(),
		DurationMS: info.DurationMS(),
	}
	for _, format := range info.AudioFormats() {
		source.Formats = append(source.Formats, provider.AudioFormat{
			ID:                  format.FormatID,
			Codec:               format.ACodec,
			Container:           containerOf(format),
			BitrateKbps:         format.Bitrate(),
			SampleRate:          format.ASR,
			Channels:            format.AudioChannels,
			Filesize:            format.Size(),
			TransferBitrateKbps: format.Bitrate(),
		})
	}
	if len(source.Formats) > 0 {
		// An audio only stream is always preferred; a combined stream is never
		// offered next to one.
		return source, nil
	}

	// No audio only stream exists. With the fallback switched off this is the
	// rejection the item always had, with the same code and wording, so the
	// orchestrator ends the attempt exactly as before.
	if !p.combinedFallback {
		return nil, apperr.Newf(apperr.CodeDownloadFailed,
			"The media item %q offers no audio only stream (%s).", source.ID, formatShape(info.Formats))
	}

	// Offering the audio of a combined stream means transferring its video as
	// well, so it happens only for a stream whose own format record proves it
	// worth it.
	if combined := combinedAudioFormats(info); len(combined) > 0 {
		best := combined[0]
		container, _ := provider.ExtractableAudioCodec(best.ACodec)
		source.Formats = append(source.Formats, provider.AudioFormat{
			ID:                  best.FormatID,
			Codec:               best.ACodec,
			Container:           container,
			BitrateKbps:         best.AudioBitrate(),
			SampleRate:          best.ASR,
			Channels:            best.AudioChannels,
			Filesize:            best.Size(),
			Combined:            true,
			VideoCodec:          best.VCodec,
			TransferBitrateKbps: best.TransferBitrate(),
		})
		return source, nil
	}

	// The item exists and the platform answered, but not even a combined
	// stream is usable. That is a statement about the format answer, not about
	// the item, so it stays candidate scoped. It is not retried: the answer is
	// reused from the query cache for longer than the retry backoff runs.
	return nil, apperr.Newf(apperr.CodeUnsupportedMediaFormat,
		"The media item %q offers no audio only stream (%s).", source.ID, formatShape(info.Formats))
}

// formatShape summarises what an item offered instead of an audio only
// stream. It consists of counts and bitrates only: no format address, no
// identifier and no raw tool output, so it is safe for logs and stored error
// messages. The muxed bitrates tell what extracting the audio from a combined
// stream would cost in transfer, should that path ever be considered.
func formatShape(formats []ytdlp.Format) string {
	var muxed, videoOnly, videoUnknownAudio, images, unknown, other int
	var muxedTotalKbps, muxedAudioKbps float64
	for _, f := range formats {
		video := strings.TrimSpace(f.VCodec)
		audio := strings.TrimSpace(f.ACodec)
		videoKnown := video != "" && !strings.EqualFold(video, "none")
		switch {
		case videoKnown && f.HasAudio():
			muxed++
			muxedTotalKbps = max(muxedTotalKbps, f.TBR)
			muxedAudioKbps = max(muxedAudioKbps, f.ABR)
		case videoKnown && strings.EqualFold(audio, "none"):
			videoOnly++
		case videoKnown:
			videoUnknownAudio++
		case strings.EqualFold(video, "none") && strings.EqualFold(audio, "none"):
			images++
		case video == "" && audio == "":
			unknown++
		default:
			other++
		}
	}
	shape := fmt.Sprintf("formats: %d total, %d muxed, %d video only, %d video with unknown audio, %d images, %d unknown, %d other",
		len(formats), muxed, videoOnly, videoUnknownAudio, images, unknown, other)
	if muxed > 0 {
		shape += fmt.Sprintf("; muxed up to %.0f kbps total, %.0f kbps audio", muxedTotalKbps, muxedAudioKbps)
	}
	return shape
}

// toCandidate maps one yt-dlp result onto a candidate. Entries that cannot
// carry a normal track — live streams and items without an id — are dropped.
func (p *MediaProvider) toCandidate(info ytdlp.Info) (provider.MediaCandidate, bool) {
	if strings.TrimSpace(info.ID) == "" {
		return provider.MediaCandidate{}, false
	}
	if info.IsLive || info.LiveStatus == "is_live" || info.LiveStatus == "is_upcoming" {
		return provider.MediaCandidate{}, false
	}
	if strings.HasPrefix(strings.TrimSpace(info.ID), "UC") {
		return provider.MediaCandidate{}, false
	}

	pageURL := info.PageURL()
	if isChannelOrPlaylistURL(pageURL) || ValidateMediaURL(pageURL) != nil {
		return provider.MediaCandidate{}, false
	}

	title := info.DisplayTitle()
	artists := splitArtists(info.DisplayArtist())
	uploader := StripTopicSuffix(info.UploaderName())
	if len(artists) == 0 {
		// A general video title usually reads "Artist - Title"; splitting it
		// gives the matcher something to compare the credits against.
		if artist, rest, ok := splitArtistTitle(info.Title); ok {
			artist, rest = provider.UploaderNamesArtist(artist, rest, uploader)
			artists = splitArtists(artist)
			if strings.TrimSpace(info.Track) == "" {
				title = rest
			}
		}
	}
	if len(artists) == 0 && uploader != "" && uploader != info.UploaderName() {
		// An auto generated "<Artist> - Topic" channel names the artist
		// directly, which is more reliable than any title heuristic.
		artists = []string{uploader}
	}

	return provider.MediaCandidate{
		Provider:       p.name,
		ID:             info.ID,
		URL:            pageURL,
		Title:          title,
		Artists:        artists,
		Album:          strings.TrimSpace(info.Album),
		DurationMS:     info.DurationMS(),
		Uploader:       uploader,
		IsMusicService: p.musicService,
	}, true
}

// enrichDurations looks up the runtime of the first candidates that came back
// without one. A candidate whose runtime is unknown cannot be judged reliably,
// and the flat search result of some platforms omits it.
//
// The few lookups go to the candidates whose title names the wanted title
// first, and to the others in search order after that. A flat result carries
// no artist either, and a candidate without one is rejected outright, so the
// upload with the right title must not go without a lookup because the search
// listed it fourth.
func (p *MediaProvider) enrichDurations(ctx context.Context, wantedTitle string, candidates []provider.MediaCandidate) error {
	if p.enrichLimit <= 0 {
		return nil
	}

	targets := make([]string, 0, p.enrichLimit)
	index := make(map[string]int, p.enrichLimit)
	for _, i := range enrichOrder(wantedTitle, candidates) {
		if candidates[i].DurationMS > 0 {
			continue
		}
		if !isWatchURL(candidates[i].URL) {
			continue
		}
		targets = append(targets, candidates[i].URL)
		index[candidates[i].ID] = i
		if len(targets) >= p.enrichLimit {
			break
		}
	}
	if len(targets) == 0 {
		return nil
	}

	for _, target := range targets {
		if ctx.Err() != nil {
			return nil
		}
		results, err := p.client.Query(ctx, target, "--no-playlist")
		if err != nil && refusesExtraction(err) {
			// A bot challenge or rate limit on the extraction is not a
			// missing runtime. Swallowed here, it left the candidates
			// without runtime and credits, the matcher scored them 0.0,
			// and the item failed for good with MATCH_FAILED although the
			// provider had only refused to answer. Resolving any of these
			// candidates would meet the same refusal.
			return err
		}
		if err != nil || len(results) == 0 {
			// Enrichment is best effort: a candidate that stays without a
			// runtime is simply scored more cautiously.
			continue
		}
		info := results[0]
		i, ok := index[info.ID]
		if !ok {
			continue
		}
		if duration := info.DurationMS(); duration > 0 {
			candidates[i].DurationMS = duration
		}
		if album := strings.TrimSpace(info.Album); album != "" && candidates[i].Album == "" {
			candidates[i].Album = album
		}
		if artists := splitArtists(info.DisplayArtist()); len(artists) > 0 && len(candidates[i].Artists) == 0 {
			candidates[i].Artists = artists
		}
	}
	return nil
}

// refusesExtraction reports an answer with which the platform refuses to
// extract anything for this session or server: a session protection response
// (bot challenge, sign-in demand, session throttle, a closed session gate) or
// a provider rate limit. A timeout or network failure is not among them; the
// enrichment stays best effort for those.
//
// A tool that cannot get at any format (TOOL_EXTRACTION_BROKEN) is reported
// too: swallowed, it would leave the candidates unscored in the same way,
// while resolving any of them meets the same failure.
func refusesExtraction(err error) bool {
	switch apperr.CodeOf(err) {
	case apperr.CodeProviderRateLimited, apperr.CodeToolExtractionBroken:
		return true
	}
	return apperr.ScopeOf(err) == apperr.ScopeSession
}

// enrichOrder returns the candidate indices in the order they are looked up:
// those whose title contains the wanted title, then the rest, each group in
// search order.
func enrichOrder(wantedTitle string, candidates []provider.MediaCandidate) []int {
	wanted := strings.ToLower(strings.TrimSpace(wantedTitle))
	order := make([]int, 0, len(candidates))
	var rest []int
	for i := range candidates {
		if wanted != "" && strings.Contains(strings.ToLower(candidates[i].Title), wanted) {
			order = append(order, i)
			continue
		}
		rest = append(rest, i)
	}
	return append(order, rest...)
}

// ValidateMediaURL checks that a URL points at a supported platform.
func ValidateMediaURL(raw string) error {
	parsed, err := httpx.ValidateURL(raw)
	if err != nil {
		return err
	}
	if !httpx.HasHostSuffix(parsed, allowedHosts...) {
		return apperr.Newf(apperr.CodeInvalidRequest,
			"The host %q is not a supported media source.", parsed.Hostname())
	}
	return nil
}

// musicSearchURL builds the YouTube Music search page URL for a query.
func musicSearchURL(query string) string {
	return "https://music.youtube.com/search?q=" + url.QueryEscape(query) + "&sp=" + musicSongsFilter
}

func watchURL(id string) string {
	return "https://www.youtube.com/watch?v=" + url.QueryEscape(id)
}

// containerOf returns the container of a format.
func containerOf(format ytdlp.Format) string {
	if c := strings.TrimSpace(format.Container); c != "" {
		return strings.TrimSuffix(c, "_dash")
	}
	return strings.TrimSpace(format.Ext)
}
