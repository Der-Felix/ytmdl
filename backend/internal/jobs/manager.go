package jobs

import (
	"context"
	"log/slog"
	"os"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/discography"
	"ytdm/backend/internal/logging"
	"ytdm/backend/internal/matcher"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/orchestrator"
	"ytdm/backend/internal/provider"
	"ytdm/backend/internal/storage"
	"ytdm/backend/internal/throughput"
)

// resolveQueueSize bounds how many jobs may wait for catalogue resolution.
const resolveQueueSize = 128

// MediaOrchestrator coordinates media resolution and download authentication across sessions.
type MediaOrchestrator interface {
	ResolveMedia(ctx context.Context, preferredProvider string, track music.Track, maxCandidates int) (*orchestrator.ResolvedMedia, error)
	ResolveCookiePath(sessionID string) string
	RecordDownloadOutcome(ctx context.Context, sessionID string, err error)
}

// ManagerOptions configures the job manager.
type ManagerOptions struct {
	Store   Store
	Catalog Catalog
	Files   FileStore
	// Placements stores the copies of recordings on further releases. A
	// manager without one never places copies and skips as before.
	Placements   PlacementStore
	Library      *storage.Library
	Staging      *storage.StagingManager
	Registry     *provider.Registry
	Discography  *discography.Service
	Matcher      *matcher.Matcher
	Downloader   Downloader
	Tagger       Tagger
	Artwork      ArtworkFetcher
	Lyrics       LyricsResolver
	Cooldown     *MediaCooldownManager
	Orchestrator MediaOrchestrator
	Broker       *Broker
	Logger       *slog.Logger
	// Throughput receives pipeline counters and is summarised once per
	// ThroughputInterval (default one hour). It may be nil.
	Throughput         *throughput.Recorder
	ThroughputInterval time.Duration

	// Concurrency is the worker count the manager starts with, until the
	// persisted settings are loaded (1 to MaxWorkerLimit).
	Concurrency int
	// WorkerCapacity, when set, reports how many downloads the media
	// sessions can serve at once and whether any session is configured. The
	// automatic worker mode follows it; see EffectiveWorkers.
	WorkerCapacity func() (capacity int, configured bool)
	// MaxWaitingJobsPerUser is how many waiting jobs one plain user may have
	// until the persisted settings are loaded (0 to MaxWaitingJobsLimit, 0 =
	// no limit).
	MaxWaitingJobsPerUser int

	MaxRetries          int
	RetryBackoff        time.Duration
	TrackTimeout        time.Duration
	DurationToleranceMS int
	TempDir             string
	EmbedCover          bool
	WriteCoverFile      bool
	SkipExisting        bool
	LyricsEnabled       bool
	LyricsWriteSidecar  bool
	AllowOfflineStaging bool
}

// LyricsResolver looks up the lyrics of a track. It is optional: a manager
// without one simply never writes lyrics.
type LyricsResolver interface {
	Resolve(ctx context.Context, track music.Track, mediaID string) (*music.Lyrics, error)
}

// jobRun holds the cancellation handle of a running job.
type jobRun struct {
	ctx    context.Context
	cancel context.CancelFunc
}

// Manager owns the download pipeline. HTTP handlers only ever talk to this
// type; they never touch the queue, the workers or the providers directly.
type Manager struct {
	store        Store
	catalog      Catalog
	files        FileStore
	placements   PlacementStore
	library      *storage.Library
	staging      *storage.StagingManager
	registry     *provider.Registry
	discography  *discography.Service
	matcher      *matcher.Matcher
	downloader   Downloader
	tagger       Tagger
	artwork      ArtworkFetcher
	lyrics       LyricsResolver
	cooldown     *MediaCooldownManager
	orchestrator MediaOrchestrator
	broker       *Broker
	logger       *slog.Logger

	throughput         *throughput.Recorder
	throughputInterval time.Duration

	concurrency  int
	maxRetries   int
	retryBackoff time.Duration
	trackTimeout time.Duration
	toleranceMS  int
	tempDir      string

	// The following settings can be changed while the server runs, which is
	// why they are held atomically.
	embedCover          atomic.Bool
	writeCoverFile      atomic.Bool
	lyricsEnabled       atomic.Bool
	lyricsWriteSidecar  atomic.Bool
	defaultSkipExisting atomic.Bool
	completeReleases    atomic.Bool
	allowOfflineStaging atomic.Bool
	queuePaused         atomic.Bool
	accepting           atomic.Bool
	stopping            atomic.Bool
	admissionMu         sync.RWMutex
	enqueueTargetMu     sync.Mutex
	waitingLimit        waitingLimit

	maxWorkers       atomic.Int32
	autoWorkers      atomic.Bool
	workerCapacity   func() (int, bool)
	activeWorkers    atomic.Int32
	rateLimit        atomic.Pointer[string]
	scheduleEnabled  atomic.Bool
	scheduleStart    atomic.Pointer[string]
	scheduleEnd      atomic.Pointer[string]
	scheduleTimezone atomic.Pointer[string]
	nowFunc          func() time.Time

	resolveQueue chan string
	wake         chan struct{}
	finalizerSem chan struct{}

	inFlight sync.Map // item id -> struct{}
	runs     sync.Map // job id -> *jobRun
	workers  *WorkerTracker

	// pauses holds the provider-wide pauses; use providerPauses().
	pausesOnce sync.Once
	pauses     *providerPauses

	wg        sync.WaitGroup
	ctx       context.Context
	stop      context.CancelFunc
	startOnce sync.Once

	// lastFullScan is when the dispatcher last read the whole queue
	// (UnixNano); see fullScanInterval.
	lastFullScan atomic.Int64
	stopOnce     sync.Once
}

