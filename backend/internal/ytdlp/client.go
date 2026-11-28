// Package ytdlp is the technical adapter around the yt-dlp binary. It builds
// argument vectors, runs the process under a context and turns the machine
// readable output into Go values. No music or job logic lives here.
package ytdlp

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"sync"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/throughput"
)

// progressMarker prefixes the machine readable progress lines. yt-dlp renders
// the template verbatim, so the backend never has to parse the human readable
// progress bar.
const progressMarker = "@YTDM-PROGRESS@"

// progressTemplate is passed to --progress-template. Missing values are
// rendered as "NA" by yt-dlp.
const progressTemplate = "download:" + progressMarker +
	"%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s"

var validPlayerClientsRe = regexp.MustCompile(`^[a-zA-Z0-9_,+-]+$`)

// ValidatePlayerClients checks whether the player clients override syntax is valid.
func ValidatePlayerClients(clients string) error {
	trimmed := strings.TrimSpace(clients)
	if trimmed == "" {
		return nil
	}
	if !validPlayerClientsRe.MatchString(trimmed) {
		return fmt.Errorf("invalid player clients %q: must contain only alphanumeric characters, commas, underscores, pluses, and hyphens", clients)
	}
	return nil
}

// Options configures the client.
type Options struct {
	// Binary is the yt-dlp executable, either an absolute path or a name that
	// is resolved through PATH.
	Binary string
	// CookieFile is an optional cookies.txt for age restricted content.
	CookieFile string
	// PlayerClients is an optional comma-separated list of player client names
	// to pass to yt-dlp via --extractor-args "youtube:player_client=...".
	PlayerClients string
	// Timeout bounds metadata queries. Downloads use the caller's context.
	Timeout time.Duration
	// FFmpegLocation is passed on when set, so that yt-dlp finds the same
	// ffmpeg the backend uses.
	FFmpegLocation string
	Logger         *slog.Logger

	// QueryCache bounds the reuse of identical metadata queries. Zero values
	// select the defaults; DisableQueryCache switches reuse off entirely.
	QueryCache        QueryCacheOptions
	DisableQueryCache bool
	// Recorder counts process starts, reused answers and error codes per
	// Label for the hourly throughput summary. It may be nil.
	Recorder *throughput.Recorder
	// Label names the provider family in the throughput counters.
	Label string
}

// ExecutionGate is acquired immediately before a yt-dlp process starts and
// held until that process exits. Managed-session callers bind a per-session
// implementation; unauthenticated and non-YouTube clients leave it nil.
type ExecutionGate interface {
	Acquire(ctx context.Context) (release func(), err error)
}

// Pacer spaces out the process starts of one provider. It is consulted only
// when a process is really started, so an answer reused from the query cache
// neither waits nor consumes the provider's request budget.
type Pacer interface {
	Wait(ctx context.Context) error
}

// Client runs yt-dlp.
type Client struct {
	binary         string
	cookieFile     string
	playerClients  string
	timeout        time.Duration
	ffmpegLocation string
	logger         *slog.Logger
	executionGate  ExecutionGate
	pacer          Pacer

	// cache is shared by every copy derived from the same client. Its keys
	// contain the complete argument vector, so copies bound to different
	// cookie files never see each other's results.
	cache    *queryCache
	recorder *throughput.Recorder
	label    string
}

// New builds a client. An empty binary name falls back to "yt-dlp".
func New(opts Options) *Client {
	binary := strings.TrimSpace(opts.Binary)
	if binary == "" {
		binary = "yt-dlp"
	}
	timeout := opts.Timeout
	if timeout <= 0 {
		timeout = 2 * time.Minute
	}
	logger := opts.Logger
	if logger == nil {
		logger = slog.New(slog.NewTextHandler(io.Discard, nil))
	}
	var playerClients string
	if trimmed := strings.TrimSpace(opts.PlayerClients); trimmed != "" {
		if err := ValidatePlayerClients(trimmed); err == nil {
			playerClients = trimmed
		} else {
			logger.Warn("invalid player clients configuration rejected",
				"player_clients", opts.PlayerClients,
				"error", err.Error())
		}
	}
	label := strings.TrimSpace(opts.Label)
	if label == "" {
		label = "ytdlp"
	}
	var cache *queryCache
	if !opts.DisableQueryCache {
		cache = newQueryCache(opts.QueryCache)
	}
	return &Client{
		binary:         binary,
		cookieFile:     opts.CookieFile,
		playerClients:  playerClients,
		timeout:        timeout,
		ffmpegLocation: opts.FFmpegLocation,
		logger:         logger,
		cache:          cache,
		recorder:       opts.Recorder,
		label:          label,
	}
}

// WithLabel returns a shallow copy whose throughput counters are reported
// under label, for example the provider family it serves.
func (c *Client) WithLabel(label string) *Client {
	clone := *c
	if trimmed := strings.TrimSpace(label); trimmed != "" {
		clone.label = trimmed
	}
	return &clone
}

// WithPacer returns a shallow copy whose metadata process starts wait for
// pacer first. Downloads are paced by the media session gate instead.
func (c *Client) WithPacer(pacer Pacer) *Client {
	clone := *c
	clone.pacer = pacer
	return &clone
}

// WithoutQueryCache returns a shallow copy that always runs its queries.
// Credential probes need a fresh answer by definition.
func (c *Client) WithoutQueryCache() *Client {
	clone := *c
	clone.cache = nil
	return &clone
}

// count adds one to the throughput counter of this client's label.
func (c *Client) count(op, what string) {
	if c.recorder == nil || op == "" {
		return
	}
	c.recorder.Inc("ytdlp." + c.label + "." + op + "." + what)
}

