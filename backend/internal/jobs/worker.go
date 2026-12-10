package jobs

import (
	"context"
	"errors"
	"log/slog"
	"math/rand"
	"os"
	"path/filepath"
	"strings"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/downloader"
	"ytdm/backend/internal/logging"
	"ytdm/backend/internal/lyrics"
	"ytdm/backend/internal/matcher"
	"ytdm/backend/internal/metadata"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/orchestrator"
	"ytdm/backend/internal/provider"
	"ytdm/backend/internal/storage"
)

// progressInterval throttles how often a download progress event is published.
// Without it a fast download would produce hundreds of events per second.
const progressInterval = 750 * time.Millisecond

// persistTimeout bounds the catalogue write that follows a finished download.
// It runs detached from the job context, so it needs a limit of its own.
const persistTimeout = 10 * time.Second

// worker processes single job items. One worker instance is shared by all
// goroutines; it holds no mutable state of its own.
type worker struct {
	manager *Manager
}

// process runs one item through its lifecycle and handles retries, waits, and finalization.
func (w *worker) process(ctx context.Context, job Job, item Item) {
	m := w.manager
	logger := m.logger.With(
		logging.KeyJobID, job.ID,
		logging.KeyJobItemID, item.ID,
		logging.KeyTrack, item.Label,
	)

	if err := ctx.Err(); err != nil {
		if m.Stopping() {
			return
		}
		w.finishItem(job, item, ItemCancelled, apperr.New(apperr.CodeJobCancelled, "The job was cancelled."))
		return
	}

	outcome, err := w.attempt(ctx, job, item, logger)
	if err != nil && ctx.Err() != nil {
		// The item's context ended while it was being processed. Why it ended
		// decides the outcome, not the shape of the error the interrupted
		// step happened to return.
		if m.Stopping() {
			// A service shutdown: the item stays in its working state and the
			// next process recovers it. It is neither cancelled nor retried.
			return
		}
		err = interruption(ctx, err)
	}
	m.recordOutcome(outcome, err)
	switch {
	case err == nil:
		w.finishItem(job, item, outcome, nil)
		return

	case apperr.CodeOf(err) == apperr.CodeJobCancelled, errors.Is(err, context.Canceled):
		if m.Stopping() {
			return
		}
		w.finishItem(job, item, ItemCancelled, err)
		return

	case outcome == ItemSkipped, apperr.CodeOf(err) == apperr.CodeAlreadyExists:
		// A skip is final and spends no attempt, whatever its reason.
		w.finishItem(job, item, ItemSkipped, err)
		return

	case apperr.IsStorageWait(err):
		logger.Warn("item waiting for storage", logging.KeyErrorCode, string(apperr.CodeOf(err)), logging.KeyError, err.Error())
		_ = m.updateItem(ctx, item.ID, ItemUpdate{
			Status:       ItemWaitingStorage,
			ErrorCode:    string(apperr.CodeOf(err)),
			ErrorMessage: apperr.MessageOf(err),
		})
		m.publishItem(job, item, ItemWaitingStorage, 0, err)
		return

	case apperr.IsSpaceWait(err):
		logger.Warn("item waiting for space", logging.KeyErrorCode, string(apperr.CodeOf(err)), logging.KeyError, err.Error())
		_ = m.updateItem(ctx, item.ID, ItemUpdate{
			Status:       ItemWaitingSpace,
			ErrorCode:    string(apperr.CodeOf(err)),
			ErrorMessage: apperr.MessageOf(err),
		})
		m.publishItem(job, item, ItemWaitingSpace, 0, err)
		return

	case isProviderBlock(err):
		w.holdForProviderBlock(ctx, job, item, err, logger)
		return

	case apperr.IsSessionWait(err):
		delay, ok := apperr.RetryAfter(err)
		if !ok || delay < 5*time.Second {
			delay = 15 * time.Minute
		}
		// Items that waited for the same cooldown must not all become due at
		// the same instant; a small positive spread keeps them from resuming
		// in lock step without ever retrying before the cooldown ends.
		delay = spreadAfter(delay)
		nextRetry := m.now().Add(delay)
		attempts := item.Attempts
		logger.Warn("item waiting for an eligible media session",
			"retry_in_ms", delay.Milliseconds(),
			logging.KeyErrorCode, string(apperr.CodeOf(err)))
		_ = m.updateItem(ctx, item.ID, ItemUpdate{
			Status:       ItemRetryWait,
			Attempts:     &attempts,
			NextRetryAt:  &nextRetry,
			ErrorCode:    string(apperr.CodeOf(err)),
			ErrorMessage: apperr.MessageOf(err),
		})
		m.publishItem(job, item, ItemRetryWait, 0, err)
		return

	// No usable audio format may be one track's, or every track's because the
	// tool cannot solve the player challenges. The extraction breaker holds
	// the item without an attempt until that is clear, and pauses the family
	// when it is the tool; a track without audio still fails below.
	case extractionFailure(err) && w.holdForExtractionFailure(ctx, job, item, err, logger):
		return

	case apperr.Retryable(err):
		maxAttempts := item.MaxAttempts
		if maxAttempts <= 0 {
			maxAttempts = 5
		}
		newAttempts := item.Attempts + 1
		if newAttempts < maxAttempts {
			backoff := m.retryDelay(job, newAttempts, err)
			nextRetry := m.now().Add(backoff)
			logger.Info("scheduling retry for item",
				"attempt", newAttempts, "max_attempts", maxAttempts,
				"retry_in_ms", backoff.Milliseconds(),
				logging.KeyErrorCode, string(apperr.CodeOf(err)))

			_ = m.updateItem(ctx, item.ID, ItemUpdate{
				Status:       ItemRetryWait,
				Attempts:     &newAttempts,
				NextRetryAt:  &nextRetry,
				ErrorCode:    string(apperr.CodeOf(err)),
				ErrorMessage: apperr.MessageOf(err),
			})
			m.publishItem(job, item, ItemRetryWait, 0, err)
			return
		}

		logger.Error("item exhausted all retry attempts",
			"attempts", newAttempts, "max_attempts", maxAttempts,
			logging.KeyErrorCode, string(apperr.CodeOf(err)))
		w.finishItem(job, item, ItemFailed, err)
		return

	default:
		logger.Error("item failed with permanent error",
			logging.KeyErrorCode, string(apperr.CodeOf(err)),
			logging.KeyError, err.Error())
		w.finishItem(job, item, ItemFailed, err)
		return
	}
}

