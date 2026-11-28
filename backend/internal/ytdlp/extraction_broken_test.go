package ytdlp

import (
	"errors"
	"strings"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
)

// Standard error as yt-dlp prints it when it cannot solve YouTube's player
// challenges. The ERROR line is the one from the 2026-11-27 logs; it is all
// that reached the classifier while the client passed --no-warnings.
const (
	stderrRequestedFormat = "ERROR: [youtube] 0aBcDeFgHiJ: Requested format is not available. Use --list-formats for a list of available formats"

	warnNChallenge = "WARNING: [youtube] 0aBcDeFgHiJ: n challenge solving failed: Some formats may be missing. " +
		"Ensure you have a supported JavaScript runtime and challenge solver script distribution installed. " +
		"Review any warnings presented before this message. For more details, refer to  https://github.com/yt-dlp/yt-dlp/wiki/EJS"
	warnSignature = "WARNING: [youtube] 0aBcDeFgHiJ: Signature solving failed: Some formats may be missing. " +
		"Ensure you have a supported JavaScript runtime and challenge solver script distribution installed."
	warnImagesOnly = "WARNING: Only images are available for download. use --list-formats to see them"
	warnSABR       = "WARNING: [youtube] 0aBcDeFgHiJ: Some web client https formats have been skipped as they are missing a url. " +
		"YouTube is forcing SABR streaming for this client. See  https://github.com/yt-dlp/yt-dlp/issues/12482  for more details"
)

func TestExtractionBrokenClassification(t *testing.T) {
	cause := errors.New("exit status 1")
	cases := []struct {
		name   string
		stderr string
		want   apperr.Code
	}{
		// The production sample: nothing but the error. One video without
		// audio reads exactly like this, so it stays a missing track; the
		// queue's circuit breaker decides over several items.
		{"plain requested format (2026-11-27 log)", stderrRequestedFormat, apperr.CodeTrackNotFound},
		{"no suitable format", "ERROR: [youtube] x: no suitable format", apperr.CodeTrackNotFound},

		{"n challenge warning", warnNChallenge + "\n" + stderrRequestedFormat, apperr.CodeToolExtractionBroken},
		{"signature warning", warnSignature + "\n" + stderrRequestedFormat, apperr.CodeToolExtractionBroken},
		{"only images", warnNChallenge + "\n" + warnImagesOnly + "\n" + stderrRequestedFormat, apperr.CodeToolExtractionBroken},
		{"only images alone", warnImagesOnly + "\n" + stderrRequestedFormat, apperr.CodeToolExtractionBroken},
		{"legacy nsig error line", "ERROR: [youtube] x: nsig extraction failed: You may experience throttling for some formats", apperr.CodeToolExtractionBroken},

		// The SABR notice is printed routinely while other clients still
		// deliver; on its own it does not decide.
		{"SABR notice only", warnSABR + "\n" + stderrRequestedFormat, apperr.CodeTrackNotFound},

		// A challenge warning next to a different error is about that error.
		{"challenge warning, video unavailable", warnNChallenge + "\nERROR: [youtube] x: Video unavailable", apperr.CodeMediaUnavailable},
		{"challenge warning, bot check", warnNChallenge + "\nERROR: [youtube] x: Sign in to confirm you're not a bot", apperr.CodeSessionBotChallenge},
		{"challenge warning, rate limit", warnNChallenge + "\nERROR: [youtube] x: HTTP Error 429: Too Many Requests", apperr.CodeProviderRateLimited},
		// A challenge warning without any error is no failure of its own.
		{"challenge warning only", warnNChallenge, apperr.CodeProviderUnavailable},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			err := ClassifyError(tc.stderr, cause)
			if got := apperr.CodeOf(err); got != tc.want {
				t.Fatalf("code = %s, want %s (%v)", got, tc.want, err)
			}
		})
	}
}

func TestExtractionBrokenIsSystemicAndMarked(t *testing.T) {
	err := ClassifyError(warnNChallenge+"\n"+stderrRequestedFormat, errors.New("exit status 1"))
	if !errors.Is(err, ErrNoUsableFormat) {
		t.Fatalf("not marked as no usable format: %v", err)
	}
	if apperr.ScopeOf(err) != apperr.ScopeInfrastructure || apperr.AllowsCandidateFallback(err) {
		t.Fatalf("scope = %s, want infrastructure without candidate fallback", apperr.ScopeOf(err))
	}
	if apperr.Retryable(err) || apperr.StopsCandidateFanout(err) {
		t.Fatalf("retryable=%v stops fanout=%v: the queue, not the attempt budget or the session, answers it",
			apperr.Retryable(err), apperr.StopsCandidateFanout(err))
	}
	msg := apperr.MessageOf(err)
	if !strings.Contains(msg, "challenge was not solved") || !strings.Contains(msg, "Requested format is not available") {
		t.Fatalf("message = %q", msg)
	}
	if strings.Contains(msg, "WARNING") {
		t.Fatalf("message quotes a warning instead of the error: %q", msg)
	}
}

func TestNoUsableFormatQuotesTheErrorLine(t *testing.T) {
	err := ClassifyError(warnSABR+"\n"+stderrRequestedFormat, errors.New("exit status 1"))
	if !errors.Is(err, ErrNoUsableFormat) {
		t.Fatalf("not marked: %v", err)
	}
	want := "No usable audio format for candidate: " + stderrRequestedFormat
	if got := apperr.MessageOf(err); got != want {
		t.Fatalf("message = %q, want %q", got, want)
	}
	// The download path keeps the same classification.
	if code := apperr.CodeOf(classifyDownloadError(warnSABR+"\n"+stderrRequestedFormat, errors.New("exit status 1"))); code != apperr.CodeTrackNotFound {
		t.Fatalf("download code = %s", code)
	}
}

