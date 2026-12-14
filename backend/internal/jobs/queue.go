package jobs

import (
	"context"
	"log/slog"
	"sort"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/discography"
	"ytdm/backend/internal/logging"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/orchestrator"
	"ytdm/backend/internal/storage"
)

// dispatchInterval is the safety net of the dispatcher. Normal operation is
// driven by the wake signal; the ticker only catches a missed signal.
const dispatchInterval = 5 * time.Second

// fullScanInterval is how often the dispatcher reads the whole queue. In
// between it stops reading as soon as it has enough ready work for the free
// workers, so that a queue of thousands of jobs does not keep a finished
// worker idle while every job is read. The full pass also completes jobs far
// down the queue whose items have all ended and refreshes the queue gauges.
const fullScanInterval = time.Minute

// dispatchBatchSize is how many jobs the dispatcher reads items for in one
// store round trip.
const dispatchBatchSize = 200

// candidateJobsPerFreeWorker is how many jobs with ready work the dispatcher
// collects per free worker before it stops reading the queue. The margin
// covers items the provider pause does not admit.
const candidateJobsPerFreeWorker = 4

// storageMonitorInterval is how often the storage health is probed in the background.
const storageMonitorInterval = 30 * time.Second

// Start brings the queue up: work left behind by a previous process is
// recovered, then the resolver, storage monitor and the dispatcher begin.
func (m *Manager) Start(ctx context.Context) error {
	var err error
	m.startOnce.Do(func() {
		m.ctx, m.stop = context.WithCancel(context.WithoutCancel(ctx))
		err = m.recover(m.ctx)
		if err != nil {
			m.stop()
			return
		}
		// Recovery has put interrupted work back into the queue; no worker
		// runs yet. Only now is the stored state final enough to tell which
		// staging directories are no longer needed.
		m.pruneStaging(m.ctx)

		m.wg.Add(4)
		go func() {
			defer m.wg.Done()
			m.runThroughputReporter(m.ctx)
		}()
		go func() {
			defer m.wg.Done()
			m.runResolver(m.ctx)
		}()
		go func() {
			defer m.wg.Done()
			m.runStorageMonitor(m.ctx)
		}()
		go func() {
			defer m.wg.Done()
			m.runDispatcher(m.ctx)
		}()
	})
	return err
}

// Stop interrupts every running worker and waits for it to finish. Running
// yt-dlp processes are terminated through the job contexts, while persisted
// work is reset for recovery by the next process.
func (m *Manager) Stop() {
	m.stopOnce.Do(func() {
		m.BeginShutdown()
		m.stopping.Store(true)
		if m.stop != nil {
			m.stop()
		}
		m.runs.Range(func(_, value any) bool {
			if run, ok := value.(*jobRun); ok {
				run.cancel()
			}
			return true
		})
		m.wg.Wait()

		// A service shutdown is not a user cancellation. Put interrupted work
		// back into the persistent queue so the next process resumes it, and so
		// that nothing is left recorded as "downloading" while nothing runs.
		resetCtx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		m.resetInterrupted(resetCtx, "shutdown")
	})
}

// resetInterrupted returns every job and item that a process left in an active
// working state to a state the queue can start from again.
func (m *Manager) resetInterrupted(ctx context.Context, phase string) {
	items, err := m.store.ResetInFlightItems(ctx)
	if err != nil {
		m.logger.Error("interrupted items could not be reset",
			"phase", phase, logging.KeyError, err.Error())
	} else if items > 0 {
		m.logger.Info("interrupted items reset", "phase", phase, "items", items)
	}

	jobs, err := m.store.ResetInterruptedJobs(ctx)
	if err != nil {
		m.logger.Error("interrupted jobs could not be reset",
			"phase", phase, logging.KeyError, err.Error())
	} else if jobs > 0 {
		m.logger.Info("interrupted jobs requeued", "phase", phase, "jobs", jobs)
	}
}