// countError records the error class a started process ended with.
func (c *Client) countError(op string, err error) {
	if err == nil {
		return
	}
	c.count(op, "error."+string(apperr.CodeOf(err)))
	if errors.Is(err, ErrAgeRestricted) {
		c.count(op, "candidate.age_restricted")
	}
	if errors.Is(err, ErrItemUnavailable) {
		c.count(op, "candidate.unavailable")
	}
	if errors.Is(err, ErrPremiumRequired) {
		c.count(op, "candidate.premium_required")
	}
}

// Binary returns the configured executable.
func (c *Client) Binary() string { return c.binary }

// CookieFile returns the currently configured cookie file path.
func (c *Client) CookieFile() string { return c.cookieFile }

// WithCookieFile returns a shallow copy of Client configured to use the specified cookie file.
// The original Client remains unmodified, ensuring thread-safety for concurrent multi-worker use.
func (c *Client) WithCookieFile(cookieFile string) *Client {
	clone := *c
	clone.cookieFile = strings.TrimSpace(cookieFile)
	return &clone
}

// WithExecutionGate returns a shallow client copy whose every process start
// participates in gate. The original client remains unchanged.
func (c *Client) WithExecutionGate(gate ExecutionGate) *Client {
	clone := *c
	clone.executionGate = gate
	return &clone
}

// SetExecutionGate installs the base client's gate during application wiring,
// before the client is exposed to concurrent callers. Session-bound clones
// override it with WithExecutionGate.
func (c *Client) SetExecutionGate(gate ExecutionGate) { c.executionGate = gate }

// Available reports whether the binary can be executed.
func (c *Client) Available(ctx context.Context) error {
	if _, err := c.Version(ctx); err != nil {
		return err
	}
	return nil
}

// Version returns the yt-dlp version string.
func (c *Client) Version(ctx context.Context) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, 20*time.Second)
	defer cancel()

	out, err := c.run(ctx, "", "--version")
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(string(out)), nil
}

// baseArgs are the flags every invocation shares.
//
// Warnings are not suppressed: yt-dlp states only as a warning that it could
// not solve the player's JavaScript challenges or that nothing but images was
// left, and the error that follows ("Requested format is not available") reads
// the same as for a single video without audio. Standard error is only held
// in memory for the classifier and never logged as a whole; the messages built
// from it quote the ERROR line (see statementLine), so warnings add no log
// lines. Apart from the extraction rule, the classifier reads standard error
// without the warnings, as before (see withoutWarnings).
func (c *Client) baseArgs() []string {
	args := []string{
		"--ignore-config", // never pick up a user configuration file
		"--no-colors",
		"--socket-timeout", "30",
	}
	if c.cookieFile != "" {
		args = append(args, "--cookies", c.cookieFile)
	}
	if c.playerClients != "" {
		args = append(args, "--extractor-args", fmt.Sprintf("youtube:player_client=%s", c.playerClients))
	}
	if c.ffmpegLocation != "" {
		args = append(args, "--ffmpeg-location", c.ffmpegLocation)
	}
	return args
}

// Query runs yt-dlp in metadata only mode and decodes the newline delimited
// JSON it prints. target is a URL or a search expression such as
// "ytsearch10:artist title".
//
// --dump-json implies --simulate, so the query never writes a file and needs
// no further flags to keep it from doing so.
func (c *Client) Query(parent context.Context, target string, extra ...string) ([]Info, error) {
	ctx, cancel := context.WithTimeout(parent, c.timeout)
	defer cancel()

	args := append(c.baseArgs(), "--dump-json")
	args = append(args, extra...)
	args = append(args, "--", target)

	kind := queryKindOf(extra)
	query := func() ([]Info, error) {
		out, err := c.run(ctx, string(kind), args...)
		if err != nil {
			return nil, err
		}
		return decodeInfoLines(out)
	}
	if c.cache == nil {
		infos, err := query()
		return infos, callerEnded(parent, err)
	}

	infos, err, outcome := c.cache.do(ctx, queryCacheKey(c.binary, args), kind, query)
	if outcome != outcomeProcess {
		c.count(string(kind), string(outcome))
	}
	return infos, callerEnded(parent, err)
}

// callerEnded reports a query that failed because the caller's own context
// ended - the job was cancelled or the item's time limit passed - as the
// cancellation it is, carrying the context error. Only a query that outran
// its own timeout while the caller was still waiting is a provider condition.
// Classifying the caller's end as a provider timeout would pause the whole
// provider family and mark the session pool for a purely local reason.
func callerEnded(parent context.Context, err error) error {
	if err == nil {
		return nil
	}
	if parentErr := parent.Err(); parentErr != nil {
		return apperr.Wrap(apperr.CodeJobCancelled, "The query was cancelled.", parentErr)
	}
	return err
}