// NewManager builds the job manager.
func NewManager(opts ManagerOptions) (*Manager, error) {
	missing := func(name string) error {
		return apperr.Newf(apperr.CodeInternal, "The job manager needs a %s.", name)
	}
	switch {
	case opts.Store == nil:
		return nil, missing("job store")
	case opts.Catalog == nil:
		return nil, missing("catalogue")
	case opts.Files == nil:
		return nil, missing("file store")
	case opts.Library == nil:
		return nil, missing("library")
	case opts.Registry == nil:
		return nil, missing("provider registry")
	case opts.Discography == nil:
		return nil, missing("discography service")
	case opts.Matcher == nil:
		return nil, missing("matcher")
	case opts.Downloader == nil:
		return nil, missing("downloader")
	case opts.Tagger == nil:
		return nil, missing("tagger")
	case opts.Artwork == nil:
		return nil, missing("artwork fetcher")
	case opts.Broker == nil:
		return nil, missing("event broker")
	}

	concurrency := opts.Concurrency
	if concurrency < 1 {
		concurrency = 2
	}
	if concurrency > MaxWorkerLimit {
		concurrency = MaxWorkerLimit
	}
	retryBackoff := opts.RetryBackoff
	if retryBackoff <= 0 {
		retryBackoff = 15 * time.Second
	}
	trackTimeout := opts.TrackTimeout
	if trackTimeout <= 0 {
		trackTimeout = 30 * time.Minute
	}
	tolerance := opts.DurationToleranceMS
	if tolerance <= 0 {
		tolerance = discography.DefaultDurationToleranceMS
	}
	tempDir := strings.TrimSpace(opts.TempDir)
	if tempDir != "" {
		if err := os.MkdirAll(tempDir, 0o755); err != nil {
			return nil, apperr.Wrap(apperr.CodeInternal, "The temporary directory could not be created.", err)
		}
	}
	logger := opts.Logger
	if logger == nil {
		logger = slog.Default()
	}

	m := &Manager{
		store:        opts.Store,
		catalog:      opts.Catalog,
		files:        opts.Files,
		placements:   opts.Placements,
		library:      opts.Library,
		staging:      opts.Staging,
		registry:     opts.Registry,
		discography:  opts.Discography,
		matcher:      opts.Matcher,
		downloader:   opts.Downloader,
		tagger:       opts.Tagger,
		artwork:      opts.Artwork,
		lyrics:       opts.Lyrics,
		cooldown:     opts.Cooldown,
		broker:       opts.Broker,
		logger:       logger,
		concurrency:  concurrency,
		maxRetries:   opts.MaxRetries,
		retryBackoff: retryBackoff,
		trackTimeout: trackTimeout,
		toleranceMS:  tolerance,
		tempDir:      tempDir,
		resolveQueue: make(chan string, resolveQueueSize),
		wake:         make(chan struct{}, 1),
		finalizerSem: make(chan struct{}, 1), // single bounded finalization slot for network FS protection
		workers:      NewWorkerTracker(),
	}
	m.throughput = opts.Throughput
	m.throughputInterval = opts.ThroughputInterval
	if m.cooldown == nil {
		m.cooldown = NewMediaCooldownManager()
	}
	m.orchestrator = opts.Orchestrator
	if m.orchestrator == nil && opts.Registry != nil && opts.Matcher != nil {
		m.orchestrator = orchestrator.New(orchestrator.Options{
			Registry: opts.Registry,
			Matcher:  opts.Matcher,
			Cooldown: m.cooldown,
			Logger:   opts.Logger,
		})
	}
	m.maxWorkers.Store(int32(concurrency))
	m.workerCapacity = opts.WorkerCapacity
	m.waitingLimit.set(opts.MaxWaitingJobsPerUser)
	defStart := "22:00"
	defEnd := "06:00"
	emptyStr := ""
	m.scheduleStart.Store(&defStart)
	m.scheduleEnd.Store(&defEnd)
	m.scheduleTimezone.Store(&emptyStr)
	m.rateLimit.Store(&emptyStr)

	m.embedCover.Store(opts.EmbedCover)
	m.writeCoverFile.Store(opts.WriteCoverFile)
	m.lyricsEnabled.Store(opts.LyricsEnabled)
	m.lyricsWriteSidecar.Store(opts.LyricsWriteSidecar)
	m.defaultSkipExisting.Store(opts.SkipExisting)
	// Every release complete is the default; the persisted setting may turn
	// it off when the settings are loaded.
	m.completeReleases.Store(true)
	m.allowOfflineStaging.Store(opts.AllowOfflineStaging)
	m.accepting.Store(true)
	return m, nil
}

// NewManagerForTest creates a lightweight Manager instance for unit/handler testing.
func NewManagerForTest(store Store, broker *Broker) *Manager {
	if broker == nil {
		broker = NewBroker(slog.Default())
	}
	m := &Manager{
		store:        store,
		broker:       broker,
		logger:       slog.Default(),
		wake:         make(chan struct{}, 1),
		resolveQueue: make(chan string, 10),
		finalizerSem: make(chan struct{}, 1),
		workers:      NewWorkerTracker(),
	}
	m.maxWorkers.Store(2)
	m.waitingLimit.set(DefaultMaxWaitingJobsPerUser)
	defStart := "22:00"
	defEnd := "06:00"
	emptyStr := ""
	m.scheduleStart.Store(&defStart)
	m.scheduleEnd.Store(&defEnd)
	m.scheduleTimezone.Store(&emptyStr)
	m.rateLimit.Store(&emptyStr)
	m.accepting.Store(true)
	return m
}

