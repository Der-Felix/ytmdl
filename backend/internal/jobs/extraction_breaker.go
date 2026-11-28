package jobs

import (
	"context"
	"errors"
	"log/slog"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/logging"
	"ytdm/backend/internal/ytdlp"
)

// The extraction circuit breaker.
//
// A provider pause answers blocks the provider names (a bot challenge, a rate
// limit). On 2026-11-27 the failure was of another kind: the server's yt-dlp
// could not solve YouTube's player challenges, so every video came back with
// "Requested format is not available". Each item failed for good with
// TRACK_NOT_FOUND, and a probe that ended that way handed the probe to the
// next item, so a queue of 61,000 tracks drained one failed item every 20 s.
//
// One video without audio and a tool that cannot get any audio read the same
// per item. They differ across items: in a healthy queue such failures are
// interleaved with downloads, while a broken tool fails every item in a row.
// The breaker therefore counts, per provider family, the distinct items whose
// failure belongs to the "source could not be resolved" class
// (extractionFailure) with no verified download in between:
//
//   - The first breakerThreshold-1 of them are not failed but held as
//     suspects for suspectHold, without spending an attempt.
//   - The breakerThreshold-th trips the breaker: the family is paused with
//     the reason EXTRACTION_FAILING, every item of the streak waits for the
//     pause, and the usual escalation and single probe follow.
//   - TOOL_EXTRACTION_BROKEN - yt-dlp said itself that it could not solve
//     the challenge - trips it at once.
//   - A probe that ends in this class re-pauses (escalating) instead of
//     handing the probe to the next item, and so does any item of the class
//     while a pause is running.
//   - A verified download resets the streak. A suspect that fails the same
//     way again after a download succeeded in between - the tool works, the
//     track has no audio - fails for good as before. So does a suspect whose
//     second failure still leaves the streak short: a queue too small to
//     prove a broken tool must not hold its tracks forever.
//
// MATCH_FAILED with a best score of 0.0 is not in the class: the candidates
// were rejected before any format was asked for.

// breakerThreshold is N, the distinct items in a row that trip the breaker.
// Three keeps a single track without audio, or two such tracks next to each
// other in an album, from pausing a healthy queue, while a broken tool costs
// at most two held items before the pause - at the observed 20 s per item
// about a minute, against the 61,000 failed tracks it cost without.
const breakerThreshold = 3

// suspectHold is how long a suspect waits before its next attempt. It has to
// outlast the N-1 items that decide whether the queue trips: several workers
// resolve one item each in about 20 s, so ten minutes leave a wide margin,
// and a genuinely missing track is still reported failed within minutes.
const suspectHold = 10 * time.Minute

// maxSuspects bounds the remembered suspects. Forgetting them only gives a
// track one more held attempt.
const maxSuspects = 10000

// extractionBreaker is the breaker state of one provider family; it is
// guarded by providerPauses.mu.
type extractionBreaker struct {
	// streak lists the distinct items that failed in a row.
	streak []string
	// successes counts verified downloads; a suspect remembers the count of
	// its hold, so a later download in between is visible.
	successes uint64
	suspects  map[string]uint64
}

func (b *extractionBreaker) succeeded() {
	b.successes++
	b.streak = b.streak[:0]
}

func (b *extractionBreaker) inStreak(itemID string) bool {
	for _, id := range b.streak {
		if id == itemID {
			return true
		}
	}
	return false
}

func (b *extractionBreaker) suspect(itemID string) {
	if len(b.suspects) >= maxSuspects {
		b.suspects = make(map[string]uint64)
	}
	b.suspects[itemID] = b.successes
}

// breakerLocked returns the breaker of family; p.mu is held.
func (p *providerPauses) breakerLocked(family string) *extractionBreaker {
	b := p.breakers[family]
	if b == nil {
		b = &extractionBreaker{suspects: make(map[string]uint64)}
		p.breakers[family] = b
	}
	return b
}

// extractionVerdict is what happens to an item whose failure is in the class.
type extractionVerdict int

const (
	// verdictFail fails the item as before: a track without audio.
	verdictFail extractionVerdict = iota
	// verdictSuspect holds the item for suspectHold without an attempt.
	verdictSuspect
	// verdictPaused holds the item until the family's pause ends.
	verdictPaused
)