// ChannelID resolves a YouTube channel address to its canonical UC id. It is
// what turns a handle URL such as https://www.youtube.com/@artist — which
// carries no id at all — into something the providers can look up.
//
// --flat-playlist keeps yt-dlp from walking the channel's videos, and
// --playlist-items 1 bounds the work further; only the channel object itself
// is of interest. The answer is a single JSON document rather than the newline
// delimited stream Query decodes, which is why this does not go through it.
func (c *Client) ChannelID(parent context.Context, target string) (string, error) {
	ctx, cancel := context.WithTimeout(parent, c.timeout)
	defer cancel()

	args := append(c.baseArgs(),
		"--dump-single-json",
		"--flat-playlist",
		"--playlist-items", "1",
		"--", target,
	)

	out, err := c.run(ctx, "channel", args...)
	if err != nil {
		if parent.Err() != nil {
			return "", callerEnded(parent, err)
		}
		return "", apperr.Wrap(apperr.CodeProviderUnavailable,
			"The YouTube channel could not be resolved.", err)
	}

	var info Info
	if err := json.Unmarshal(out, &info); err != nil {
		return "", apperr.Wrap(apperr.CodeProviderUnavailable,
			"The answer for the YouTube channel could not be read.", err)
	}
	if info.ChannelID == "" {
		return "", apperr.New(apperr.CodeArtistNotFound,
			"This YouTube address does not point at a channel.")
	}
	return info.ChannelID, nil
}

// Search returns the flat search results for a query on the given search
// prefix, for example "ytsearch" or "ytmsearch".
func (c *Client) Search(ctx context.Context, prefix, query string, limit int) ([]Info, error) {
	if limit <= 0 {
		limit = 10
	}
	target := fmt.Sprintf("%s%d:%s", prefix, limit, query)
	return c.Query(ctx, target, "--flat-playlist")
}

// Progress is one download progress report.
type Progress struct {
	DownloadedBytes int64
	TotalBytes      int64
	Percent         float64
	SpeedBytesPerS  float64
	ETASeconds      int
}

// ProgressFunc receives progress updates during a download.
type ProgressFunc func(Progress)

// DownloadRequest describes a single download.
type DownloadRequest struct {
	// URL is the page to download from.
	URL string
	// Dir is an empty directory the file is written into.
	Dir string
	// FormatSelector is passed to -f.
	FormatSelector string
	// Retries bounds yt-dlp's own retry attempts.
	Retries int
	// RateLimit optionally limits download rate (e.g. "2M", "5M", "10M").
	RateLimit string
	// CookieFile optionally overrides the cookie file for this invocation.
	CookieFile string
	// MaxFilesizeBytes lets yt-dlp refuse a stream whose announced size
	// exceeds the limit before it transfers anything. It is an early exit for
	// the streams that announce a size; a stream that announces none - a
	// segmented one, typically - is bounded by the caller instead.
	MaxFilesizeBytes int64
	// ProcessTimeout bounds how long the yt-dlp process may run. The limit
	// starts only once the execution slot has been granted: waiting for a
	// busy session is bounded by ctx alone and never consumes this budget.
	// Zero means no limit beyond ctx.
	ProcessTimeout time.Duration
}

// ErrProcessTimeout marks a download whose process outran
// DownloadRequest.ProcessTimeout while the caller's context was still live.
var ErrProcessTimeout = errors.New("download process exceeded its time limit")

// ErrMaxFilesize marks a download yt-dlp refused because the stream is larger
// than DownloadRequest.MaxFilesizeBytes. yt-dlp reports that refusal on
// standard output and still exits successfully, so it has to be recognised.
var ErrMaxFilesize = errors.New("download refused by the file size limit")

// maxFilesizeMarker is the wording yt-dlp prints when it aborts a transfer
// because of --max-filesize ("File is larger than max-filesize (...). Aborting.").
const maxFilesizeMarker = "larger than max-filesize"

// Download fetches the audio stream and returns the path of the written file.
// The process is bound to ctx: cancelling it terminates yt-dlp, which is how
// job cancellation reaches the running download.
func (c *Client) Download(ctx context.Context, req DownloadRequest, onProgress ProgressFunc) (string, error) {
	if strings.TrimSpace(req.URL) == "" {
		return "", apperr.New(apperr.CodeInvalidRequest, "A download needs a source URL.")
	}
	if strings.TrimSpace(req.Dir) == "" {
		return "", apperr.New(apperr.CodeInternal, "A download needs a target directory.")
	}
	if err := os.MkdirAll(req.Dir, 0o755); err != nil {
		return "", apperr.Wrap(apperr.CodeInternal, "The download directory could not be created.", err)
	}

	selector := req.FormatSelector
	if selector == "" {
		selector = DefaultFormatSelector
	}
	retries := req.Retries
	if retries <= 0 {
		retries = 3
	}

	client := c
	if trimmed := strings.TrimSpace(req.CookieFile); trimmed != "" {
		client = c.WithCookieFile(trimmed)
	}
	releaseExecution, err := client.acquireExecution(ctx)
	if err != nil {
		// Waiting for the slot ended because the caller gave up: report it as
		// the cancellation it is, keeping the context error inspectable.
		if ctxErr := ctx.Err(); ctxErr != nil {
			return "", apperr.Wrap(apperr.CodeJobCancelled, "The download was cancelled.", ctxErr)
		}
		return "", err
	}
	defer releaseExecution()

	// The process budget starts now that the slot is held.
	procCtx := ctx
	if req.ProcessTimeout > 0 {
		var cancel context.CancelFunc
		procCtx, cancel = context.WithTimeout(ctx, req.ProcessTimeout)
		defer cancel()
	}

	args := append(client.baseArgs(), downloadArgs(selector, retries, req.Dir, req.RateLimit, req.MaxFilesizeBytes)...)
	args = append(args, "--", req.URL)

	cmd := client.command(procCtx, args...)
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return "", apperr.Wrap(apperr.CodeInternal, "The yt-dlp output could not be captured.", err)
	}
	var stderr bytes.Buffer
	cmd.Stderr = &stderr

	if err := cmd.Start(); err != nil {
		return "", startError(client.binary, err)
	}
	client.count("download", "process")

	var (
		wg              sync.WaitGroup
		refusedOversize bool
	)
	wg.Add(1)
	go func() {
		defer wg.Done()
		scanner := bufio.NewScanner(stdout)
		scanner.Buffer(make([]byte, 0, 64*1024), 1024*1024)
		for scanner.Scan() {
			line := scanner.Text()
			if !strings.HasPrefix(line, progressMarker) {
				if strings.Contains(strings.ToLower(line), maxFilesizeMarker) {
					refusedOversize = true
				}
				continue
			}
			if onProgress == nil {
				continue
			}
			if p, ok := parseProgress(strings.TrimPrefix(line, progressMarker)); ok {
				onProgress(p)
			}
		}
		// The scanner stops at a line longer than its buffer. The pipe still
		// has to be drained, or yt-dlp blocks writing to it and never exits.
		_, _ = io.Copy(io.Discard, stdout)
	}()

	// Standard output has to be read to its end before Wait: Wait closes the
	// pipe once the process has exited, and lines a quickly exiting process
	// wrote last - the size refusal among them - would otherwise be lost. On
	// cancellation the process group is ended independently of Wait, so the
	// pipe still reaches its end.
	wg.Wait()
	waitErr := cmd.Wait()

	if waitErr != nil {
		if ctxErr := ctx.Err(); ctxErr != nil {
			return "", apperr.Wrap(apperr.CodeJobCancelled, "The download was cancelled.", ctxErr)
		}
		if procCtx.Err() != nil {
			client.count("download", "process_timeout")
			return "", apperr.Wrap(apperr.CodeTransferBudgetExceeded,
				"The download did not finish within its time limit and was stopped.", ErrProcessTimeout)
		}
		classified := classifyDownloadError(stderr.String(), waitErr)
		client.countError("download", classified)
		return "", classified
	}

	// A successful exit is only a success when it produced the stream. A
	// refusal by the size limit exits successfully but writes nothing.
	if refusedOversize {
		client.count("download", "refused_max_filesize")
		return "", apperr.Wrap(apperr.CodeTransferBudgetExceeded,
			"The stream is larger than the transfer size limit and was not downloaded.", ErrMaxFilesize)
	}
	path, err := singleFileIn(req.Dir)
	if err != nil {
		return "", err
	}
	return path, nil
}