// NewManagerForTestWithRegistry is NewManagerForTest with a provider registry,
// for handler tests that queue jobs. Nothing is resolved or downloaded: the
// manager is never started.
func NewManagerForTestWithRegistry(store Store, broker *Broker, registry *provider.Registry) *Manager {
	m := NewManagerForTest(store, broker)
	m.registry = registry
	return m
}

// BeginShutdown closes admission for new jobs while allowing already active
// HTTP requests to finish. It is safe to call more than once.
func (m *Manager) BeginShutdown() {
	m.admissionMu.Lock()
	m.accepting.Store(false)
	m.admissionMu.Unlock()
}

// Stopping reports whether worker contexts are being cancelled because the
// service is shutting down. Explicitly cancelled jobs remain distinguishable
// and are still persisted as cancelled.
func (m *Manager) Stopping() bool { return m.stopping.Load() }

// SkipExisting reports whether new jobs skip recordings the library already
// holds.
func (m *Manager) SkipExisting() bool { return m.defaultSkipExisting.Load() }

// SetSkipExisting changes the default for new jobs. Running jobs keep the
// value they were created with.
func (m *Manager) SetSkipExisting(value bool) { m.defaultSkipExisting.Store(value) }

// CompleteReleases reports whether a recording the library already holds is
// placed as a copy on a further release instead of being skipped.
func (m *Manager) CompleteReleases() bool { return m.completeReleases.Load() }

// SetCompleteReleases switches placing copies on further releases on or off.
// It applies to every item processed from then on, running jobs included.
func (m *Manager) SetCompleteReleases(value bool) { m.completeReleases.Store(value) }

// EmbedCover reports whether covers are embedded into the audio file.
func (m *Manager) EmbedCover() bool { return m.embedCover.Load() }

// SetEmbedCover switches cover embedding on or off.
func (m *Manager) SetEmbedCover(value bool) { m.embedCover.Store(value) }

// WriteCoverFile reports whether a cover.jpg is written next to a release.
func (m *Manager) WriteCoverFile() bool { return m.writeCoverFile.Load() }

// SetWriteCoverFile switches the cover file on or off.
func (m *Manager) SetWriteCoverFile(value bool) { m.writeCoverFile.Store(value) }

// LyricsEnabled reports whether finished downloads get lyrics.
func (m *Manager) LyricsEnabled() bool { return m.lyricsEnabled.Load() }

// SetLyricsEnabled switches the lyrics lookup on or off.
func (m *Manager) SetLyricsEnabled(value bool) { m.lyricsEnabled.Store(value) }

// LyricsWriteSidecar reports whether a lyrics sidecar file (.lrc/.txt) is written.
func (m *Manager) LyricsWriteSidecar() bool { return m.lyricsWriteSidecar.Load() }

// SetLyricsWriteSidecar switches the lyrics sidecar file writing on or off.
func (m *Manager) SetLyricsWriteSidecar(value bool) { m.lyricsWriteSidecar.Store(value) }

// Matcher exposes the matching engine so that its threshold can be adjusted.
func (m *Manager) Matcher() *matcher.Matcher { return m.matcher }

// Staging returns the local persistent staging manager.
func (m *Manager) Staging() *storage.StagingManager { return m.staging }

// Cooldown returns the media cooldown manager.
func (m *Manager) Cooldown() *MediaCooldownManager { return m.cooldown }

// Orchestrator returns the media provider orchestrator.
func (m *Manager) Orchestrator() MediaOrchestrator {
	return m.getOrchestrator()
}

func (m *Manager) getOrchestrator() MediaOrchestrator {
	if m.orchestrator != nil {
		return m.orchestrator
	}
	if m.registry != nil && m.matcher != nil {
		m.orchestrator = orchestrator.New(orchestrator.Options{
			Registry: m.registry,
			Matcher:  m.matcher,
			Cooldown: m.cooldown,
			Logger:   m.logger,
		})
		return m.orchestrator
	}
	return nil
}

// AllowOfflineStaging reports whether downloads can proceed to local staging even if library is offline.
func (m *Manager) AllowOfflineStaging() bool { return m.allowOfflineStaging.Load() }

// SetAllowOfflineStaging toggles offline staging.
func (m *Manager) SetAllowOfflineStaging(value bool) { m.allowOfflineStaging.Store(value) }

// QueuePaused reports whether queue dispatching is currently paused.
func (m *Manager) QueuePaused() bool { return m.queuePaused.Load() }

// SetQueuePaused pauses or resumes the download queue dispatcher.
func (m *Manager) SetQueuePaused(value bool) {
	m.queuePaused.Store(value)
	if !value {
		m.signal()
	}
}

// Concurrency returns the worker count the manager started with
// (MUSICDL_CONCURRENT_DOWNLOADS), before the persisted settings were loaded.
func (m *Manager) Concurrency() int { return m.concurrency }

// Request describes a download order coming from the API.
type Request struct {
	Type             Type
	MetadataProvider string
	MediaProvider    string
	TargetID         string
	ReleaseID        string
	Label            string
	Options          RequestOptions
	// CreatedBy is the id of the signed-in account that asks for the job. It
	// is taken from the session, never from a request body, and empty for
	// work the server queues itself (subscriptions, the copies backfill). A
	// job with a creator is subject to the limit of waiting jobs per user.
	CreatedBy string
}

// RequestOptions are the optional per request settings. A nil field means the
// server default applies.
type RequestOptions struct {
	ReleaseFilter *music.ReleaseFilter
	SkipExisting  *bool
	Priority      *Priority
	Origin        *Origin
	// CopiesOnly queues a job that never downloads (see Options.CopiesOnly).
	CopiesOnly bool
}