// retryDelay schedules the next attempt after a retryable failure. It is the
// jittered exponential backoff, but never earlier than a wait the error itself
// names or than a cooldown the item's media provider family is known to be in:
// retrying into an active block only spends an attempt to learn that again.
func (m *Manager) retryDelay(job Job, attempt int, err error) time.Duration {
	delay := calculateBackoff(attempt)
	if hint, ok := apperr.RetryAfter(err); ok && hint > delay {
		delay = spreadAfter(hint)
	}
	if m.cooldown != nil {
		if remaining, cooling := m.cooldown.Remaining(m.mediaProviderOf(job)); cooling && remaining > delay {
			delay = spreadAfter(remaining)
		}
	}
	return delay
}

// sessionRotator is implemented by an orchestrator whose session pool can tell
// whether a session is still usable after one was refused.
type sessionRotator interface {
	HasUsableSession() bool
}

// isProviderBlock reports an error that pauses the item's provider family.
func isProviderBlock(err error) bool {
	pauses, _ := providerBlock(err)
	return pauses
}

// holdForProviderBlock puts an item that met a provider block back to waiting
// and pauses the provider family for every worker. A session-scoped refusal
// does not pause the family while the session pool still holds another usable
// session: the pool has put the refused session into its own cooldown, and the
// item simply tries again on another one.
func (w *worker) holdForProviderBlock(ctx context.Context, job Job, item Item, err error, logger *slog.Logger) {
	m := w.manager
	code := apperr.CodeOf(err)
	_, consumes := providerBlock(err)

	family := m.mediaFamilyOf(job)
	if apperr.ScopeOf(err) == apperr.ScopeSession || family == "" {
		// Sessions exist for the YouTube family only.
		family = CanonicalCooldownKey("youtube")
	}

	var delay time.Duration
	rotator, canRotate := m.getOrchestrator().(sessionRotator)
	if apperr.ScopeOf(err) == apperr.ScopeSession && canRotate && rotator.HasUsableSession() {
		delay = spreadAfter(sessionRotationDelay)
		logger.Debug("session refused the item, another session takes over",
			logging.KeyErrorCode, string(code))
	} else {
		until := m.providerPauses().Block(family, code, item.ID)
		delay = until.Sub(m.now())
		if delay < 5*time.Second {
			delay = 5 * time.Second
		}
		delay = spreadAfter(delay)
	}

	attempts := item.Attempts
	if consumes {
		attempts++
		maxAttempts := item.MaxAttempts
		if maxAttempts <= 0 {
			maxAttempts = 5
		}
		if attempts >= maxAttempts {
			logger.Error("item exhausted all retry attempts",
				"attempts", attempts, "max_attempts", maxAttempts,
				logging.KeyErrorCode, string(code))
			w.finishItem(job, item, ItemFailed, err)
			return
		}
	}

	nextRetry := m.now().Add(delay)
	// One line per pause is logged by the pause itself; the items it holds
	// are only traced.
	logger.Debug("item waiting for the provider pause",
		"attempt_consumed", consumes,
		"retry_in_ms", delay.Milliseconds(),
		logging.KeyErrorCode, string(code))
	_ = m.updateItem(ctx, item.ID, ItemUpdate{
		Status:       ItemRetryWait,
		Attempts:     &attempts,
		NextRetryAt:  &nextRetry,
		ErrorCode:    string(code),
		ErrorMessage: apperr.MessageOf(err),
	})
	m.publishItem(job, item, ItemRetryWait, 0, err)
}

// mediaProviderOf names the media provider a job resolves with; a job without
// an explicit choice uses the registry default.
func (m *Manager) mediaProviderOf(job Job) string {
	if name := strings.TrimSpace(job.MediaProvider); name != "" {
		return name
	}
	if m.registry != nil {
		return m.registry.DefaultMediaName()
	}
	return ""
}

// spreadAfter adds up to ten percent, at most thirty seconds, to a wait so
// that items released by the same event do not all become due together.
func spreadAfter(wait time.Duration) time.Duration {
	spread := time.Duration(float64(wait) * 0.1 * rand.Float64())
	if spread > 30*time.Second {
		spread = 30 * time.Second
	}
	return wait + spread
}