// recover picks the work of a previous process back up.
func (m *Manager) recover(ctx context.Context) error {
	m.resetInterrupted(ctx, "startup")

	unfinished, err := m.store.ListUnfinished(ctx)
	if err != nil {
		return err
	}
	for _, job := range unfinished {
		m.registerRun(job.ID)

		hasItems, err := m.store.HasItems(ctx, job.ID)
		if err != nil {
			return err
		}
		if hasItems {
			m.logger.Info("job resumed", logging.KeyJobID, job.ID, "status", string(job.Status))
			continue
		}
		m.queueForResolve(job.ID)
	}
	if len(unfinished) > 0 {
		m.signal()
	}
	return nil
}

// runResolver pulls newly enqueued jobs and discovers their tracks.

func (m *Manager) runResolver(ctx context.Context) {
	for {
		select {
		case <-ctx.Done():
			return
		case jobID := <-m.resolveQueue:
			m.resolve(ctx, jobID)
		}
	}
}

// runStorageMonitor periodically re-checks the storage status and wakes the
// queue if a previously broken storage became healthy again.
func (m *Manager) runStorageMonitor(ctx context.Context) {
	if m.library == nil || m.library.Guard() == nil {
		return
	}

	ticker := time.NewTicker(storageMonitorInterval)
	defer ticker.Stop()

	var lastHealth storage.HealthStatus = storage.HealthHealthy

	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			health := m.library.Guard().CheckHealth(ctx, true)
			if health.Status != lastHealth {
				m.logger.Info("storage health state changed",
					"previous", string(lastHealth),
					"current", string(health.Status),
					"error", health.LastError,
				)
				lastHealth = health.Status
				if health.Status == storage.HealthHealthy {
					// Storage is healthy; wake any items waiting for storage or space
					m.signal()
				}
			}
		}
	}
}

// runDispatcher hands ready items to the worker pool.
func (m *Manager) runDispatcher(ctx context.Context) {
	ticker := time.NewTicker(dispatchInterval)
	defer ticker.Stop()

	for {
		select {
		case <-ctx.Done():
			return
		case <-m.wake:
		case <-ticker.C:
		}
		m.dispatch(ctx)
	}
}

type jobCandidate struct {
	job   Job
	ready []Item
	// family is the provider family the job's items are paused under.
	family string
	// fallback allows the job's items to start during a running pause of
	// their family because an independent provider can serve them now.
	fallback bool
}

// admit asks the provider pause whether an item of the candidate may start.
// A result staged earlier only needs the move into the library and never
// contacts a provider, so no pause holds it.
func (m *Manager) admit(c *jobCandidate, item Item) bool {
	if item.StagedSHA256 != "" {
		return true
	}
	return m.providerPauses().Admit(c.family, item.ID, c.fallback)
}

// EffectivePriority returns the priority rank (0=low, 1=normal, 2=high, 3=urgent).
func EffectivePriority(j Job, _ time.Time) int {
	return j.Priority.Rank()
}