// ExtractionFailed records that itemID of family ended with a failure of the
// class and decides what happens to it. For verdictPaused it also returns when
// the pause ends.
func (p *providerPauses) ExtractionFailed(family, itemID string, code apperr.Code) (extractionVerdict, time.Time) {
	family = CanonicalCooldownKey(family)
	now := p.now()

	p.mu.Lock()
	b := p.breakerLocked(family)
	fp := p.families[family]
	phase := p.phaseLocked(fp, now)
	probe := fp != nil && fp.probeItem == itemID

	switch {
	case phase == PausePhasePaused:
		// The same event seen by an item that was in flight when the pause
		// began; it neither escalates nor extends it.
		b.suspect(itemID)
		until := fp.until
		p.mu.Unlock()
		return verdictPaused, until

	case probe:
		// The probe met it again: pause again, do not hand the probe on.
		b.suspect(itemID)
		p.mu.Unlock()
		return verdictPaused, p.Block(family, apperr.CodeExtractionFailing, itemID)

	case phase == PausePhaseProbing:
		// Another item finished while the probe still runs (one that was
		// let through by a fallback): it waits for the probe's verdict.
		b.suspect(itemID)
		p.mu.Unlock()
		return verdictSuspect, time.Time{}
	}

	held, seen := b.suspects[itemID]
	if seen && held != b.successes {
		// A download succeeded since this track was held: the tool works
		// and the track has no audio.
		delete(b.suspects, itemID)
		p.mu.Unlock()
		return verdictFail, time.Time{}
	}
	if !b.inStreak(itemID) {
		b.streak = append(b.streak, itemID)
	}
	streak := len(b.streak)
	trip := streak >= breakerThreshold || code == apperr.CodeToolExtractionBroken
	switch {
	case trip:
		b.suspect(itemID)
		b.streak = b.streak[:0]
		p.mu.Unlock()
		p.log().Warn("extraction failing for consecutive tracks, pausing the provider",
			logging.KeyProvider, family,
			logging.KeyErrorCode, string(code),
			logging.KeyJobItemID, itemID,
			"consecutive_items", streak)
		return verdictPaused, p.Block(family, apperr.CodeExtractionFailing, itemID)
	case seen:
		// Its one free hold is used and the streak is still short.
		delete(b.suspects, itemID)
		p.mu.Unlock()
		return verdictFail, time.Time{}
	default:
		b.suspect(itemID)
		p.mu.Unlock()
		return verdictSuspect, time.Time{}
	}
}

// Forget drops what the breaker remembers about an item that downloaded.
func (p *providerPauses) Forget(family, itemID string) {
	family = CanonicalCooldownKey(family)
	p.mu.Lock()
	if b := p.breakers[family]; b != nil {
		delete(b.suspects, itemID)
	}
	p.mu.Unlock()
}

// extractionFailure reports a failure of the "source could not be resolved"
// class: yt-dlp found no usable audio format (TRACK_NOT_FOUND carrying
// ytdlp.ErrNoUsableFormat), or it said that it could not get at the formats
// at all (TOOL_EXTRACTION_BROKEN).
func extractionFailure(err error) bool {
	switch apperr.CodeOf(err) {
	case apperr.CodeToolExtractionBroken:
		return true
	case apperr.CodeTrackNotFound:
		return errors.Is(err, ytdlp.ErrNoUsableFormat)
	default:
		return false
	}
}

// holdForExtractionFailure asks the breaker what happens to an item whose
// failure is in the class. It reports false when the item is to fail as
// before; otherwise it has put the item back to waiting without spending an
// attempt.
func (w *worker) holdForExtractionFailure(ctx context.Context, job Job, item Item, err error, logger *slog.Logger) bool {
	m := w.manager
	family := m.mediaFamilyOf(job)
	if family == "" {
		family = CanonicalCooldownKey("youtube")
	}
	code := apperr.CodeOf(err)
	verdict, until := m.providerPauses().ExtractionFailed(family, item.ID, code)

	var (
		delay     time.Duration
		errorCode = code
	)
	switch verdict {
	case verdictFail:
		return false
	case verdictSuspect:
		delay = spreadAfter(suspectHold)
	case verdictPaused:
		delay = until.Sub(m.now())
		if delay < 5*time.Second {
			delay = 5 * time.Second
		}
		// After the pause another item is to probe: this one has just shown
		// the failure, and as the probe again it could only show it again.
		delay = spreadAfter(delay) + time.Minute
		errorCode = apperr.CodeExtractionFailing
	}

	attempts := item.Attempts
	nextRetry := m.now().Add(delay)
	logger.Info("item held: no usable audio format, the extraction may be failing for every track",
		logging.KeyErrorCode, string(code),
		"held_for_pause", verdict == verdictPaused,
		"retry_in_ms", delay.Milliseconds())
	_ = m.updateItem(ctx, item.ID, ItemUpdate{
		Status:       ItemRetryWait,
		Attempts:     &attempts,
		NextRetryAt:  &nextRetry,
		ErrorCode:    string(errorCode),
		ErrorMessage: apperr.MessageOf(err),
	})
	m.publishItem(job, item, ItemRetryWait, 0, err)
	return true
}