// Enqueue creates a job and hands it to the resolver. The HTTP request returns
// as soon as the job is persisted; nothing is downloaded on the request path.
func (m *Manager) Enqueue(ctx context.Context, req Request) (*Job, error) {
	m.admissionMu.RLock()
	defer m.admissionMu.RUnlock()
	if !m.accepting.Load() {
		return nil, apperr.New(apperr.CodeShuttingDown,
			"The service is shutting down and is not accepting new jobs.")
	}
	if !req.Type.Valid() {
		return nil, apperr.Newf(apperr.CodeInvalidRequest, "%q is not a valid job type.", req.Type)
	}
	if strings.TrimSpace(req.TargetID) == "" {
		return nil, apperr.New(apperr.CodeInvalidRequest, "A target id is required.")
	}

	metadataProvider, err := m.registry.Metadata(req.MetadataProvider)
	if err != nil {
		return nil, err
	}
	if req.MediaProvider != "" {
		if _, err := m.registry.Media(req.MediaProvider); err != nil {
			return nil, err
		}
	}

	options := Options{
		ReleaseFilter: music.DefaultReleaseFilter(),
		SkipExisting:  m.defaultSkipExisting.Load(),
		ReleaseID:     strings.TrimSpace(req.ReleaseID),
	}
	if req.Options.ReleaseFilter != nil && req.Options.ReleaseFilter.Any() {
		options.ReleaseFilter = *req.Options.ReleaseFilter
	}
	if req.Options.SkipExisting != nil {
		options.SkipExisting = *req.Options.SkipExisting
	}
	if req.Options.Origin != nil && req.Options.Origin.Valid() {
		options.Origin = *req.Options.Origin
	}
	if req.Options.CopiesOnly {
		// A copies-only item must recognise what the release already holds,
		// whatever the default for downloads says.
		options.CopiesOnly = true
		options.SkipExisting = true
	}

	mediaProvider := req.MediaProvider
	if mediaProvider == "" {
		mediaProvider = m.registry.DefaultMediaName()
	}

	jobPriority := PriorityLow
	if req.Options.Priority != nil && req.Options.Priority.Valid() {
		jobPriority = req.Options.Priority.Canonical()
	} else if options.Origin == OriginManual {
		jobPriority = PriorityHigh
	}

	job := &Job{
		Type:             req.Type,
		Status:           StatusQueued,
		Priority:         jobPriority,
		Label:            strings.TrimSpace(req.Label),
		MetadataProvider: metadataProvider.Name(),
		MediaProvider:    mediaProvider,
		TargetID:         strings.TrimSpace(req.TargetID),
		Options:          options,
		CreatedBy:        strings.TrimSpace(req.CreatedBy),
	}

	if job.Label == "" {
		job.Label = string(req.Type) + " " + job.TargetID
	}

	// A job a user asks for is counted against that user's waiting jobs in
	// the same transaction that stores it, so two requests cannot both take
	// the last place. An artist job counts once, whatever it expands to.
	if job.CreatedBy != "" {
		err = m.store.CreateOwned(ctx, job, m.MaxWaitingJobsPerUser())
	} else {
		err = m.store.Create(ctx, job)
	}
	if err != nil {
		return nil, err
	}

	m.broker.Publish(Event{
		Type: EventJobCreated, JobID: job.ID, Status: job.Status, Label: job.Label,
	})
	m.logger.Info("job created",
		logging.KeyJobID, job.ID, "type", string(job.Type),
		logging.KeyProvider, job.MetadataProvider, "target_id", job.TargetID,
		"copies_only", job.Options.CopiesOnly)

	m.registerRun(job.ID)
	m.queueForResolve(job.ID)
	return job, nil
}

// Get returns a job.
func (m *Manager) Get(ctx context.Context, id string) (*Job, error) {
	return m.store.Get(ctx, id)
}

// List returns jobs newest first along with total count.
func (m *Manager) List(ctx context.Context, filter ListFilter) ([]Job, int, error) {
	return m.store.List(ctx, filter)
}

// HasUnfinishedJob reports whether a job of this type for this target has not
// reached a terminal state yet.
//
// It is what keeps a repeated request — a subscription sync coming back after
// a partial run — from putting a second job on work that is already under way.
// Only unfinished jobs are examined, and there are few of those.
func (m *Manager) HasUnfinishedJob(ctx context.Context, jobType Type, targetID string) (bool, error) {
	targetID = strings.TrimSpace(targetID)
	if targetID == "" {
		return false, nil
	}
	return m.store.HasNonTerminalJob(ctx, jobType, targetID)
}

// Items returns the items of a job.
func (m *Manager) Items(ctx context.Context, jobID string) ([]Item, error) {
	if _, err := m.store.Get(ctx, jobID); err != nil {
		return nil, err
	}
	return m.store.ListItems(ctx, jobID)
}

// Cancel stops a running job. Everything that has already finished stays as it
// is; running downloads are terminated through the job context.
func (m *Manager) Cancel(ctx context.Context, id string) (*Job, error) {
	job, err := m.store.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	if job.Status.Terminal() {
		return nil, apperr.Newf(apperr.CodeInvalidRequest,
			"The job is already %s and cannot be cancelled.", job.Status)
	}

	if err := m.store.SetStatus(ctx, id, StatusCancelled,
		string(apperr.CodeJobCancelled), "The job was cancelled."); err != nil {
		return nil, err
	}
	if _, err := m.store.CancelPendingItems(ctx, id); err != nil {
		return nil, err
	}
	m.cancelRun(id)
	m.dropFinishedStaging(ctx, id)

	updated, err := m.store.RefreshCounters(ctx, id)
	if err != nil {
		return nil, err
	}

	m.broker.Publish(Event{
		Type: EventJobCancelled, JobID: id, Status: StatusCancelled,
		Label: updated.Label, Summary: ptr(updated.Summary()),
	})
	m.logger.Info("job cancelled", logging.KeyJobID, id)
	return updated, nil
}