func classifyDownloadError(fullStderr string, cause error) error {
	classified := ClassifyError(fullStderr, cause)
	// If ClassifyError mapped to generic ProviderUnavailable without specific network failure indicators,
	// preserve CodeDownloadFailed for generic download failures. Like
	// ClassifyError it reads standard error without warnings.
	if apperr.CodeOf(classified) == apperr.CodeProviderUnavailable {
		stderr := withoutWarnings(fullStderr)
		lower := strings.ToLower(stderr)
		if !strings.Contains(lower, "timed out") &&
			!strings.Contains(lower, "connection reset") &&
			!strings.Contains(lower, "temporary failure in name resolution") &&
			!strings.Contains(lower, "network is unreachable") &&
			!strings.Contains(lower, "connection refused") {
			return apperr.Wrapf(apperr.CodeDownloadFailed, cause, "yt-dlp failed: %s", statementLine(stderr))
		}
	}
	return classified
}

// downloadArgs are the flags a download adds to the shared base arguments.
// They are built here rather than inline so that a test can check the exact
// vector the backend passes to yt-dlp.
func downloadArgs(selector string, retries int, dir string, rateLimit string, maxFilesize int64) []string {
	args := []string{
		"--no-playlist",
		"--no-simulate",
		"--no-mtime",
		"--newline",
		"--progress",
		"--progress-template", progressTemplate,
		"--retries", strconv.Itoa(retries),
		"--fragment-retries", strconv.Itoa(retries),
		"-f", selector,
		"-o", filepath.Join(dir, "source.%(ext)s"),
	}
	if trimmed := strings.TrimSpace(rateLimit); trimmed != "" {
		args = append(args, "--limit-rate", trimmed)
	}
	if maxFilesize > 0 {
		args = append(args, "--max-filesize", strconv.FormatInt(maxFilesize, 10))
	}
	return args
}

// command builds the exec.Cmd. Arguments are passed individually; no shell is
// involved at any point, so provider supplied text can never be interpreted as
// a command.
func (c *Client) command(ctx context.Context, args ...string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, c.binary, args...)
	// yt-dlp may spawn ffmpeg. Keeping the complete process tree in its own
	// group lets cancellation terminate every child instead of orphaning it.
	configureProcessGroup(cmd)
	cmd.WaitDelay = 10 * time.Second
	return cmd
}

// run executes yt-dlp and returns its standard output. op names the counter
// the process start is reported under; an empty op is not counted.
func (c *Client) run(ctx context.Context, op string, args ...string) ([]byte, error) {
	if c.pacer != nil && op != "" {
		if err := c.pacer.Wait(ctx); err != nil {
			return nil, err
		}
	}
	releaseExecution, err := c.acquireExecution(ctx)
	if err != nil {
		c.count(op, "gate_refused")
		return nil, err
	}
	defer releaseExecution()

	cmd := c.command(ctx, args...)
	var stdout, stderr bytes.Buffer
	cmd.Stdout = &stdout
	cmd.Stderr = &stderr

	if err := cmd.Start(); err != nil {
		return nil, startError(c.binary, err)
	}
	c.count(op, "process")
	if err := cmd.Wait(); err != nil {
		if ctxErr := ctx.Err(); ctxErr != nil {
			return nil, apperr.Wrap(apperr.CodeProviderUnavailable, "The yt-dlp query timed out.", ctxErr)
		}
		classified := classifyError(stderr.String(), err)
		c.countError(op, classified)
		return nil, classified
	}
	return stdout.Bytes(), nil
}