// dispatch starts a worker for every ready item that is not already running.
func (m *Manager) dispatch(ctx context.Context) {
	if m.queuePaused.Load() {
		return
	}

	maxWorkers := m.EffectiveWorkers()
	if int(m.activeWorkers.Load()) >= maxWorkers {
		return
	}

	candidates := m.collectCandidatesFor(ctx, maxWorkers-int(m.activeWorkers.Load()))
	if len(candidates) == 0 {
		// A free worker with nothing runnable marks a supply-limited moment,
		// as opposed to one limited by providers or worker capacity.
		m.throughput.Inc("dispatch.free_worker_without_ready_item")
		return
	}

	activePerJob := make(map[string]int)

	m.inFlight.Range(func(key, value any) bool {
		if jobID, ok := value.(string); ok {
			activePerJob[jobID]++
		}
		return true
	})

	// Pass 1: Fair interleaving (cap at 1 worker per job if multiple runnable jobs exist)
	for i := range candidates {
		if ctx.Err() != nil || int(m.activeWorkers.Load()) >= maxWorkers {
			return
		}
		c := &candidates[i]
		if len(candidates) > 1 && activePerJob[c.job.ID] >= 1 {
			continue
		}
		for idx, item := range c.ready {
			if _, running := m.inFlight.Load(item.ID); running || !m.admit(c, item) {
				continue
			}
			if _, running := m.inFlight.LoadOrStore(item.ID, c.job.ID); !running {
				m.activeWorkers.Add(1)
				activePerJob[c.job.ID]++
				c.ready = append(c.ready[:idx], c.ready[idx+1:]...)
				m.startWorker(c.job, item)
				break // 1 slot allocated for this job in pass 1
			}
		}
	}

	// Pass 2: Allocate remaining worker capacity in priority order
	for i := range candidates {
		if ctx.Err() != nil || int(m.activeWorkers.Load()) >= maxWorkers {
			return
		}
		c := &candidates[i]
		for idx := 0; idx < len(c.ready); {
			if int(m.activeWorkers.Load()) >= maxWorkers {
				return
			}
			item := c.ready[idx]
			if _, running := m.inFlight.Load(item.ID); running || !m.admit(c, item) {
				idx++
				continue
			}
			if _, running := m.inFlight.LoadOrStore(item.ID, c.job.ID); !running {
				m.activeWorkers.Add(1)
				activePerJob[c.job.ID]++
				c.ready = append(c.ready[:idx], c.ready[idx+1:]...)
				m.startWorker(c.job, item)
			} else {
				idx++
			}
		}
	}
}

// collectCandidates reads the whole queue and returns every job with ready
// work, in priority order.
func (m *Manager) collectCandidates(ctx context.Context) []jobCandidate {
	return m.collectJobCandidates(ctx, 0)
}

// collectCandidatesFor returns jobs with ready work for free workers. Once
// per fullScanInterval it reads the whole queue; in between it stops when it
// holds candidateJobsPerFreeWorker jobs per free worker.
func (m *Manager) collectCandidatesFor(ctx context.Context, free int) []jobCandidate {
	now := m.now().UnixNano()
	last := m.lastFullScan.Load()
	if last == 0 || time.Duration(now-last) >= fullScanInterval {
		m.lastFullScan.Store(now)
		return m.collectJobCandidates(ctx, 0)
	}
	if free < 1 {
		free = 1
	}
	return m.collectJobCandidates(ctx, free*candidateJobsPerFreeWorker)
}