// Broker exposes the event broker for the event stream handler.
func (m *Manager) Broker() *Broker { return m.broker }

// setStatus moves a job forward. A rejected transition is logged and ignored:
// the state machine is a guard rail, not a reason to fail a running job.
func (m *Manager) setStatus(ctx context.Context, job *Job, status Status) {
	m.setStatusWithReason(ctx, job, status, "", "")
}

// setStatusWithReason moves a job into a new state and sets optional error details.
func (m *Manager) setStatusWithReason(ctx context.Context, job *Job, status Status, errorCode, errorMessage string) {
	if job.Status == status && job.ErrorCode == errorCode && job.ErrorMessage == errorMessage {
		return
	}
	if err := m.store.SetStatus(ctx, job.ID, status, errorCode, errorMessage); err != nil {
		m.logger.Debug("job status transition rejected",
			logging.KeyJobID, job.ID, "from", string(job.Status), "to", string(status),
			logging.KeyError, err.Error())
		return
	}
	job.Status = status
	job.ErrorCode = errorCode
	job.ErrorMessage = errorMessage
	m.broker.Publish(Event{
		Type:         EventJobStatus,
		JobID:        job.ID,
		Status:       status,
		Label:        job.Label,
		ErrorCode:    Ptr(errorCode),
		ErrorMessage: Ptr(errorMessage),
	})
}

// fail marks a job as failed.
func (m *Manager) fail(ctx context.Context, job *Job, err error) {
	code := string(apperr.CodeOf(err))
	message := apperr.MessageOf(err)

	if setErr := m.store.SetStatus(ctx, job.ID, StatusFailed, code, message); setErr != nil {
		m.logger.Error("job could not be marked as failed",
			logging.KeyJobID, job.ID, logging.KeyError, setErr.Error())
	}
	if _, cancelErr := m.store.CancelPendingItems(ctx, job.ID); cancelErr != nil {
		m.logger.Error("pending items could not be cancelled",
			logging.KeyJobID, job.ID, logging.KeyError, cancelErr.Error())
	}
	m.releaseRun(job.ID)
	m.dropFinishedStaging(ctx, job.ID)

	m.logger.Error("job failed",
		logging.KeyJobID, job.ID, logging.KeyErrorCode, code, logging.KeyError, err.Error())
	m.broker.Publish(Event{
		Type: EventJobFailed, JobID: job.ID, Status: StatusFailed, Label: job.Label,
		ErrorCode: Ptr(code), ErrorMessage: Ptr(message),
	})
}

// updateItem applies an item update, using a background context so that a
// cancelled job can still record its final state.
func (m *Manager) updateItem(ctx context.Context, itemID string, update ItemUpdate) error {
	if ctx.Err() != nil {
		ctx = context.WithoutCancel(ctx)
	}
	return m.store.UpdateItem(ctx, itemID, update)
}

// publishItem announces an item state change.
func (m *Manager) publishItem(job Job, item Item, status ItemStatus, score float64, err error) {
	if m.workers != nil {
		if status.Terminal() || status == ItemRetryWait || status == ItemWaitingStorage || status == ItemWaitingSpace {
			m.workers.Clear(item.ID)
		} else {
			m.workers.RecordProgress(job, item, status, score)
		}
	}

	event := Event{
		Type:       EventItemStatus,
		JobID:      job.ID,
		Status:     job.Status,
		Label:      job.Label,
		ItemID:     item.ID,
		ItemStatus: status,
		Track:      item.Label,
		Current:    item.Position + 1,
		Total:      job.Total,
		MatchScore: score,
	}
	if err != nil {
		event.ErrorCode = Ptr(string(apperr.CodeOf(err)))
		event.ErrorMessage = Ptr(apperr.MessageOf(err))
	}
	m.broker.Publish(event)
}

// publishProgress announces download progress of a single track.
func (m *Manager) publishProgress(job Job, item Item, percent float64) {
	if m.workers != nil {
		m.workers.RecordProgress(job, item, ItemDownloading, percent)
	}

	m.broker.Publish(Event{
		Type:            EventJobProgress,
		JobID:           job.ID,
		Status:          StatusDownloading,
		Label:           job.Label,
		ItemID:          item.ID,
		ItemStatus:      ItemDownloading,
		Track:           item.Label,
		Current:         item.Position + 1,
		Total:           job.Total,
		DownloadPercent: percent,
	})
}

// MaxWorkerLimit is the most download workers the manager ever runs at once,
// in the fixed mode as well as in the automatic one.
const MaxWorkerLimit = 16

// minAutoWorkers is the fewest workers the automatic mode runs while media
// sessions are configured. A worker spends part of each track on matching,
// tagging and lyrics without holding a session, so a second worker keeps a
// single account busy.
const minAutoWorkers = 2

// MaxWorkers returns the configured fixed worker count (1 to MaxWorkerLimit).
// In the automatic mode it is the count used while no media session is
// configured; EffectiveWorkers says how many workers actually run.
func (m *Manager) MaxWorkers() int {
	w := int(m.maxWorkers.Load())
	if w < 1 {
		return 2
	}
	if w > MaxWorkerLimit {
		return MaxWorkerLimit
	}
	return w
}