func (c *Client) acquireExecution(ctx context.Context) (func(), error) {
	if c.executionGate == nil {
		return func() {}, nil
	}
	return c.executionGate.Acquire(ctx)
}

func startError(binary string, err error) error {
	if errors.Is(err, exec.ErrNotFound) || errors.Is(err, os.ErrNotExist) {
		return apperr.Wrapf(apperr.CodeToolUnavailable, err,
			"yt-dlp was not found at %q. Install it or set the yt-dlp path in the configuration.", binary)
	}
	return apperr.Wrap(apperr.CodeToolUnavailable, "yt-dlp could not be started.", err)
}

// ClassifyError maps yt-dlp's stderr onto an application error code following
// the refined error taxonomy: candidate-specific, session-specific, or provider-systemic.
//
// Every rule reads standard error without yt-dlp's warnings - exactly the text
// the client saw while it passed --no-warnings (see withoutWarnings) - so a
// routine warning of a logged-in session cannot turn an unrelated failure into
// a provider pause or a session failure. Only the extraction rule reads the
// warnings, because yt-dlp states a failed challenge as a warning only.
func ClassifyError(fullStderr string, cause error) error {
	stderr := withoutWarnings(fullStderr)
	lower := strings.ToLower(stderr)
	message := statementLine(stderr)
	switch {
	// 1. Session throttle vs provider rate limit
	case strings.Contains(lower, "session has been rate-limited") ||
		strings.Contains(lower, "session rate-limited") ||
		strings.Contains(lower, "session rate limited"):
		return apperr.Wrapf(apperr.CodeSessionRateLimited, cause,
			"The media session was rate limited: %s", message)

	case strings.Contains(lower, "http error 429") ||
		strings.Contains(lower, "too many requests") ||
		strings.Contains(lower, "rate-limit") ||
		strings.Contains(lower, "rate limit") ||
		strings.Contains(lower, "rate_limit") ||
		strings.Contains(lower, "rate-limited") ||
		strings.Contains(lower, "rate limited") ||
		strings.Contains(lower, "try again later") ||
		strings.Contains(lower, "exceeding the rate limit"):
		return apperr.Wrapf(apperr.CodeProviderRateLimited, cause,
			"The media provider rate limited the request: %s", message)

	// 2. Authentication and bot challenges (session-specific)
	case containsAny(lower, botChallengePhrases):
		return apperr.Wrapf(apperr.CodeSessionBotChallenge, cause,
			"The media session encountered a bot challenge: %s", message)

	// An age restriction of the requested item: the platform refuses this one
	// item to this session context and nothing else. It is skipped like an
	// unavailable item - never unlocked - and neither pauses the family nor
	// touches the session's health. Rate-limit and bot signals are matched
	// above and keep precedence; a sign-in prompt does not, because naming an
	// age gate is how the platform words that gate.
	case isContentAgeRestriction(stderr):
		return apperr.Wrap(apperr.CodeMediaAgeRestricted, ageRestrictedMessage, fmt.Errorf("%w: %w", ErrAgeRestricted, cause))

	// A paid-tier gate on the requested item: the platform refuses this one
	// item to any non-subscriber session, never the provider or the session
	// itself. It is skipped like an unavailable item - it does not pause the
	// family and does not touch the session's health.
	case isPremiumRequired(stderr):
		return apperr.Wrap(apperr.CodeMediaPremiumRequired, premiumRequiredMessage, fmt.Errorf("%w: %w", ErrPremiumRequired, cause))

	case strings.Contains(lower, "sign in to confirm") ||
		strings.Contains(lower, "login required") ||
		strings.Contains(lower, "cookies are expired") ||
		strings.Contains(lower, "cookie has expired") ||
		strings.Contains(lower, "invalid cookies"):
		return apperr.Wrapf(apperr.CodeSessionAuthFailed, cause,
			"The media session requires authentication: %s", message)

	// 3. Transient network failures
	case containsAny(lower, transientNetworkPhrases):
		return apperr.Wrapf(apperr.CodeProviderUnavailable, cause,
			"Network error contacting media provider: %s", message)

	// 4. The tool could not get at the formats at all: yt-dlp says so itself
	// (challenge solving failed, only images left). Every other video meets
	// the same failure, so it must not be charged to the item.
	case isExtractionBroken(fullStderr):
		return apperr.Wrap(apperr.CodeToolExtractionBroken,
			"yt-dlp could not get any audio format: "+extractionBrokenReason(fullStderr)+" ("+message+")",
			fmt.Errorf("%w: %w", ErrNoUsableFormat, cause))

	// 5. Candidate-specific no usable format. Without one of the statements
	// above this reads the same for a single video without audio and for a
	// tool that cannot solve the player challenges while warnings are
	// missing; the queue's circuit breaker tells the two apart over several
	// items (see jobs.extractionBreaker).
	case isNoUsableFormat(lower):
		return apperr.Wrapf(apperr.CodeTrackNotFound, fmt.Errorf("%w: %w", ErrNoUsableFormat, cause),
			"No usable audio format for candidate: %s", message)

	// 6. Candidate-specific permanent unavailable errors. DRM protection is a
	// property of the single item, not a platform outage: it must not stop the
	// fallback to the next candidate or put the whole provider family on hold.
	case strings.Contains(lower, "drm protected"):
		return apperr.Wrapf(apperr.CodeTrackNotFound, cause, "The media item is DRM protected: %s", message)

	// "This video is unavailable" names one video, like "Video unavailable"
	// below, but that rule never matched its wording. Unlike the age
	// restriction it is answered after the sign-in rule and still yields to
	// every ambiguity hint, so a credential prompt next to it keeps its
	// session-scoped classification.
	case isItemUnavailable(stderr):
		return apperr.Wrap(apperr.CodeMediaUnavailable, itemUnavailableMessage, fmt.Errorf("%w: %w", ErrItemUnavailable, cause))

	case strings.Contains(lower, "video unavailable") ||
		strings.Contains(lower, "is not available") ||
		strings.Contains(lower, "private video") ||
		strings.Contains(lower, "removed by the uploader") ||
		strings.Contains(lower, "this video has been removed") ||
		strings.Contains(lower, "account associated with this video has been terminated"):
		return apperr.Wrap(apperr.CodeMediaUnavailable, itemUnavailableMessage, fmt.Errorf("%w: %w", ErrItemUnavailable, cause))

	// 7. Unsupported URL
	case strings.Contains(lower, "unsupported url"):
		return apperr.Wrapf(apperr.CodeInvalidRequest, cause, "The URL is not supported: %s", message)

	default:
		return apperr.Wrapf(apperr.CodeProviderUnavailable, cause, "yt-dlp failed: %s", message)
	}
}