// collectJobCandidates walks the unfinished jobs in priority order. With a
// positive enough it stops once it holds that many jobs with ready work;
// zero reads the whole queue.
func (m *Manager) collectJobCandidates(ctx context.Context, enough int) []jobCandidate {
	jobs, err := m.store.ListUnfinished(ctx)
	if err != nil {
		if ctx.Err() == nil {
			m.logger.Error("pending jobs could not be listed", logging.KeyError, err.Error())
		}
		return nil
	}

	now := m.now().UTC()
	insideWindow := m.isInsideDownloadWindow(now)

	storageHealthy := true
	if m.library != nil && m.library.Guard() != nil {
		health := m.library.Guard().CheckHealth(ctx, false)
		if health.Status != storage.HealthHealthy {
			storageHealthy = false
		}
	}

	// Apply priority sort: priority DESC, CreatedAt ASC, ID ASC
	sort.SliceStable(jobs, func(i, j int) bool {
		rI := jobs[i].Priority.Rank()
		rJ := jobs[j].Priority.Rank()
		if rI != rJ {
			return rI > rJ
		}
		if !jobs[i].CreatedAt.Equal(jobs[j].CreatedAt) {
			return jobs[i].CreatedAt.Before(jobs[j].CreatedAt)
		}
		return jobs[i].ID < jobs[j].ID
	})

	var (
		candidates []jobCandidate
		readyTotal int
		heldTotal  int
		stopped    bool
	)
	// Provider availability is decided once per preferred provider and origin
	// for this pass. It is in-memory state only; nothing is contacted.
	gates := make(map[string]bool)
	batch := m.batchItemReader()

	for index, job := range jobs {
		if ctx.Err() != nil {
			return nil
		}
		if enough > 0 && len(candidates) >= enough {
			stopped = true
			break
		}
		if job.Total == 0 && job.Status == StatusQueued {
			continue // still waiting for the resolver
		}

		items, err := batch.items(ctx, jobs, index)
		if err != nil {
			if ctx.Err() == nil {
				m.logger.Error("job items could not be listed",
					logging.KeyJobID, job.ID, logging.KeyError, err.Error())
			}
			continue
		}

		if len(items) == 0 {
			continue
		}

		derivedStatus, derivedErrCode, derivedErrMsg := DeriveParentStatusDetails(items)
		if (derivedStatus != job.Status || (derivedStatus == StatusRetryWait && job.ErrorCode != derivedErrCode)) && !job.Status.Terminal() {
			m.setStatusWithReason(ctx, &job, derivedStatus, derivedErrCode, derivedErrMsg)
		}

		var readyItems []Item
		allTerminal := true
		family, pauseHeld, fallback := m.pauseGate(ctx, job, gates)

		for _, it := range items {
			if !it.Status.Terminal() {
				allTerminal = false
			}

			// If item is already running, do not count as ready to be launched again
			if _, running := m.inFlight.Load(it.ID); running {
				continue
			}

			// A paused provider family starts nothing. Staged results only
			// need the library, and terminal items are not work.
			if pauseHeld && it.StagedSHA256 == "" && !it.Status.Terminal() {
				heldTotal++
				continue
			}

			switch it.Status {
			case ItemPending:
				if insideWindow {
					readyItems = append(readyItems, it)
				}

			case ItemRetryWait:
				if insideWindow && (it.NextRetryAt == nil || !it.NextRetryAt.After(now)) {
					// A retry whose media provider is known to be unavailable
					// right now would only be cycled through a worker to learn
					// that again. It stays due and is dispatched as soon as the
					// provider is available; other jobs are not held up.
					if m.providerHeld(ctx, job, gates) {
						heldTotal++
						continue
					}
					readyItems = append(readyItems, it)
				}

			case ItemWaitingStorage:
				// A staged item only has the move into /music left, and that
				// needs the library. Offline staging must not make it ready:
				// an attempt would download the track again and stop at the
				// same storage check, over and over while the library is away.
				if it.StagedSHA256 != "" {
					if storageHealthy {
						readyItems = append(readyItems, it)
					}
				} else if insideWindow && (storageHealthy || m.allowOfflineStaging.Load()) {
					readyItems = append(readyItems, it)
				}

			case ItemWaitingSpace:
				if (m.staging == nil || m.staging.CheckSpace() == nil) && insideWindow {
					readyItems = append(readyItems, it)
				}
			}
		}

		if allTerminal {
			m.finalize(ctx, job.ID)
			continue
		}

		if len(readyItems) > 0 {
			readyTotal += len(readyItems)
			candidates = append(candidates, jobCandidate{
				job:      job,
				ready:    readyItems,
				family:   family,
				fallback: fallback,
			})
		}
	}

	// A pass that stopped early saw only the head of the queue; the gauges
	// keep the counts of the last complete one.
	if !stopped {
		m.throughput.Gauge("items.ready", int64(readyTotal))
		m.throughput.Gauge("items.held_for_provider", int64(heldTotal))
	}
	return candidates
}

// itemReader hands the dispatcher the items of one job. With a store that
// lists many jobs at once it reads dispatchBatchSize jobs ahead per round
// trip; otherwise it asks for each job on its own.
type itemReader struct {
	store   Store
	batcher ItemBatchLister
	loaded  map[string][]Item
	until   int // jobs[:until] have been requested from the batcher
}