// calculateBackoff calculates jittered exponential backoff for attempt count.
func calculateBackoff(attempt int) time.Duration {
	var base time.Duration
	switch attempt {
	case 1:
		base = 5 * time.Second
	case 2:
		base = 15 * time.Second
	case 3:
		base = 45 * time.Second
	case 4:
		base = 2 * time.Minute
	default:
		base = 5 * time.Minute
	}
	// Jitter: +/- 20%
	factor := 0.8 + 0.4*rand.Float64()
	return time.Duration(float64(base) * factor)
}

// errTrackTimeout is the cause of an item context whose track time limit
// passed. It tells the limit apart from a cancelled job and from a shutdown,
// which end the same context for reasons of their own.
var errTrackTimeout = errors.New("track time limit reached")

// interruption turns the error of an attempt whose item context ended into
// the reason the context ended. A passed track time limit is a local,
// retryable timeout; anything else - the job was cancelled - is a
// cancellation, whatever error the interrupted step reported.
func interruption(ctx context.Context, err error) error {
	if errors.Is(context.Cause(ctx), errTrackTimeout) {
		return apperr.Wrap(apperr.CodeTrackTimeout,
			"The track did not finish within its time limit.", errTrackTimeout)
	}
	if apperr.CodeOf(err) == apperr.CodeJobCancelled {
		return err
	}
	return apperr.Wrap(apperr.CodeJobCancelled, "The job was cancelled.", ctx.Err())
}

// attempt runs one processing attempt for an item.
func (w *worker) attempt(ctx context.Context, job Job, item Item, logger *slog.Logger) (ItemStatus, error) {
	m := w.manager
	track := item.Track
	attempts := item.Attempts + 1

	// 0. A copies-only job never reaches staging, a provider or yt-dlp: every
	// item ends in the copy decision below.
	if job.Options.CopiesOnly {
		return w.copyOnly(ctx, job, item, logger)
	}

	// 1. Skip check: a recording already in the library is skipped on a
	// release that holds it and placed as a copy on any further release.
	if job.Options.SkipExisting {
		existing, err := m.findExisting(ctx, track)
		if err != nil {
			logger.Warn("library lookup failed", logging.KeyError, err.Error())
		} else if existing != nil {
			return w.handleExisting(ctx, job, item, existing, logger)
		}
	}

	// A result staged while the library was away only lacks the move into the
	// library. Downloading it again would spend a provider request, a yt-dlp
	// run and the retry budget on audio that is already verified and tagged.
	if status, handled, err := w.finaliseStaged(ctx, job, item, logger); handled {
		return status, err
	}

	// 2. Storage Guard pre-flight check (unless offline staging is allowed)
	if m.library.Guard() != nil && !m.allowOfflineStaging.Load() {
		if err := m.library.Guard().RequireWritable(); err != nil {
			return ItemWaitingStorage, err
		}
	}

	// 3. Staging space check
	if m.staging != nil {
		if err := m.staging.CheckSpace(); err != nil {
			return ItemWaitingSpace, err
		}
	}

	// 4. Staging setup
	var itemDir string
	if m.staging != nil {
		var err error
		itemDir, err = m.staging.EnsureItemDir(item.ID)
		if err != nil {
			return ItemFailed, err
		}
	} else {
		var err error
		itemDir, err = os.MkdirTemp(m.tempDir, "ytdm-item-")
		if err != nil {
			return ItemFailed, err
		}
		defer os.RemoveAll(itemDir)
	}

	// 5. Matching & Provider Resolution with Rate Limit Cooldown
	if err := m.updateItem(ctx, item.ID, ItemUpdate{
		Status:         ItemMatching,
		Attempts:       &attempts,
		ClearNextRetry: true,
	}); err != nil {
		return ItemFailed, err
	}
	m.publishItem(job, item, ItemMatching, 0, nil)

	orch := m.getOrchestrator()
	if orch == nil {
		return ItemFailed, apperr.New(apperr.CodeInternal, "no media orchestrator configured")
	}

	resolveCtx := orchestrator.WithOrigin(ctx, resolutionOrigin(job))
	resolved, err := orch.ResolveMedia(resolveCtx, job.MediaProvider, track, DefaultMaxFallbackCandidates)
	if err != nil {
		if apperr.CodeOf(err) == apperr.CodeProviderRateLimited && m.cooldown != nil {
			m.cooldown.Trigger(job.MediaProvider, 60*time.Second)
		}
		return ItemFailed, err
	}

	result := matcher.Result{
		Candidate: resolved.Candidate,
		Score:     resolved.Score,
	}
	source := resolved.Source
	// Verification must compare the audio to the requested recording, rather
	// than letting a wrongly matched source certify its own runtime.
	if track.DurationMS > 0 {
		source.DurationMS = track.DurationMS
	}

	// 6. Downloading to persistent staging
	if err := m.updateItem(ctx, item.ID, ItemUpdate{
		Status:        ItemDownloading,
		MediaProvider: result.Candidate.Provider,
		MediaID:       result.Candidate.ID,
		MediaURL:      source.URL,
		MatchScore:    result.Score,
	}); err != nil {
		// Resolving retained the session's data plane. The download that
		// would release it never starts, so it is released here; otherwise
		// the session counts as in use until the next restart.
		if releaser, ok := orch.(interface{ ReleaseMedia(sessionID string) }); ok {
			releaser.ReleaseMedia(source.SessionID)
		}
		return ItemFailed, err
	}
	m.publishItem(job, item, ItemDownloading, result.Score, nil)

	stagedAudioDest := filepath.Join(itemDir, storage.TrackFileName(track, ".opus"))

	lastPublish := time.Now()
	download, err := m.downloader.Download(ctx, *source, stagedAudioDest, func(p downloader.Progress) {
		if time.Since(lastPublish) < progressInterval {
			return
		}
		lastPublish = time.Now()
		m.publishProgress(job, item, p.Percent)
	})
	if err != nil {
		orch.RecordDownloadOutcome(ctx, source.SessionID, err)
		if apperr.CodeOf(err) == apperr.CodeProviderRateLimited && m.cooldown != nil {
			m.cooldown.Trigger(result.Candidate.Provider, 60*time.Second)
		}
		if apperr.CodeOf(err) == apperr.CodeMediaVerifyFailed && m.staging != nil {
			_ = m.staging.ResetCorruptedAudio(item.ID)
		}
		return ItemFailed, err
	}
	orch.RecordDownloadOutcome(ctx, source.SessionID, nil)
	// A verified download is the success that ends a provider pause after its
	// probe and resets the pause escalation.
	m.providerPauses().Succeeded(result.Candidate.Provider)
	m.providerPauses().Forget(m.mediaFamilyOf(job), item.ID)

	// 7. Tagging
	if err := m.updateItem(ctx, item.ID, ItemUpdate{Status: ItemTagging}); err != nil {
		return ItemFailed, err
	}
	m.publishItem(job, item, ItemTagging, result.Score, nil)

	artwork := m.fetchArtwork(ctx, track, logger)
	if err := m.tagger.Apply(ctx, download.Path, metadata.TagsFor(track, *source), embedded(artwork, m.embedCover.Load())); err != nil {
		return ItemFailed, err
	}

	// 8. Staging Checksum & Metadata Persistence
	stagedHash, stagedSize, err := storage.ComputeChecksum(download.Path)
	if err != nil {
		return ItemFailed, apperr.Wrap(apperr.CodeInternal, "Failed to compute checksum for staged audio.", err)
	}

	stagingRelPath := filepath.Base(download.Path)
	if m.staging != nil {
		stagingRelPath = m.staging.RelPath(download.Path)
		_ = m.staging.SaveMeta(item.ID, storage.StagingMeta{
			ItemID:       item.ID,
			StagedRel:    stagingRelPath,
			StagedSize:   stagedSize,
			StagedSHA256: stagedHash,
			CreatedAt:    time.Now().UTC(),
			UpdatedAt:    time.Now().UTC(),
		})
	}

	if err := m.updateItem(ctx, item.ID, ItemUpdate{
		StagingRelPath: &stagingRelPath,
		StagedSize:     &stagedSize,
		StagedSHA256:   &stagedHash,
	}); err != nil {
		return ItemFailed, err
	}

	staged := stagedResult{
		track:    track,
		source:   *source,
		download: *download,
		artwork:  artwork,
		sha256:   stagedHash,
		size:     stagedSize,
		score:    result.Score,
	}

	// 9. Storage & Space Pre-Finalization Check
	if m.library.Guard() != nil {
		if err := m.library.Guard().RequireWritable(); err != nil {
			m.keepStaged(ctx, item, staged, logger)
			return ItemWaitingStorage, err
		}
	}

	// 10.-13. Finalization
	status, err := w.commitStaged(ctx, job, item, staged, logger)
	if apperr.IsStorageWait(err) || apperr.IsSpaceWait(err) {
		// The library went away between the check above and the move. The
		// staged file is still complete, so it is kept for the move alone.
		m.keepStaged(ctx, item, staged, logger)
	}
	return status, err
}