func classifyError(stderr string, cause error) error {
	return ClassifyError(stderr, cause)
}

// ErrAgeRestricted marks a candidate failure caused by an age restriction of
// the requested item. It carries no provider output, so it is safe to count
// and to log.
var ErrAgeRestricted = errors.New("age-restricted media item")

// ageRestrictedMessage replaces the provider's own wording: the category and
// the media id the caller logs next to it are all a diagnosis needs.
const ageRestrictedMessage = "The media item is age-restricted and not accessible to this session context; it is skipped."

// botChallengePhrases name a challenge the platform puts in front of the
// session itself. They are matched before the age rule and keep precedence.
var botChallengePhrases = []string{
	"not a bot",
	"bot verification",
	"bot challenge",
}

// transientNetworkPhrases name a failure of the connection to the provider
// rather than anything about the item.
var transientNetworkPhrases = []string{
	"timed out",
	"connection reset",
	"temporary failure in name resolution",
	"network is unreachable",
	"connection refused",
}

// ageRestrictionVetoPhrases keep a statement out of the age rule when it also
// carries evidence that the failure is not about the item at all. The age rule
// is answered before the network case, so without this a transient outage
// alongside an age gate would be recorded as a permanent, non-retryable
// candidate failure and cached as one. "captcha" is vetoed here because it has
// no wording of its own among the bot phrases, so nothing else would catch it.
//
// Credential wording is deliberately absent: naming an age gate decides the
// item even when the platform words that gate as a sign-in prompt.
var ageRestrictionVetoPhrases = append(append(append([]string(nil),
	transientNetworkPhrases...), botChallengePhrases...), "captcha")

// definiteAgeRestrictionPhrases name an age gate outright. They are
// dispositive: a sign-in, cookie or account hint alongside them is the gate's
// own wording, not evidence that the session is no longer accepted, so
// answering with SESSION_AUTH_FAILED there would cool down and eventually
// unhealth a session that is working. Rate-limit and bot signals are still
// matched before this and keep precedence.
var definiteAgeRestrictionPhrases = []string{
	"confirm your age",
	"age-restricted", // "Sorry, this content is age-restricted"
	"age restriction",
}

// ageRestrictionAmbiguityHints turn an age statement into an ambiguous one: a
// request to sign in, a credential or account hint, or a bot check can mean
// the session itself is not accepted, and such messages keep their previous
// classification.
var ageRestrictionAmbiguityHints = []string{
	"sign in", "sign-in", "log in", "login", "cookie", "authenticat", "account", "not a bot", "captcha",
}

// isContentAgeRestriction reports an age restriction of the requested item.
// Only yt-dlp's ERROR lines are considered; warnings about the extraction do
// not describe the item.
//
// A phrase that names the age gate outright decides on its own. The weaker
// "verify your age … old enough" wording only decides when nothing in the
// same statement points at the session instead.
//
// Either way the whole output is checked for systemic evidence first, over the
// same text the network and bot cases read, so that answering the age rule
// early can never mask an outage or a challenge.
func isContentAgeRestriction(stderr string) bool {
	if containsAny(strings.ToLower(stderr), ageRestrictionVetoPhrases) {
		return false
	}
	line := strings.ToLower(errorLines(stderr))
	if line == "" {
		return false
	}
	for _, phrase := range definiteAgeRestrictionPhrases {
		if strings.Contains(line, phrase) {
			return true
		}
	}
	restricted := strings.Contains(line, "verify your age") && strings.Contains(line, "old enough")
	return restricted && !hasAmbiguityHint(line, ageRestrictionAmbiguityHints)
}

// ErrPremiumRequired marks a candidate failure caused by an item that the
// platform restricts to paying subscribers. It carries no provider output.
var ErrPremiumRequired = errors.New("premium-only media item")

const premiumRequiredMessage = "The media item requires a paid subscription and is not accessible to this session context; it is skipped."

// isPremiumRequired reports YouTube's statement that an item is restricted to
// Premium/Music Premium subscribers, and nothing else that merely contains
// the word "premium".
func isPremiumRequired(stderr string) bool {
	line := strings.ToLower(errorLines(stderr))
	return strings.Contains(line, "available to music premium members") ||
		strings.Contains(line, "available to youtube premium members") ||
		strings.Contains(line, "only available to premium")
}