// SetMaxWorkers updates the fixed worker count.
func (m *Manager) SetMaxWorkers(w int) {
	if w < 1 {
		w = 2
	}
	if w > MaxWorkerLimit {
		w = MaxWorkerLimit
	}
	m.maxWorkers.Store(int32(w))
	m.signal()
}

// AutoWorkers reports whether the worker count follows the media sessions.
func (m *Manager) AutoWorkers() bool { return m.autoWorkers.Load() }

// SetAutoWorkers switches between the automatic and the fixed worker count.
func (m *Manager) SetAutoWorkers(auto bool) {
	m.autoWorkers.Store(auto)
	m.signal()
}

// EffectiveWorkers returns how many workers the dispatcher may run now. In
// the fixed mode that is MaxWorkers. In the automatic mode it is one worker
// per download the media sessions can serve at once (WorkerCapacity), at
// least minAutoWorkers and at most MaxWorkerLimit, so every account that is
// added makes the queue faster. Without a configured session, or without a
// capacity source, the automatic mode falls back to MaxWorkers.
func (m *Manager) EffectiveWorkers() int {
	if !m.autoWorkers.Load() || m.workerCapacity == nil {
		return m.MaxWorkers()
	}
	capacity, configured := m.workerCapacity()
	if !configured {
		return m.MaxWorkers()
	}
	if capacity < minAutoWorkers {
		return minAutoWorkers
	}
	if capacity > MaxWorkerLimit {
		return MaxWorkerLimit
	}
	return capacity
}

// RateLimit returns the rate limit string (e.g. "5M" or "").
func (m *Manager) RateLimit() string {
	ptr := m.rateLimit.Load()
	if ptr == nil {
		return ""
	}
	return *ptr
}

// SetRateLimit updates the download bandwidth rate limit.
func (m *Manager) SetRateLimit(limit string) {
	m.rateLimit.Store(&limit)
	if rl, ok := m.downloader.(interface{ SetRateLimit(string) }); ok {
		rl.SetRateLimit(limit)
	}
}

// ScheduleEnabled reports whether the download time window is active.
func (m *Manager) ScheduleEnabled() bool {
	return m.scheduleEnabled.Load()
}

// SetScheduleEnabled updates whether the time window is active.
func (m *Manager) SetScheduleEnabled(enabled bool) {
	m.scheduleEnabled.Store(enabled)
	m.signal()
}

// ScheduleStart returns the window start time string (e.g. "22:00").
func (m *Manager) ScheduleStart() string {
	ptr := m.scheduleStart.Load()
	if ptr == nil {
		return "22:00"
	}
	return *ptr
}

// SetScheduleStart updates the window start time string.
func (m *Manager) SetScheduleStart(start string) {
	m.scheduleStart.Store(&start)
	m.signal()
}

// ScheduleEnd returns the window end time string (e.g. "06:00").
func (m *Manager) ScheduleEnd() string {
	ptr := m.scheduleEnd.Load()
	if ptr == nil {
		return "06:00"
	}
	return *ptr
}

// SetScheduleEnd updates the window end time string.
func (m *Manager) SetScheduleEnd(end string) {
	m.scheduleEnd.Store(&end)
	m.signal()
}

// ScheduleTimezone returns the configured timezone (e.g. "Europe/Berlin" or "").
func (m *Manager) ScheduleTimezone() string {
	ptr := m.scheduleTimezone.Load()
	if ptr == nil {
		return ""
	}
	return *ptr
}

// SetScheduleTimezone updates the configured timezone.
func (m *Manager) SetScheduleTimezone(tz string) {
	m.scheduleTimezone.Store(&tz)
	m.signal()
}

// SetNowFunc overrides the clock for testing.
func (m *Manager) SetNowFunc(fn func() time.Time) {
	m.nowFunc = fn
}

func (m *Manager) now() time.Time {
	if m.nowFunc != nil {
		return m.nowFunc()
	}
	return time.Now().UTC()
}

// isInsideDownloadWindow reports whether t falls inside the configured download window.
func (m *Manager) isInsideDownloadWindow(t time.Time) bool {
	if !m.scheduleEnabled.Load() {
		return true
	}
	startStr := m.ScheduleStart()
	endStr := m.ScheduleEnd()
	if startStr == "" || endStr == "" || startStr == endStr {
		return true
	}

	loc := time.Local
	if tz := m.ScheduleTimezone(); tz != "" {
		if l, err := time.LoadLocation(tz); err == nil {
			loc = l
		}
	}

	localTime := t.In(loc)
	curMin := localTime.Hour()*60 + localTime.Minute()

	startParts := strings.Split(startStr, ":")
	endParts := strings.Split(endStr, ":")
	if len(startParts) != 2 || len(endParts) != 2 {
		return true
	}
	startH, _ := strconv.Atoi(startParts[0])
	startM, _ := strconv.Atoi(startParts[1])
	endH, _ := strconv.Atoi(endParts[0])
	endM, _ := strconv.Atoi(endParts[1])

	startMin := startH*60 + startM
	endMin := endH*60 + endM

	if startMin < endMin {
		// e.g. 08:00 to 18:00
		return curMin >= startMin && curMin < endMin
	}
	// Overnight: e.g. 22:00 to 06:00
	return curMin >= startMin || curMin < endMin
}

// SetPriority updates a job's priority and publishes an event.
func (m *Manager) SetPriority(ctx context.Context, id string, priority Priority) (*Job, error) {
	if !priority.Valid() {
		return nil, apperr.Newf(apperr.CodeInvalidRequest, "Invalid priority %q.", priority)
	}
	priority = priority.Canonical()
	if err := m.store.SetPriority(ctx, id, priority); err != nil {
		return nil, err
	}
	job, err := m.store.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	m.broker.Publish(Event{
		Type: EventJobPriorityChanged, JobID: id, Status: job.Status, Label: job.Label, Priority: priority,
	})
	m.signal()
	return job, nil
}