// commitStaged moves a verified, tagged staging result into the library and
// writes its catalogue rows. A fresh download and a result staged while the
// library was away both end here, so they share path building, release-folder
// locks, catalogue rows and events.
func (w *worker) commitStaged(ctx context.Context, job Job, item Item, staged stagedResult, logger *slog.Logger) (ItemStatus, error) {
	m := w.manager
	track := staged.track
	release := releaseOf(track)

	// 10. Finalization (with bounded concurrency slot)
	if err := m.updateItem(ctx, item.ID, ItemUpdate{Status: ItemFinalizing}); err != nil {
		return ItemFailed, err
	}
	m.publishItem(job, item, ItemFinalizing, staged.score, nil)

	select {
	case m.finalizerSem <- struct{}{}:
		defer func() { <-m.finalizerSem }()
	case <-ctx.Done():
		return ItemCancelled, ctx.Err()
	}

	// The release folder is held shared from placing the file until its
	// catalogue row is written. The library's naming migration holds it
	// exclusively while it moves files, so it can neither move a file away
	// under a running finalization nor see a file whose row is not written yet.
	unlockRelease := m.library.ShareReleaseDir(storage.ReleaseDirRel(release))
	defer unlockRelease()

	download := staged.download
	file, err := m.placeSafe(ctx, release, track, &download, staged.artwork, staged.source, staged.sha256, staged.size)
	if err != nil {
		return ItemFailed, err
	}

	// 11. Lyrics Attachment (best-effort)
	audioPath := filepath.Join(m.library.Root(), file.Path)
	if staged.lyrics != nil {
		// Looked up while the library was away; the move must not need any
		// provider, so the answer from then is used.
		track = m.applyLyrics(track, *staged.lyrics, audioPath, logger)
	} else {
		track = m.attachLyrics(ctx, track, audioPath, staged.source.ID, logger)
	}

	// 12. Database Transaction Commit (PersistDownload)
	persistCtx, cancelPersist := context.WithTimeout(context.WithoutCancel(ctx), persistTimeout)
	defer cancelPersist()

	stored, err := m.persist(persistCtx, track, release, staged.source, file, m.canonicalArtistID(ctx, job))
	if err != nil {
		m.removeUncatalogued(file.Path, staged.sha256, logger)
		return ItemFailed, err
	}

	// 13. Cleanup local staging ONLY after DB transaction is committed
	if m.staging != nil {
		_ = m.staging.CleanupItem(item.ID)
	}

	if err := m.updateItem(ctx, item.ID, ItemUpdate{
		Status:  ItemCompleted,
		FileID:  stored.File.ID,
		TrackID: stored.TrackID,
	}); err != nil {
		return ItemFailed, err
	}

	logger.Info("track stored and finalized",
		logging.KeyOperation, "store",
		"path", stored.File.Path,
		"codec", stored.File.Codec,
		"bitrate_kbps", stored.File.BitrateKbps,
		"sha256", staged.sha256)

	return ItemCompleted, nil
}