func (m *Manager) batchItemReader() *itemReader {
	r := &itemReader{store: m.store}
	r.batcher, _ = m.store.(ItemBatchLister)
	return r
}

func (r *itemReader) items(ctx context.Context, jobs []Job, index int) ([]Item, error) {
	if r.batcher == nil {
		return r.store.ListItems(ctx, jobs[index].ID)
	}
	if index >= r.until {
		end := index + dispatchBatchSize
		if end > len(jobs) {
			end = len(jobs)
		}
		ids := make([]string, 0, end-index)
		for _, job := range jobs[index:end] {
			ids = append(ids, job.ID)
		}
		// A failed batch is reported once, for its first job; the other jobs
		// of the batch are skipped in this pass, as a job is whose items
		// could not be read.
		r.loaded, r.until = nil, end
		loaded, err := r.batcher.ListItemsForJobs(ctx, ids)
		if err != nil {
			return nil, err
		}
		r.loaded = loaded
	}
	return r.loaded[jobs[index].ID], nil
}

// providerPrechecker is implemented by an orchestrator that can tell, without
// any network contact, whether an attempt would currently reach a provider.
type providerPrechecker interface {
	Precheck(ctx context.Context, preferredProvider string) error
}

// providerHeld reports whether the job's media provider is known to be in a
// cooldown or session wait, which is exactly the answer an attempt would get
// before its first request. gates caches the decision for one dispatch pass.
func (m *Manager) providerHeld(ctx context.Context, job Job, gates map[string]bool) bool {
	checker, ok := m.getOrchestrator().(providerPrechecker)
	if !ok {
		return false
	}
	origin := resolutionOrigin(job)
	key := job.MediaProvider + "\x00" + string(origin)
	held, seen := gates[key]
	if !seen {
		err := checker.Precheck(orchestrator.WithOrigin(ctx, origin), job.MediaProvider)
		held = apperr.IsSessionWait(err)
		gates[key] = held
	}
	return held
}

// pauseGate decides for one dispatch pass how a provider pause treats a job's
// items. held stops every item that would contact the provider. fallback lets
// a manual job through a running pause when its resolution can use an
// independent provider instead, exactly as the orchestrator allows it. After
// the pause the probe is only let through when nothing else - a session pool
// that is still cooling, for example - already says that an attempt would
// wait: the probe would learn nothing, and the pause stays visible instead.
func (m *Manager) pauseGate(ctx context.Context, job Job, gates map[string]bool) (family string, held, fallback bool) {
	family = m.mediaFamilyOf(job)
	switch m.providerPauses().Phase(family) {
	case PausePhaseOpen:
		return family, false, false
	case PausePhasePaused:
		if resolutionOrigin(job) == orchestrator.OriginManual && !m.providerHeld(ctx, job, gates) {
			return family, false, true
		}
		return family, true, false
	case PausePhaseProbing:
		return family, true, false
	default: // probe ready
		return family, m.providerHeld(ctx, job, gates), false
	}
}

// runThroughputReporter logs one summary per interval: new verified
// acquisitions, provider requests by family and kind, reused answers, rate
// limits, cooldown time and failure reasons, together with how much runnable
// work there was. It ends with a partial summary at shutdown so that a restart
// loses nothing.
func (m *Manager) runThroughputReporter(ctx context.Context) {
	if m.throughput == nil {
		return
	}
	interval := m.throughputInterval
	if interval <= 0 {
		interval = time.Hour
	}
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			m.logThroughput(true)
			return
		case <-ticker.C:
			m.logThroughput(false)
		}
	}
}