// Pause pauses a job so no new items are claimed.
func (m *Manager) Pause(ctx context.Context, id string) (*Job, error) {
	if err := m.store.SetPaused(ctx, id, true); err != nil {
		return nil, err
	}
	job, err := m.store.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	pausedVal := true
	m.broker.Publish(Event{
		Type: EventJobPaused, JobID: id, Status: job.Status, Label: job.Label, Paused: &pausedVal,
	})
	return job, nil
}

// Resume resumes a paused job.
func (m *Manager) Resume(ctx context.Context, id string) (*Job, error) {
	if err := m.store.SetPaused(ctx, id, false); err != nil {
		return nil, err
	}
	job, err := m.store.Get(ctx, id)
	if err != nil {
		return nil, err
	}
	m.resumed(ctx, job)
	return job, nil
}

func (m *Manager) resumed(ctx context.Context, job *Job) {
	id := job.ID
	pausedVal := false
	m.broker.Publish(Event{
		Type: EventJobResumed, JobID: id, Status: job.Status, Label: job.Label, Paused: &pausedVal,
	})

	// A job paused before its tracks were discovered is skipped by startup
	// recovery, which only lists unpaused jobs. Without a resolve it would
	// stay queued with no items forever and keep blocking new enqueues of the
	// same target. resolve itself is a no-op for a job that already has items.
	if !job.Status.Terminal() && job.Total == 0 {
		if hasItems, err := m.store.HasItems(ctx, id); err == nil && !hasItems {
			m.registerRun(id)
			m.queueForResolve(id)
		}
	}

	m.signal()
}

// RetryFailed requeues all failed items of a job.
func (m *Manager) RetryFailed(ctx context.Context, id string) (*Job, int, int, error) {
	retried, skipped, err := m.store.ResetFailedItemsInJob(ctx, id)
	if err != nil {
		return nil, 0, 0, err
	}
	job, err := m.store.Get(ctx, id)
	if err != nil {
		return nil, 0, 0, err
	}
	m.broker.Publish(Event{
		Type: EventJobRetried, JobID: id, Status: job.Status, Label: job.Label,
	})
	m.signal()
	return job, retried, skipped, nil
}

// RetryItem requeues a single failed or retry_wait item.
func (m *Manager) RetryItem(ctx context.Context, jobID, itemID string) (*Item, error) {
	if err := m.store.ResetItemForRetry(ctx, jobID, itemID); err != nil {
		return nil, err
	}
	item, err := m.store.GetItem(ctx, itemID)
	if err != nil {
		return nil, err
	}
	job, err := m.store.Get(ctx, jobID)
	if err == nil {
		m.broker.Publish(Event{
			Type: EventItemStatus, JobID: jobID, ItemID: itemID, ItemStatus: ItemPending,
			Status: job.Status, Label: job.Label,
		})
	}
	m.signal()
	return item, nil
}

// WakeSessionWaiters resets the cooldown wait for items blocked by SESSION_UNAVAILABLE,
// clears the media cooldown, and signals the dispatcher.
func (m *Manager) WakeSessionWaiters(ctx context.Context) (int, error) {
	if m.cooldown != nil {
		m.cooldown.Clear("youtube")
	}
	// A recovered session ends a running provider pause the same way: the
	// next item probes instead of the whole queue starting at once.
	m.providerPauses().ProbeNow("youtube")
	count, err := m.store.WakeSessionWaiters(ctx)
	if err != nil {
		return 0, err
	}
	if count > 0 {
		m.logger.Info("woke session waiting items after session recovery", "count", count)
	}
	m.signal()
	return count, nil
}

// DeleteHistory removes completed/cancelled jobs older than the given cutoff.
func (m *Manager) DeleteHistory(ctx context.Context, olderThanDays int, statuses []Status) (int, int, error) {
	if olderThanDays < 7 {
		return 0, 0, apperr.New(apperr.CodeInvalidRequest, "older_than_days must be at least 7.")
	}
	cutoff := m.now().Add(-time.Duration(olderThanDays) * 24 * time.Hour)
	return m.store.DeleteHistory(ctx, cutoff, statuses)
}

// EnqueueReleaseWithPriority queues a release download with a specified priority.
func (m *Manager) EnqueueReleaseWithPriority(ctx context.Context, provider, releaseID, artistName string, priority Priority) (bool, error) {
	// Keep the non-terminal check and create indivisible inside this process.
	// The server has a single Manager, so concurrent manual/scheduled syncs for
	// the same target cannot pass the check together.
	m.enqueueTargetMu.Lock()
	defer m.enqueueTargetMu.Unlock()

	if exists, err := m.HasUnfinishedJob(ctx, TypeRelease, releaseID); err != nil || exists {
		return false, err
	}
	skipExisting := true
	subOrigin := OriginSubscription
	_, err := m.Enqueue(ctx, Request{
		Type:             TypeRelease,
		MetadataProvider: provider,
		TargetID:         releaseID,
		Label:            artistName,
		Options: RequestOptions{
			Priority:     &priority,
			SkipExisting: &skipExisting,
			Origin:       &subOrigin,
		},
	})
	if err != nil {
		return false, err
	}
	return true, nil
}