// canonicalArtistID names the artist a job's downloads are filed under: the
// one the job carries, or the one its metadata target resolves to.
func (m *Manager) canonicalArtistID(ctx context.Context, job Job) string {
	id := job.Options.CanonicalArtistID
	if id == "" && job.MetadataProvider != "" && job.TargetID != "" {
		if a, _ := m.catalog.FindArtistBySource(ctx, job.MetadataProvider, job.TargetID); a != nil {
			id = a.ID
		}
	}
	return id
}

// removeUncatalogued takes back a file this attempt placed in the library when
// its catalogue entry could not be written. Left behind, the file would be
// invisible to the catalogue, and the next attempt would store a second copy
// beside it. Nothing is removed unless the catalogue provably has no row for
// the path - neither a file nor a placement - and the file still is the one
// this attempt staged.
func (m *Manager) removeUncatalogued(relPath, stagedSHA256 string, logger *slog.Logger) {
	if relPath == "" || stagedSHA256 == "" {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), persistTimeout)
	defer cancel()

	existing, err := m.files.FindByPath(ctx, relPath)
	if err != nil || existing != nil {
		return
	}
	if m.placements != nil {
		placed, err := m.placements.FindByPath(ctx, relPath)
		if err != nil || placed != nil {
			return
		}
	}
	abs := filepath.Join(m.library.Root(), relPath)
	hash, _, err := storage.ComputeChecksum(abs)
	if err != nil || hash != stagedSHA256 {
		return
	}
	_ = m.library.RemoveLyrics(abs)
	if err := m.library.Remove(abs); err != nil {
		logger.Warn("uncatalogued library file could not be removed",
			"path", relPath, logging.KeyError, err.Error())
		return
	}
	logger.Info("uncatalogued library file removed after a failed catalogue write", "path", relPath)
}

// placeSafe commits the staged file into the library using safe copy-commit,
// idempotent hash validation, and writing artwork.
func (m *Manager) placeSafe(ctx context.Context, release music.Release, track music.Track,
	download *downloader.Result, artwork *metadata.Artwork, source provider.MediaSource,
	expectedSHA256 string, expectedSize int64) (music.File, error) {

	releaseDir, err := m.library.EnsureReleaseDir(release)
	if err != nil {
		return music.File{}, err
	}

	target, err := m.library.TrackPath(release, track, filepath.Ext(download.Path))
	if err != nil {
		return music.File{}, err
	}

	if m.library.Exists(target) {
		owned, err := m.ownsTarget(ctx, track, m.library.RelPath(target))
		if err != nil {
			return music.File{}, err
		}
		if owned {
			if err := m.library.Replace(download.Path, target); err != nil {
				return music.File{}, err
			}
		} else {
			alreadyPlaced, err := m.commitRecording(download.Path, &target, source, expectedSHA256, expectedSize)
			if err != nil {
				return music.File{}, err
			}
			if alreadyPlaced {
				m.logger.Info("idempotently recovered already committed target file",
					"target", m.library.RelPath(target))
			}
		}
	} else {
		alreadyPlaced, err := m.commitRecording(download.Path, &target, source, expectedSHA256, expectedSize)
		if err != nil {
			return music.File{}, err
		}
		if alreadyPlaced {
			m.logger.Info("idempotently recovered already committed target file",
				"target", m.library.RelPath(target))
		}
	}

	if m.writeCoverFile.Load() && artwork != nil {
		m.writeCover(releaseDir, artwork)
	}

	return music.File{
		Path:           m.library.RelPath(target),
		SizeBytes:      expectedSize,
		Codec:          download.Info.Codec,
		Container:      download.Info.Container,
		BitrateKbps:    download.Info.BitrateKbps,
		SampleRate:     download.Info.SampleRate,
		Channels:       download.Info.Channels,
		DurationMS:     download.Info.DurationMS,
		SourceProvider: source.Provider,
		SourceID:       source.ID,
		SourceURL:      source.URL,
	}, nil
}