func (m *Manager) logThroughput(partial bool) {
	window := m.throughput.Drain()
	attrs := []any{
		"window_start", window.Start.Format(time.RFC3339),
		"window_end", window.End.Format(time.RFC3339),
		"window_seconds", int64(window.End.Sub(window.Start).Seconds()),
		"partial", partial,
		"max_workers", m.MaxWorkers(),
		"auto_workers", m.AutoWorkers(),
		"effective_workers", m.EffectiveWorkers(),
	}
	for _, name := range window.Names() {
		attrs = append(attrs, name, window.Counts[name])
	}
	gauges := make([]string, 0, len(window.GaugeLast))
	for name := range window.GaugeLast {
		gauges = append(gauges, name)
	}
	sort.Strings(gauges)
	for _, name := range gauges {
		attrs = append(attrs, name+".last", window.GaugeLast[name], name+".max", window.GaugeMax[name])
	}
	m.logger.Info("throughput summary", attrs...)
}

// startWorker processes one item in its own goroutine.
func (m *Manager) startWorker(job Job, item Item) {
	m.wg.Add(1)
	if m.workers != nil {
		m.workers.RecordProgress(job, item, ItemPending, 0)
	}
	go func() {
		defer func() {
			if m.workers != nil {
				m.workers.Clear(item.ID)
			}
			// A probe that ended without a verdict frees the probe slot.
			m.providerPauses().Finished(m.mediaFamilyOf(job), item.ID)
			m.activeWorkers.Add(-1)
			m.inFlight.Delete(item.ID)
			m.wg.Done()
			m.signal()
		}()

		run := m.registerRun(job.ID)
		itemCtx, cancel := context.WithTimeoutCause(run.ctx, m.trackTimeout, errTrackTimeout)
		defer cancel()

		(&worker{manager: m}).process(itemCtx, job, item)
	}()
}

// resolve turns a job into the list of tracks it will download.
func (m *Manager) resolve(ctx context.Context, jobID string) {
	job, err := m.store.Get(ctx, jobID)
	if err != nil {
		m.logger.Error("job could not be loaded", logging.KeyJobID, jobID, logging.KeyError, err.Error())
		return
	}
	if job.Status.Terminal() {
		return
	}

	hasItems, err := m.store.HasItems(ctx, jobID)
	if err != nil {
		m.fail(ctx, job, err)
		return
	}
	if hasItems {
		m.signal()
		return
	}

	run := m.registerRun(jobID)
	// A cancel that landed after the job was loaded has already dropped the
	// job's run, so the one just registered is new and uncancelled. Resolving
	// under it would attach pending items to a cancelled job.
	if fresh, err := m.store.Get(ctx, jobID); err == nil && fresh.Status.Terminal() {
		m.cancelRun(jobID)
		return
	}
	logger := m.logger.With(logging.KeyJobID, jobID, "type", string(job.Type))

	label := job.Label
	tracks, err := m.resolveTracks(run.ctx, job, logger)
	if err != nil {
		if m.Stopping() {
			return
		}
		if run.ctx.Err() != nil {
			m.markCancelled(ctx, job)
			return
		}
		m.fail(ctx, job, err)
		return
	}

	items := make([]Item, 0, len(tracks))
	for i, track := range tracks {
		items = append(items, Item{
			Position:    i,
			Status:      ItemPending,
			Track:       track,
			Label:       track.Label(),
			MaxAttempts: 5,
		})
	}
	if err := m.store.AddItems(run.ctx, jobID, items); err != nil {
		if m.Stopping() {
			return
		}
		if run.ctx.Err() != nil {
			// Cancelled between resolving and storing: a cancellation, not a
			// failure of the job.
			m.markCancelled(ctx, job)
			return
		}
		m.fail(ctx, job, err)
		return
	}
	job.Total = len(items)

	if job.Label != label {
		if err := m.store.SetLabel(ctx, jobID, job.Label); err != nil {
			logger.Warn("the job label could not be stored", logging.KeyError, err.Error())
		}
	}

	logger.Info("job resolved", "tracks", len(items))

	if len(items) == 0 {
		m.setStatus(ctx, job, StatusFinalizing)
		m.complete(ctx, jobID)
		return
	}

	m.setStatus(ctx, job, StatusMatching)
	m.broker.Publish(Event{
		Type: EventJobStatus, JobID: jobID, Status: job.Status,
		Label: job.Label, Current: 0, Total: job.Total,
		ErrorCode: Ptr(job.ErrorCode), ErrorMessage: Ptr(job.ErrorMessage),
	})
	m.signal()
}