// ErrItemUnavailable marks a candidate failure caused by a single video the
// platform reports as unavailable. Like ErrAgeRestricted it carries no
// provider output.
var ErrItemUnavailable = errors.New("unavailable media item")

const itemUnavailableMessage = "The media item is unavailable; it is skipped."

// itemUnavailableAmbiguityHints extend the age-restriction hints by wording
// that points at a temporary or platform-wide condition.
var itemUnavailableAmbiguityHints = append(append([]string(nil), ageRestrictionAmbiguityHints...),
	"try again", "temporar", "later", "rate-limit", "rate limit", "service unavailable")

// isItemUnavailable reports YouTube's "This video is unavailable" statement
// about the requested video, and nothing else that merely contains the word
// "unavailable".
func isItemUnavailable(stderr string) bool {
	line := strings.ToLower(errorLines(stderr))
	return strings.Contains(line, "this video is unavailable") && !hasAmbiguityHint(line, itemUnavailableAmbiguityHints)
}

func hasAmbiguityHint(line string, hints []string) bool {
	return containsAny(line, hints)
}

// containsAny reports whether line contains any of phrases. Both must already
// be lower case.
func containsAny(line string, phrases []string) bool {
	for _, phrase := range phrases {
		if strings.Contains(line, phrase) {
			return true
		}
	}
	return false
}

// errorLinePrefix is yt-dlp's "ERROR: [extractor] id: " lead-in. The id is
// arbitrary text and must not be read as part of the statement.
var errorLinePrefix = regexp.MustCompile(`^ERROR:\s*(\[[^\]]*\]\s*[^\s:]*:\s*)?`)

// errorLines returns the statements of yt-dlp's ERROR lines, joined.
func errorLines(stderr string) string {
	var out []string
	for _, line := range strings.Split(stderr, "\n") {
		if trimmed := strings.TrimSpace(line); strings.HasPrefix(trimmed, "ERROR:") {
			out = append(out, errorLinePrefix.ReplaceAllString(trimmed, ""))
		}
	}
	return strings.Join(out, "\n")
}

// warningPrefixes start the lines yt-dlp prints only without --no-warnings:
// report_warning ("WARNING:") and deprecated_feature ("Deprecated Feature:"),
// both of which --no-warnings silences.
var warningPrefixes = []string{"WARNING:", "Deprecated Feature:"}

// statementPrefixes start a line that is a statement of its own rather than
// the continuation of a warning: an error, a further warning, or one of
// yt-dlp's "[extractor] …" progress lines.
var statementPrefixes = []string{"ERROR:", "WARNING:", "Deprecated Feature:", "["}

func hasAnyPrefix(line string, prefixes []string) bool {
	for _, p := range prefixes {
		if strings.HasPrefix(line, p) {
			return true
		}
	}
	return false
}

// withoutWarnings returns standard error as yt-dlp prints it with
// --no-warnings: every warning is dropped, every other line kept as it is.
//
// A warning can run over several lines - yt-dlp prints a message that holds a
// line break as it is, and the continuation carries no prefix. --no-warnings
// dropped the whole message, so a line without a prefix that follows a warning
// is dropped with it, up to the next line that starts a statement of its own
// (ERROR:, WARNING:, "[extractor]"). Continuation lines of an ERROR stay, as
// they always did. Blank lines end nothing and are kept out.
func withoutWarnings(stderr string) string {
	if !strings.Contains(stderr, "WARNING:") && !strings.Contains(stderr, "Deprecated Feature:") {
		return stderr
	}
	lines := strings.Split(stderr, "\n")
	kept := lines[:0:0]
	inWarning := false
	for _, line := range lines {
		trimmed := strings.TrimSpace(line)
		switch {
		case hasAnyPrefix(trimmed, warningPrefixes):
			inWarning = true
		case hasAnyPrefix(trimmed, statementPrefixes):
			inWarning = false
			kept = append(kept, line)
		case inWarning || trimmed == "":
		default:
			kept = append(kept, line)
		}
	}
	return strings.Join(kept, "\n")
}

// statementLine is the line of standard error a message quotes: the first
// ERROR line, otherwise the first line that is not a warning, otherwise the
// first line. Warnings reach standard error since the client no longer passes
// --no-warnings; quoting one of them in place of the error would hide what
// actually failed.
func statementLine(stderr string) string {
	var fallback string
	for _, line := range strings.Split(stderr, "\n") {
		trimmed := strings.TrimSpace(line)
		switch {
		case trimmed == "":
		case strings.HasPrefix(trimmed, "ERROR:"):
			return firstLine(trimmed)
		case fallback == "" && !strings.HasPrefix(trimmed, "WARNING:"):
			fallback = trimmed
		}
	}
	if fallback != "" {
		return firstLine(fallback)
	}
	return firstLine(stderr)
}

// ErrNoUsableFormat marks an extraction that ended without any format the
// download could use: yt-dlp's "Requested format is not available". It is
// carried by TRACK_NOT_FOUND (one video without audio, or a tool that failed
// silently) and by TOOL_EXTRACTION_BROKEN (the tool said it failed). Like the
// other markers it carries no provider output.
var ErrNoUsableFormat = errors.New("no usable audio format")

// isNoUsableFormat reports yt-dlp's statement that no format matched. lower
// is standard error in lower case.
func isNoUsableFormat(lower string) bool {
	return strings.Contains(lower, "requested format is not available") ||
		strings.Contains(lower, "no suitable format")
}