// commitRecording preserves a different recording at the conventional filename.
// A stable source suffix prevents collisions without adopting or deleting the
// existing file. The alternate path uses the same verified, no-overwrite commit;
// a conflict there still fails rather than generating an unbounded set of copies.
func (m *Manager) commitRecording(staged string, target *string, source provider.MediaSource, checksum string, size int64) (bool, error) {
	recovered, err := m.library.CommitStaged(staged, *target, checksum, size)
	suffix := storage.SourceSuffix(source.Provider, source.ID)
	if apperr.CodeOf(err) != apperr.CodePathConflict || suffix == "" {
		return recovered, err
	}
	alternative := filepath.Join(filepath.Dir(*target), storage.WithSourceSuffix(filepath.Base(*target), suffix))
	recovered, err = m.library.CommitStaged(staged, alternative, checksum, size)
	if err == nil {
		*target = alternative
	}
	return recovered, err
}

// ownsTarget reports whether a library path already belongs to the recording
// that is about to be written there.
func (m *Manager) ownsTarget(ctx context.Context, track music.Track, relPath string) (bool, error) {
	existing, err := m.files.FindByPath(ctx, relPath)
	if err != nil {
		return false, err
	}
	if existing == nil || existing.TrackID == "" {
		return false, nil
	}
	// Retain an incorrectly associated old recording instead of replacing it.
	// A verified correction is published at the stable source-suffixed path.
	if track.DurationMS > 0 && (existing.DurationMS <= 0 || !music.CompatibleDuration(track.DurationMS, existing.DurationMS)) {
		return false, nil
	}
	known, err := m.catalog.FindTrack(ctx, track, m.toleranceMS)
	if err != nil {
		return false, err
	}
	return known != nil && known.ID == existing.TrackID, nil
}

// place is the backwards-compatible entry point for placing downloads in the library.
func (m *Manager) place(ctx context.Context, release music.Release, track music.Track,
	download *downloader.Result, artwork *metadata.Artwork, source provider.MediaSource) (music.File, error) {
	hash, size, err := storage.ComputeChecksum(download.Path)
	if err != nil {
		hash = ""
		size = download.Info.SizeBytes
	}
	return m.placeSafe(ctx, release, track, download, artwork, source, hash, size)
}

// writeCover writes the release cover under the name that matches the image's
// real format. An existing cover is left alone.
func (m *Manager) writeCover(releaseDir string, artwork *metadata.Artwork) {
	existing, err := m.library.Layout().CoverPaths(releaseDir)
	if err != nil {
		m.logger.Warn("cover path could not be built",
			logging.KeyOperation, "artwork", logging.KeyError, err.Error())
		return
	}
	for _, path := range existing {
		if m.library.Exists(path) {
			return
		}
	}
	if _, err := m.library.WriteCover(releaseDir, artwork.Extension(), artwork.Data); err != nil {
		m.logger.Warn("cover file could not be written",
			logging.KeyOperation, "artwork", logging.KeyError, err.Error())
	}
}

// attachLyrics resolves the lyrics of a finished track, writes the sidecar and
// returns the track with the outcome recorded on it.
func (m *Manager) attachLyrics(ctx context.Context, track music.Track,
	audioPath, mediaID string, logger *slog.Logger) music.Track {

	return m.applyLyrics(track, m.lookupLyrics(ctx, track, mediaID, logger), audioPath, logger)
}

// lyricsOutcome is what a lyrics lookup learned. It is kept apart from writing
// the sidecar so that a result staged while the library is away can carry it
// and the later move into the library needs no lookup of its own.
type lyricsOutcome struct {
	// Checked is false when nothing was learned (lookup off or failed); the
	// track then stays as it is.
	Checked bool `json:"checked"`
	// Lyrics is nil for a checked track without lyrics.
	Lyrics    *music.Lyrics `json:"lyrics,omitempty"`
	CheckedAt time.Time     `json:"checked_at"`
}

// lookupLyrics asks the lyrics resolver about a track.
func (m *Manager) lookupLyrics(ctx context.Context, track music.Track, mediaID string, logger *slog.Logger) lyricsOutcome {
	if m.lyrics == nil || !m.lyricsEnabled.Load() {
		return lyricsOutcome{}
	}

	result, err := m.lyrics.Resolve(ctx, track, mediaID)
	switch {
	case err != nil && errors.Is(err, lyrics.ErrNoLyrics):
		return lyricsOutcome{Checked: true, CheckedAt: time.Now().UTC()}

	case err != nil:
		logger.Warn("lyrics could not be looked up",
			logging.KeyOperation, "lyrics",
			logging.KeyErrorCode, string(apperr.CodeOf(err)),
			logging.KeyError, err.Error())
		return lyricsOutcome{}

	case result == nil:
		return lyricsOutcome{}
	}
	return lyricsOutcome{Checked: true, Lyrics: result, CheckedAt: time.Now().UTC()}
}

// applyLyrics writes the sidecar of a lookup outcome next to the placed audio
// and returns the track with the outcome recorded on it.
func (m *Manager) applyLyrics(track music.Track, outcome lyricsOutcome, audioPath string, logger *slog.Logger) music.Track {
	if !outcome.Checked {
		return track
	}
	checkedAt := outcome.CheckedAt
	if checkedAt.IsZero() {
		checkedAt = time.Now().UTC()
	}
	if outcome.Lyrics == nil {
		track.LyricsState = music.LyricsNotFound
		track.LyricsProvider = ""
		track.LyricsCheckedAt = &checkedAt
		return track
	}

	if _, err := m.library.WriteLyrics(audioPath, *outcome.Lyrics); err != nil {
		logger.Warn("lyrics sidecar could not be written",
			logging.KeyOperation, "lyrics", logging.KeyError, err.Error())
		return track
	}

	track.LyricsState = outcome.Lyrics.State()
	track.LyricsProvider = outcome.Lyrics.Provider
	track.LyricsCheckedAt = &checkedAt
	return track
}