// resolveTracks runs the catalogue resolution for a job.
func (m *Manager) resolveTracks(ctx context.Context, job *Job, logger *slog.Logger) ([]music.Track, error) {
	switch job.Type {
	case TypeArtist:
		result, err := m.discography.ResolveArtist(ctx, discography.ArtistRequest{
			Provider: job.MetadataProvider,
			ArtistID: job.TargetID,
			Filter:   job.Options.ReleaseFilter,
		}, func(stage discography.Stage, current, total int) {
			m.setStatus(ctx, job, statusForStage(stage))
			m.broker.Publish(Event{
				Type: EventJobStatus, JobID: job.ID, Status: job.Status,
				Label: job.Label, Current: current, Total: total,
				ErrorCode: Ptr(job.ErrorCode), ErrorMessage: Ptr(job.ErrorMessage),
			})
		})
		if err != nil {
			return nil, err
		}
		if job.Label == "" || job.Label == string(TypeArtist)+" "+job.TargetID {
			job.Label = result.Artist.DisplayName()
		}
		for _, warning := range result.Warnings {
			logger.Warn("release skipped during resolution", "detail", warning)
		}
		return result.Tracks(), nil

	case TypeRelease:
		m.setStatus(ctx, job, StatusResolvingReleases)
		result, err := m.discography.ResolveRelease(ctx, job.MetadataProvider, job.TargetID)
		if err != nil {
			return nil, err
		}
		if len(result.Releases) > 0 {
			job.Label = result.Releases[0].DisplayTitle()
		}
		return result.Tracks(), nil

	case TypeTrack:
		m.setStatus(ctx, job, StatusResolvingTracks)
		track, err := m.discography.ResolveTrack(ctx, job.MetadataProvider, job.TargetID, job.Options.ReleaseID)
		if err != nil {
			return nil, err
		}
		job.Label = track.Label()
		return []music.Track{*track}, nil

	default:
		return nil, apperr.Newf(apperr.CodeInvalidRequest, "%q is not a valid job type.", job.Type)
	}
}

// statusForStage maps a resolution stage onto the job state.
func statusForStage(stage discography.Stage) Status {
	switch stage {
	case discography.StageArtist:
		return StatusResolvingArtist
	case discography.StageReleases:
		return StatusResolvingReleases
	case discography.StageTracks:
		return StatusResolvingTracks
	case discography.StageDedup:
		return StatusDeduplicating
	default:
		return StatusQueued
	}
}

// finalize closes a job once every item reached a terminal state.
func (m *Manager) finalize(ctx context.Context, jobID string) {
	job, err := m.store.RefreshCounters(ctx, jobID)
	if err != nil {
		m.logger.Error("job could not be finalised", logging.KeyJobID, jobID, logging.KeyError, err.Error())
		return
	}
	if job.Status.Terminal() || job.Processed() < job.Total {
		return
	}

	items, err := m.store.ListItems(ctx, jobID)
	if err != nil {
		m.logger.Error("job items could not be listed during finalization", logging.KeyJobID, jobID, logging.KeyError, err.Error())
		return
	}

	finalStatus, finalErrCode, finalErrMsg := DeriveParentStatusDetails(items)
	if finalStatus.Terminal() {
		if finalStatus == StatusCompleted {
			m.complete(ctx, jobID)
		} else if finalStatus == StatusCancelled {
			m.markCancelled(ctx, job)
		} else {
			code := apperr.CodeDownloadFailed
			msg := "All tracks in this job failed."
			if finalErrCode != "" {
				code = apperr.Code(finalErrCode)
			}
			if finalErrMsg != "" {
				msg = finalErrMsg
			}
			m.fail(ctx, job, apperr.New(code, msg))
		}
	}
}