func TestStatementLine(t *testing.T) {
	cases := map[string]string{
		warnSABR + "\n" + stderrRequestedFormat:   stderrRequestedFormat,
		"WARNING: a\nsomething plain\nWARNING: b": "something plain",
		"WARNING: only a warning":                 "WARNING: only a warning",
		"":                                        "no error output",
	}
	for in, want := range cases {
		if got := statementLine(in); got != want {
			t.Errorf("statementLine(%q) = %q, want %q", in, got, want)
		}
	}
}

// A "no usable format" answer is never reused: after a pause the probe and
// the waiting tracks must ask yt-dlp again, not read the broken tool's answer.
func TestNoUsableFormatIsNeverCached(t *testing.T) {
	q := &queryCache{opts: QueryCacheOptions{NegativeTTL: time.Minute}}
	for _, stderr := range []string{stderrRequestedFormat, warnNChallenge + "\n" + stderrRequestedFormat} {
		err := ClassifyError(stderr, errors.New("exit status 1"))
		if ttl := q.ttlFor(queryExtract, nil, err); ttl != 0 {
			t.Fatalf("%s: cached for %s", apperr.CodeOf(err), ttl)
		}
	}
	// Other item failures keep their bounded reuse.
	if ttl := q.ttlFor(queryExtract, nil, ClassifyError("ERROR: [youtube] x: Video unavailable", errors.New("exit status 1"))); ttl != time.Minute {
		t.Fatalf("unavailable ttl = %s", ttl)
	}
}

// A phrase that only a warning carries never decides: the failure is
// classified by the text --no-warnings used to leave. A logged-in session
// prints routine warnings; none of them may turn a missing video into a
// provider pause or a session failure.
func TestWarningsDoNotReachThePreExistingRules(t *testing.T) {
	const videoUnavailable = "ERROR: [youtube] 0aBcDeFgHiJ: Video unavailable"
	cause := errors.New("exit status 1")
	for _, warning := range []string{
		"WARNING: [youtube] 0aBcDeFgHiJ: HTTP Error 429: Too Many Requests. Retrying (1/3)...",
		"WARNING: [youtube] 0aBcDeFgHiJ: The current session has been rate-limited by YouTube for up to an hour",
		"WARNING: [youtube] 0aBcDeFgHiJ: Sign in to confirm you're not a bot. Retrying with another client",
		"WARNING: [youtube] The provided YouTube account cookies are no longer valid. They have likely been rotated in the browser as a security measure. Your cookies are expired.",
		"WARNING: [youtube] 0aBcDeFgHiJ: Unable to download API page: The read operation timed out; retrying",
		"WARNING: [youtube] 0aBcDeFgHiJ: login required for this client, skipping",
		// A multi-line warning: the continuation carries no prefix.
		"WARNING: [youtube] Unable to fetch the player\ntry again later: connection reset by peer",
		"Deprecated Feature: Support for Python 3.9 has been deprecated. Please update to Python 3.10 or above",
	} {
		for _, classify := range []func(string, error) error{ClassifyError, classifyDownloadError} {
			err := classify(warning+"\n"+videoUnavailable, cause)
			if code := apperr.CodeOf(err); code != apperr.CodeMediaUnavailable {
				t.Errorf("%q: code = %s, want MEDIA_UNAVAILABLE from the ERROR line alone", warning, code)
			}
		}
	}

	// An unknown error next to a network warning stays a plain download
	// failure; the warning does not make it a provider outage.
	err := classifyDownloadError("WARNING: [youtube] x: connection reset by peer; retrying\nERROR: unable to rename file", cause)
	if code := apperr.CodeOf(err); code != apperr.CodeDownloadFailed {
		t.Fatalf("download code = %s, want DOWNLOAD_FAILED", code)
	}

	// The 2026-11-27 sample with yt-dlp's warning still reaches the
	// extraction rule, which alone reads warnings.
	if code := apperr.CodeOf(ClassifyError(challengeSample, cause)); code != apperr.CodeToolExtractionBroken {
		t.Fatalf("incident sample = %s, want TOOL_EXTRACTION_BROKEN", code)
	}
}

// challengeSample is the incident as yt-dlp prints it without --no-warnings.
const challengeSample = warnNChallenge + "\n" + warnSignature + "\n" + warnImagesOnly + "\n" + stderrRequestedFormat

func TestWithoutWarnings(t *testing.T) {
	cases := map[string]string{
		stderrRequestedFormat: stderrRequestedFormat,
		challengeSample:       stderrRequestedFormat,
		// A warning's continuation goes with it; an error's stays.
		"WARNING: a\n  continued\nERROR: b\n  error detail": "ERROR: b\n  error detail",
		// A progress line ends a warning.
		"WARNING: a\n[youtube] x: Downloading webpage\nERROR: b":  "[youtube] x: Downloading webpage\nERROR: b",
		"plain line\nWARNING: a\nDeprecated Feature: c\nERROR: b": "plain line\nERROR: b",
	}
	for in, want := range cases {
		if got := withoutWarnings(in); got != want {
			t.Errorf("withoutWarnings(%q) = %q, want %q", in, got, want)
		}
	}
}

// The client no longer suppresses warnings, so the challenge statement
// reaches the classifier.
func TestBaseArgsKeepWarnings(t *testing.T) {
	for _, arg := range New(Options{Binary: "yt-dlp"}).baseArgs() {
		if arg == "--no-warnings" {
			t.Fatal("--no-warnings hides yt-dlp's challenge failure from the classifier")
		}
	}
}