// challengeFailurePhrases are yt-dlp's own statements that it could not solve
// the JavaScript challenges of YouTube's player ("n challenge solving failed",
// "Signature solving failed" since the EJS solver, "nsig extraction failed",
// "Signature extraction failed" before it). Without the solution the stream
// URLs cannot be built, so formats are missing for every video alike.
var challengeFailurePhrases = []string{
	"challenge solving failed",
	"signature solving failed",
	"nsig extraction failed",
	"signature extraction failed",
}

// imagesOnlyPhrase is yt-dlp's statement that every format left is an image
// (a storyboard): no audio and no video at all. A real video always has
// streams; when only images are left, the streams were all dropped - by a
// failed challenge or a client that is served SABR only.
const imagesOnlyPhrase = "only images are available"

// isExtractionBroken reports an extraction in which yt-dlp itself says that it
// could not get at the formats. A challenge failure decides on its own when it
// is the error; as a warning (yt-dlp words it as one) it decides together with
// the error that no format was usable, because a warning alone may be followed
// by a working fallback. The SABR notice ("YouTube is forcing SABR streaming
// for this client") is deliberately not enough: it is printed routinely while
// other clients still deliver formats, and when none is left yt-dlp adds the
// "only images" statement.
func isExtractionBroken(stderr string) bool {
	lower := strings.ToLower(stderr)
	errs := strings.ToLower(errorLines(stderr))
	if containsAny(errs, challengeFailurePhrases) {
		return true
	}
	if !isNoUsableFormat(errs) {
		return false
	}
	return containsAny(lower, challengeFailurePhrases) || strings.Contains(lower, imagesOnlyPhrase)
}

// extractionBrokenReason names, without provider output, which statement
// decided isExtractionBroken.
func extractionBrokenReason(stderr string) string {
	if containsAny(strings.ToLower(stderr), challengeFailurePhrases) {
		return "the player's JavaScript challenge was not solved"
	}
	return "only images (storyboards) are available"
}

func firstLine(s string) string {
	s = strings.TrimSpace(s)
	if s == "" {
		return "no error output"
	}
	if idx := strings.IndexByte(s, '\n'); idx >= 0 {
		s = s[:idx]
	}
	const maxLen = 500
	if len(s) > maxLen {
		s = s[:maxLen] + "…"
	}
	return s
}

// decodeInfoLines parses the newline delimited JSON yt-dlp prints.
func decodeInfoLines(raw []byte) ([]Info, error) {
	scanner := bufio.NewScanner(bytes.NewReader(raw))
	scanner.Buffer(make([]byte, 0, 256*1024), 32*1024*1024)

	out := make([]Info, 0, 8)
	for scanner.Scan() {
		line := bytes.TrimSpace(scanner.Bytes())
		if len(line) == 0 || line[0] != '{' {
			continue
		}
		var info Info
		if err := json.Unmarshal(line, &info); err != nil {
			return nil, apperr.Wrap(apperr.CodeProviderUnavailable, "The yt-dlp output could not be decoded.", err)
		}
		out = append(out, info)
	}
	if err := scanner.Err(); err != nil {
		return nil, apperr.Wrap(apperr.CodeProviderUnavailable, "The yt-dlp output could not be read.", err)
	}
	return out, nil
}

// parseProgress decodes one progress line.
func parseProgress(line string) (Progress, bool) {
	fields := strings.Split(strings.TrimSpace(line), "|")
	if len(fields) < 5 {
		return Progress{}, false
	}
	p := Progress{
		DownloadedBytes: parseInt(fields[0]),
		TotalBytes:      parseInt(fields[1]),
		SpeedBytesPerS:  parseFloat(fields[3]),
		ETASeconds:      int(parseInt(fields[4])),
	}
	if p.TotalBytes <= 0 {
		p.TotalBytes = parseInt(fields[2])
	}
	if p.TotalBytes > 0 {
		p.Percent = float64(p.DownloadedBytes) / float64(p.TotalBytes) * 100
		if p.Percent > 100 {
			p.Percent = 100
		}
	}
	return p, true
}

func parseInt(s string) int64 {
	s = strings.TrimSpace(s)
	if s == "" || s == "NA" || s == "None" {
		return 0
	}
	if v, err := strconv.ParseInt(s, 10, 64); err == nil {
		return v
	}
	if f, err := strconv.ParseFloat(s, 64); err == nil {
		return int64(f)
	}
	return 0
}

func parseFloat(s string) float64 {
	s = strings.TrimSpace(s)
	if s == "" || s == "NA" || s == "None" {
		return 0
	}
	v, err := strconv.ParseFloat(s, 64)
	if err != nil {
		return 0
	}
	return v
}

// singleFileIn returns the one regular media output file inside dir.
func singleFileIn(dir string) (string, error) {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return "", apperr.Wrap(apperr.CodeDownloadFailed, "The download directory could not be read.", err)
	}
	var found []string
	for _, entry := range entries {
		if entry.IsDir() {
			continue
		}
		name := entry.Name()
		if strings.HasPrefix(name, ".") || strings.HasSuffix(name, ".part") || strings.HasSuffix(name, ".ytdl") ||
			name == "meta.json" || strings.HasPrefix(name, "cover.") {
			continue
		}
		found = append(found, filepath.Join(dir, name))
	}
	switch len(found) {
	case 0:
		return "", apperr.New(apperr.CodeDownloadFailed, "yt-dlp produced no output file.")
	case 1:
		return found[0], nil
	default:
		// If multiple files, prefer source.* or audio file
		for _, f := range found {
			base := filepath.Base(f)
			if strings.HasPrefix(base, "source.") {
				return f, nil
			}
		}
		return found[0], nil
	}
}