// alreadyInLibrary reports whether the recording already exists on disk.
func (m *Manager) alreadyInLibrary(ctx context.Context, track music.Track) (bool, error) {
	existing, err := m.findExisting(ctx, track)
	return existing != nil, err
}

// DefaultMaxFallbackCandidates bounds the number of ranked acceptable candidates
// evaluated during media resolution.
const DefaultMaxFallbackCandidates = 5

// isSystemicResolutionError reports whether an error from media resolution indicates
// a systemic condition (rate limiting, provider outage, network partition, auth challenge)
// that would affect subsequent candidates, meaning candidate fan-out should stop immediately.
func isSystemicResolutionError(err error) bool {
	if err == nil {
		return false
	}
	if errors.Is(err, context.Canceled) || errors.Is(err, context.DeadlineExceeded) {
		return true
	}
	switch apperr.CodeOf(err) {
	case apperr.CodeProviderRateLimited, apperr.CodeProviderUnavailable, apperr.CodeToolUnavailable, apperr.CodeToolExtractionBroken, apperr.CodeJobCancelled,
		apperr.CodeSessionRateLimited, apperr.CodeSessionBotChallenge, apperr.CodeSessionAuthFailed, apperr.CodeSessionUnavailable:
		return true
	default:
		return false
	}
}

// matchCandidates queries the media providers in chain and returns up to maxCandidates
// acceptable candidates, sorted descending by score and deduplicated by candidate ID.
func (m *Manager) matchCandidates(ctx context.Context, job Job, track music.Track, maxCandidates int) ([]matcher.Result, error) {
	if maxCandidates <= 0 {
		maxCandidates = DefaultMaxFallbackCandidates
	}

	providers := m.registry.MediaChain(job.MediaProvider)
	if len(providers) == 0 {
		return nil, apperr.New(apperr.CodeProviderNotFound, "No media provider is configured.")
	}

	var (
		allAcceptable []matcher.Result
		lastErr       error
		haveBest      bool
		bestResult    matcher.Result
	)
	for _, mediaProvider := range providers {
		if err := ctx.Err(); err != nil {
			return nil, apperr.Wrap(apperr.CodeJobCancelled, "The job was cancelled.", err)
		}

		candidates, err := mediaProvider.Search(ctx, track)
		if err != nil {
			if track.SourceID != "" {
				fallbackTrack := track
				fallbackTrack.SourceID = ""
				candidates, err = mediaProvider.Search(ctx, fallbackTrack)
			}
			if err != nil {
				lastErr = err
				continue
			}
		}

		acceptable := m.matcher.Acceptable(track, candidates, maxCandidates)
		if len(acceptable) > 0 {
			allAcceptable = append(allAcceptable, acceptable...)
			continue
		}

		// If direct-ID was probed but failed the match score criteria, retry with generic search
		if track.SourceID != "" && len(candidates) == 1 && candidates[0].ID == track.SourceID {
			fallbackTrack := track
			fallbackTrack.SourceID = ""
			fallbackCandidates, fallbackErr := mediaProvider.Search(ctx, fallbackTrack)
			if fallbackErr == nil && len(fallbackCandidates) > 0 {
				fallbackAcceptable := m.matcher.Acceptable(track, fallbackCandidates, maxCandidates)
				if len(fallbackAcceptable) > 0 {
					allAcceptable = append(allAcceptable, fallbackAcceptable...)
					continue
				}
				ranked := m.matcher.Rank(track, fallbackCandidates)
				if len(ranked) > 0 && (!haveBest || ranked[0].Score > bestResult.Score) {
					bestResult = ranked[0]
					haveBest = true
				}
				continue
			}
		}

		ranked := m.matcher.Rank(track, candidates)
		if len(ranked) > 0 && (!haveBest || ranked[0].Score > bestResult.Score) {
			bestResult = ranked[0]
			haveBest = true
		}
	}

	if len(allAcceptable) > 0 {
		seen := make(map[string]struct{}, len(allAcceptable))
		deduped := make([]matcher.Result, 0, len(allAcceptable))
		for _, res := range allAcceptable {
			id := strings.TrimSpace(res.Candidate.ID)
			if id != "" {
				if _, exists := seen[id]; exists {
					continue
				}
				seen[id] = struct{}{}
			}
			deduped = append(deduped, res)
			if len(deduped) >= maxCandidates {
				break
			}
		}
		return deduped, nil
	}

	if haveBest {
		return nil, apperr.Newf(apperr.CodeMatchFailed,
			"No sufficiently accurate media match found for %q (best score %.1f, required %.1f).",
			track.Label(), bestResult.Score, m.matcher.MinScore())
	}
	if lastErr != nil {
		return nil, lastErr
	}
	return nil, apperr.Newf(apperr.CodeMatchFailed,
		"No media candidates were found for %q.", track.Label())
}

// match asks the media providers for candidates and picks the best one.
func (m *Manager) match(ctx context.Context, job Job, track music.Track) (matcher.Result, error) {
	results, err := m.matchCandidates(ctx, job, track, 1)
	if err != nil {
		return matcher.Result{}, err
	}
	return results[0], nil
}