// complete marks a job as completed and publishes its summary.
func (m *Manager) complete(ctx context.Context, jobID string) {
	job, err := m.store.RefreshCounters(ctx, jobID)
	if err != nil {
		m.logger.Error("job could not be completed", logging.KeyJobID, jobID, logging.KeyError, err.Error())
		return
	}
	if job.Status.Terminal() {
		return
	}
	if err := m.store.SetStatus(ctx, jobID, StatusCompleted, "", ""); err != nil {
		m.logger.Error("job could not be marked as completed",
			logging.KeyJobID, jobID, logging.KeyError, err.Error())
		return
	}
	m.releaseRun(jobID)

	summary := job.Summary()
	m.logger.Info("job completed",
		logging.KeyJobID, jobID,
		"total", summary.Total, "completed", summary.Completed,
		"failed", summary.Failed, "skipped", summary.Skipped)

	m.broker.Publish(Event{
		Type: EventJobCompleted, JobID: jobID, Status: StatusCompleted,
		Label: job.Label, Current: job.Processed(), Total: job.Total,
		Summary: &summary,
	})
}

// markCancelled records that a job stopped because it was cancelled.
func (m *Manager) markCancelled(ctx context.Context, job *Job) {
	if err := m.store.SetStatus(ctx, job.ID, StatusCancelled,
		string(apperr.CodeJobCancelled), "The job was cancelled."); err != nil {
		m.logger.Debug("cancelled job could not be updated",
			logging.KeyJobID, job.ID, logging.KeyError, err.Error())
	}
	if _, err := m.store.CancelPendingItems(ctx, job.ID); err != nil {
		m.logger.Error("pending items could not be cancelled",
			logging.KeyJobID, job.ID, logging.KeyError, err.Error())
	}
	m.releaseRun(job.ID)
	m.dropFinishedStaging(ctx, job.ID)
	m.broker.Publish(Event{
		Type: EventJobCancelled, JobID: job.ID, Status: StatusCancelled, Label: job.Label,
	})
}

// queueForResolve hands a job to the resolver without blocking the caller.
func (m *Manager) queueForResolve(jobID string) {
	select {
	case m.resolveQueue <- jobID:
	default:
		go func() {
			select {
			case m.resolveQueue <- jobID:
			case <-m.resolveDone():
			}
		}()
	}
}

// resolveDone returns a channel that closes when the manager stops.
func (m *Manager) resolveDone() <-chan struct{} {
	if m.ctx == nil {
		return context.Background().Done()
	}
	return m.ctx.Done()
}

// signal wakes the dispatcher.
func (m *Manager) signal() {
	select {
	case m.wake <- struct{}{}:
	default:
	}
}

// registerRun returns the cancellation handle of a job.
func (m *Manager) registerRun(jobID string) *jobRun {
	if existing, ok := m.runs.Load(jobID); ok {
		return existing.(*jobRun)
	}

	parent := m.ctx
	if parent == nil {
		parent = context.Background()
	}
	ctx, cancel := context.WithCancel(parent)
	run := &jobRun{ctx: ctx, cancel: cancel}

	actual, loaded := m.runs.LoadOrStore(jobID, run)
	if loaded {
		cancel()
		return actual.(*jobRun)
	}
	return run
}

// cancelRun cancels a running job and forgets its handle.
func (m *Manager) cancelRun(jobID string) {
	if value, ok := m.runs.LoadAndDelete(jobID); ok {
		value.(*jobRun).cancel()
	}
}

// releaseRun forgets the handle of a finished job.
func (m *Manager) releaseRun(jobID string) {
	if value, ok := m.runs.LoadAndDelete(jobID); ok {
		value.(*jobRun).cancel()
	}
}