// EnqueueCopies queues a copies-only release job: it places copies of the
// recordings the library already holds on the release and downloads nothing.
// Like a subscription's release job it is not queued while another job for
// the release is unfinished; that job decides about the same recordings.
// It is started by a user, so it carries the manual origin. It runs at the
// highest priority: the queue is strictly ordered by priority, so behind a
// backlog of subscription downloads (high priority) a normal job would not
// start for hours, although a copy takes about a second and asks no provider.
// The whole backfill is over in minutes and delays the downloads by that much.
func (m *Manager) EnqueueCopies(ctx context.Context, metadataProvider, releaseID, label string) (bool, error) {
	m.enqueueTargetMu.Lock()
	defer m.enqueueTargetMu.Unlock()

	if exists, err := m.HasUnfinishedJob(ctx, TypeRelease, releaseID); err != nil || exists {
		return false, err
	}
	priority := PriorityVeryHigh
	origin := OriginManual
	_, err := m.Enqueue(ctx, Request{
		Type:             TypeRelease,
		MetadataProvider: metadataProvider,
		TargetID:         releaseID,
		Label:            label,
		Options: RequestOptions{
			Priority:   &priority,
			Origin:     &origin,
			CopiesOnly: true,
		},
	})
	if err != nil {
		return false, err
	}
	return true, nil
}

// GetQueueSummary calculates and returns the current queue metrics, throughput, ETA, active workers, and next-up jobs.
func (m *Manager) GetQueueSummary(ctx context.Context) (*QueueSummary, error) {
	counts, err := m.store.QueueCounts(ctx)
	if err != nil {
		return nil, apperr.Wrap(apperr.CodeInternal, "failed to get queue counts", err)
	}

	nextJobs, err := m.store.NextUpJobs(ctx, 5)
	if err != nil {
		m.logger.Warn("failed to get next up jobs for queue summary", logging.KeyError, err.Error())
		nextJobs = []NextUpJob{}
	}
	if nextJobs == nil {
		nextJobs = []NextUpJob{}
	}

	runtime := m.RuntimeSnapshot(ctx)
	activeWorkers, storageHealthy, isPaused := runtime.Workers, runtime.Healthy, runtime.Paused
	var etaSec *int64
	var confidence, etaText string
	var throughput float64

	pauses := runtime.Pauses

	if isPaused {
		confidence = "paused"
		etaText = "Queue pausiert"
	} else {
		etaSec, confidence, etaText, throughput = CalculateETA(
			counts.RunnableItems,
			counts.RetryWaitItems,
			counts.ActiveItems,
			counts.PausedJobs,
			counts.CompletedLast1h,
			counts.CompletedLast6h,
			storageHealthy,
		)
		// A provider pause is the reason open work does not move; an
		// estimate from the throughput before the block would be wrong. A
		// missing library still takes precedence: it holds everything.
		if len(pauses) > 0 && storageHealthy && counts.RunnableItems > 0 {
			etaSec, throughput = nil, 0
			confidence = "provider_paused"
			etaText = runtime.PauseText
		}
	}

	return &QueueSummary{
		ActiveItems:            counts.ActiveItems,
		RemainingItems:         counts.RunnableItems,
		PausedJobs:             counts.PausedJobs,
		RetryWaitItems:         counts.RetryWaitItems,
		CompletedLastHour:      counts.CompletedLast1h,
		ThroughputItemsPerHour: throughput,
		ETASeconds:             etaSec,
		ETAConfidence:          confidence,
		ETAText:                etaText,
		TotalRelevant:          counts.TotalRelevant,
		CompletedRelevant:      counts.CompletedRelevant,
		TotalJobs:              counts.TotalJobs,
		ActiveJobs:             counts.ActiveJobs,
		QueuedJobs:             counts.QueuedJobs,
		DoneJobs:               counts.DoneJobs,
		FailedJobs:             counts.FailedJobs,
		StorageHealthy:         storageHealthy,
		Current:                activeWorkers,
		Next:                   nextJobs,
		ProviderPauses:         pauses,
		BlockedFailedItems:     counts.BlockedFailedItems,
	}, nil
}

// displayLocation is the time zone pause times are shown in: the download
// schedule's zone when one is set, otherwise the server's.
func (m *Manager) displayLocation() *time.Location {
	if tz := m.ScheduleTimezone(); tz != "" {
		if loc, err := time.LoadLocation(tz); err == nil {
			return loc
		}
	}
	return time.Local
}

func ptr[T any](value T) *T { return &value }

// QueueRuntime exposes only state held by the scheduler process.
type QueueRuntime struct {
	Workers      []ActiveWorkerPreview `json:"current"`
	Healthy      bool                  `json:"storage_healthy"`
	Paused       bool                  `json:"paused"`
	Pauses       []ProviderPause       `json:"provider_pauses"`
	PauseText    string                `json:"pause_text"`
	BlockedCodes []string              `json:"blocked_codes"`
}

func (m *Manager) RuntimeSnapshot(ctx context.Context) QueueRuntime {
	activeWorkers := make([]ActiveWorkerPreview, 0)
	if m.workers != nil {
		activeWorkers = m.workers.List()
	}

	storageHealthy := true
	if m.library != nil && m.library.Guard() != nil && !m.allowOfflineStaging.Load() {
		storageHealthy = m.library.Guard().CheckHealth(ctx, false).Status == storage.HealthHealthy
	}

	isPaused := m.QueuePaused()
	pauses := m.providerPauseViews(ctx)
	text := ""
	if len(pauses) > 0 {
		text = providerPauseETAText(pauses[0], m.displayLocation(), m.now())
	}
	return QueueRuntime{Workers: activeWorkers, Healthy: storageHealthy, Paused: isPaused, Pauses: pauses, PauseText: text, BlockedCodes: BlockedFailureFilter().Codes}
}