// fetchArtwork loads the cover of a track.
func (m *Manager) fetchArtwork(ctx context.Context, track music.Track, logger *slog.Logger) *metadata.Artwork {
	if strings.TrimSpace(track.CoverURL) == "" {
		return nil
	}
	artwork, err := m.artwork.Fetch(ctx, track.CoverURL)
	if err != nil {
		logger.Warn("cover could not be fetched",
			logging.KeyOperation, "artwork",
			logging.KeyErrorCode, string(apperr.CodeOf(err)),
			logging.KeyError, err.Error())
		return nil
	}
	return artwork
}

// embedded returns the artwork only when embedding is switched on.
func embedded(artwork *metadata.Artwork, embed bool) *metadata.Artwork {
	if !embed {
		return nil
	}
	return artwork
}

// persist writes the catalogue entries for a finished track.
func (m *Manager) persist(ctx context.Context, track music.Track, release music.Release,
	source provider.MediaSource, file music.File, canonicalArtistID ...string) (music.StoredEntry, error) {

	entry := music.LibraryEntry{Track: track, File: file}

	var canonID string
	if len(canonicalArtistID) > 0 {
		canonID = strings.TrimSpace(canonicalArtistID[0])
	}

	entry.Artist = releaseArtist(release, canonID)
	if release.SourceID != "" {
		entry.Release = &release
	}
	if track.SourceProvider != "" && track.SourceID != "" {
		entry.Sources = append(entry.Sources, music.Source{
			Provider:  track.SourceProvider,
			Kind:      music.SourceMetadata,
			SourceID:  track.SourceID,
			SourceURL: track.SourceURL,
		})
	}
	if source.Provider != "" && source.ID != "" {
		entry.Sources = append(entry.Sources, music.Source{
			Provider:  source.Provider,
			Kind:      music.SourceMedia,
			SourceID:  source.ID,
			SourceURL: source.URL,
		})
	}

	return m.catalog.PersistDownload(ctx, entry, m.toleranceMS)
}

// releaseArtist is the artist a release is filed under, or nil when the
// release carries no provider identity to file it by.
func releaseArtist(release music.Release, canonicalID string) *music.Artist {
	if release.Provider == "" || release.SourceID == "" {
		return nil
	}
	artistName := release.DisplayAlbumArtist()
	if len(release.Artists) > 0 && music.PrimaryArtist(release.Artists) != "" {
		artistName = music.PrimaryArtist(release.Artists)
	}
	return &music.Artist{
		ID:       canonicalID,
		Name:     artistName,
		Provider: release.Provider,
		SourceID: "artist:" + matcher.NormalizeArtist(artistName),
	}
}

// releaseOf reconstructs the release a track belongs to.
func releaseOf(track music.Track) music.Release {
	title := strings.TrimSpace(track.Album)
	releaseType := track.ReleaseType
	if title == "" {
		title = track.DisplayTitle()
		if releaseType == "" {
			releaseType = music.ReleaseSingle
		}
	}
	if releaseType == "" {
		releaseType = music.ReleaseAlbum
	}

	albumArtist := track.DisplayAlbumArtist()
	return music.Release{
		Title:       title,
		Artists:     []string{albumArtist},
		AlbumArtist: albumArtist,
		ReleaseType: releaseType,
		Year:        track.Year,
		TrackCount:  track.TrackTotal,
		CoverURL:    track.CoverURL,
		Provider:    track.SourceProvider,
		SourceID:    track.ReleaseID,
	}
}

// recordOutcome counts the result of one attempt for the throughput summary.
// Names are built from fixed states and error codes only.
func (m *Manager) recordOutcome(outcome ItemStatus, err error) {
	if m.throughput == nil {
		return
	}
	switch {
	case err == nil && outcome == ItemCompleted:
		m.throughput.Inc("items.completed")
	case err == nil:
		m.throughput.Inc("items." + string(outcome))
	case outcome == ItemSkipped, apperr.CodeOf(err) == apperr.CodeAlreadyExists:
		m.throughput.Inc("items.skipped")
	case apperr.IsSessionWait(err):
		m.throughput.Inc("items.session_wait")
	default:
		m.throughput.Inc("items.error." + string(apperr.CodeOf(err)))
	}
}

// finishItem applies the final item status.
func (w *worker) finishItem(job Job, item Item, status ItemStatus, err error) {
	m := w.manager
	ctx := context.Background()

	var errorCode, errorMessage string
	if err != nil {
		errorCode = string(apperr.CodeOf(err))
		errorMessage = apperr.MessageOf(err)
	}

	updateErr := m.updateItem(ctx, item.ID, ItemUpdate{
		Status:         status,
		TrackID:        existingTrackID(err),
		ErrorCode:      errorCode,
		ErrorMessage:   errorMessage,
		ClearNextRetry: true,
	})

	// A final outcome - including a final failure - no longer needs the
	// item's staging. It is removed only once that outcome is stored: if the
	// update failed, the stored state is unclear and the files stay for the
	// next process to judge.
	if updateErr == nil && status.Terminal() && m.staging != nil {
		if cleanupErr := m.staging.RemoveItemDir(item.ID); cleanupErr != nil {
			m.logger.Warn("item staging could not be removed",
				logging.KeyJobItemID, item.ID, logging.KeyError, cleanupErr.Error())
		}
	}
	m.publishItem(job, item, status, 0, err)
}
