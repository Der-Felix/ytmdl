package mediasession

import (
	"context"
	"log/slog"
	"sort"
	"strings"
	"sync"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/provider"
)

// SessionView is the sanitized public/admin DTO for a media session.
// Sensitive fields such as CookieRef, raw cookie contents, filesystem paths,
// auth headers, and stderr are NEVER exposed.
type SessionView struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	// Account labels the account the session belongs to (usually its e-mail
	// address); empty when none was given. Admin-supplied, never verified.
	Account           string          `json:"account"`
	ProviderFamily    provider.Family `json:"provider_family"`
	Enabled           bool            `json:"enabled"`
	HealthStatus      HealthStatus    `json:"health_status"`
	HasCredentials    bool            `json:"has_credentials"`
	InUse             bool            `json:"in_use"`
	CooldownUntil     *time.Time      `json:"cooldown_until,omitempty"`
	LastUsedAt        *time.Time      `json:"last_used_at,omitempty"`
	LastSuccessAt     *time.Time      `json:"last_success_at,omitempty"`
	LastFailureAt     *time.Time      `json:"last_failure_at,omitempty"`
	LastFailureReason string          `json:"last_failure_reason,omitempty"`
	// LastProbeFailure is the failure category of the last explicit probe
	// (for example NO_USABLE_AUDIO_FORMATS) when that probe did not prove the
	// session healthy, and LastProbeAt when it ran. A probe that found
	// metadata but no audio does not change the session's health - the
	// session is not at fault - so without these the row would only say
	// "unknown". Process memory: empty after a restart.
	LastProbeFailure string     `json:"last_probe_failure,omitempty"`
	LastProbeAt      *time.Time `json:"last_probe_at,omitempty"`
	// LastProbeOK is true when the last explicit probe found metadata and
	// audio formats. It does not make the session healthy - only a verified
	// download does - but lets the UI say the test passed. Process memory.
	LastProbeOK bool `json:"last_probe_ok,omitempty"`
	CreatedAt        time.Time  `json:"created_at"`
	UpdatedAt        time.Time  `json:"updated_at"`
}

// probeOutcome is what the last explicit probe of a session found.
type probeOutcome struct {
	category string
	ok       bool
	at       time.Time
}

// CreateSessionRequest encapsulates fields accepted when creating a new session.
type CreateSessionRequest struct {
	Name           string          `json:"name"`
	Account        string          `json:"account"`
	ProviderFamily provider.Family `json:"provider_family"`
	Enabled        *bool           `json:"enabled"`
}

// UpdateSessionRequest encapsulates mutable administrative fields. A nil
// field is left unchanged; an empty account clears the label.
type UpdateSessionRequest struct {
	Name    *string `json:"name"`
	Account *string `json:"account"`
	Enabled *bool   `json:"enabled"`
}

// SessionMetadata holds the administrator-managed fields of a session.
type SessionMetadata struct {
	Name    string
	Account string
	Enabled bool
}

// Repository defines database operations required by the media session service.
type Repository interface {
	ListSessions(ctx context.Context, filter Filter) ([]Session, error)
	GetSession(ctx context.Context, id string) (*Session, error)
	CreateSession(ctx context.Context, s *Session) error
	UpdateSessionMetadata(ctx context.Context, id string, meta SessionMetadata) (*Session, error)
	UpdateCookieRef(ctx context.Context, id string, cookieRef string) (*Session, error)
	UpdateHealth(ctx context.Context, id string, params HealthUpdate) (*Session, error)
	DeleteSession(ctx context.Context, id string) error
}

// ServiceOptions bundles dependencies for the media session administration service.
type ServiceOptions struct {
	Repo          Repository
	Storage       *CookieStorage
	Pool          *SessionPool
	LegacyAdapter *LegacyAdapter
	Prober        Prober
	Logger        *slog.Logger
}

// Service coordinates administrative operations on media sessions.
type Service struct {
	repo          Repository
	storage       *CookieStorage
	pool          *SessionPool
	legacyAdapter *LegacyAdapter
	prober        Prober
	logger        *slog.Logger

	probeMu         sync.Mutex
	lastProbe       map[string]time.Time
	probeOutcomes   map[string]probeOutcome
	recoveryHandler func(ctx context.Context)
}

// SetRecoveryHandler installs an optional callback invoked when a session
// is confirmed to have recovered its health (e.g. successful cookie upload or real media recovery).
func (s *Service) SetRecoveryHandler(fn func(ctx context.Context)) {
	s.recoveryHandler = fn
	if s.pool != nil {
		s.pool.SetRecoveryHandler(fn)
	}
}

func (s *Service) notifyRecovery(ctx context.Context) {
	if s.pool != nil && s.pool.IsPlatformCooling() {
		// Platform-wide failure is actively cooling. Cookie replacement
		// alone does not prove platform media recovery; do NOT clear
		// platform failure and do NOT trigger a waiter wake storm.
		return
	}
	if s.recoveryHandler != nil {
		s.recoveryHandler(ctx)
	}
}

// NewService creates a new media session administrative service.
func NewService(opts ServiceOptions) *Service {
	logger := opts.Logger
	if logger == nil {
		logger = slog.Default()
	}
	return &Service{
		repo:          opts.Repo,
		storage:       opts.Storage,
		pool:          opts.Pool,
		legacyAdapter: opts.LegacyAdapter,
		prober:        opts.Prober,
		logger:        logger,
		lastProbe:     make(map[string]time.Time),
		probeOutcomes: make(map[string]probeOutcome),
	}
}

// recordProbeOutcome remembers what an explicit probe found, for the view.
func (s *Service) recordProbeOutcome(sessionID string, res *ProbeResult) {
	s.probeMu.Lock()
	defer s.probeMu.Unlock()
	if s.probeOutcomes == nil {
		s.probeOutcomes = make(map[string]probeOutcome)
	}
	if res != nil && res.Status == HealthHealthy && res.MetadataOK && res.UsableAudioFormats {
		s.probeOutcomes[sessionID] = probeOutcome{ok: true, at: res.TestedAt}
		return
	}
	if res == nil || res.Status == HealthHealthy || res.FailureCategory == "" {
		delete(s.probeOutcomes, sessionID)
		return
	}
	s.probeOutcomes[sessionID] = probeOutcome{category: res.FailureCategory, at: res.TestedAt}
}

// withProbeOutcome adds the last probe's failure to a view.
func (s *Service) withProbeOutcome(view SessionView) SessionView {
	s.probeMu.Lock()
	outcome, ok := s.probeOutcomes[view.ID]
	s.probeMu.Unlock()
	if ok {
		at := outcome.at
		view.LastProbeFailure = outcome.category
		view.LastProbeOK = outcome.ok
		view.LastProbeAt = &at
	}
	return view
}

// ListSessions returns a deterministically ordered list of all media sessions.
// Ordering: enabled first, then case-insensitive name ascending, then ID ascending.
func (s *Service) ListSessions(ctx context.Context) ([]SessionView, error) {
	views := []SessionView{}

	if s.repo != nil {
		sessions, err := s.repo.ListSessions(ctx, Filter{})
		if err != nil {
			return nil, err
		}
		for _, sess := range sessions {
			views = append(views, s.sessionToView(&sess))
		}
	}

	if s.legacyAdapter != nil && s.legacyAdapter.IsConfigured() {
		views = append(views, s.legacyToView())
	}

	sort.Slice(views, func(i, j int) bool {
		if views[i].Enabled != views[j].Enabled {
			return views[i].Enabled
		}
		nameI := strings.ToLower(views[i].Name)
		nameJ := strings.ToLower(views[j].Name)
		if nameI != nameJ {
			return nameI < nameJ
		}
		return views[i].ID < views[j].ID
	})

	return views, nil
}

// GetSession retrieves a single session view by ID.
func (s *Service) GetSession(ctx context.Context, id string) (*SessionView, error) {
	if id == LegacySessionID {
		if s.legacyAdapter == nil || !s.legacyAdapter.IsConfigured() {
			return nil, apperr.Newf(apperr.CodeSessionNotFound, "Media session %q was not found.", id)
		}
		view := s.legacyToView()
		return &view, nil
	}

	if s.repo == nil {
		return nil, apperr.Newf(apperr.CodeSessionNotFound, "Media session %q was not found.", id)
	}

	sess, err := s.repo.GetSession(ctx, id)
	if err != nil {
		return nil, err
	}
	view := s.sessionToView(sess)
	return &view, nil
}

// CreateSession creates metadata for a new media session.
// Initial health is UNKNOWN and has_credentials is false until credentials are provided.
func (s *Service) CreateSession(ctx context.Context, req CreateSessionRequest) (*SessionView, error) {
	name := strings.TrimSpace(req.Name)
	if name == "" {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Session name must not be empty.")
	}

	family := req.ProviderFamily
	if strings.TrimSpace(string(family)) == "" {
		family = provider.FamilyYouTube
	}
	if family != provider.FamilyYouTube {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Invalid provider family.")
	}

	account, err := NormalizeAccount(req.Account)
	if err != nil {
		return nil, err
	}

	enabled := true
	if req.Enabled != nil {
		enabled = *req.Enabled
	}

	sess := &Session{
		Name:           name,
		Account:        account,
		ProviderFamily: family,
		Enabled:        enabled,
		HealthStatus:   HealthUnknown,
		CookieRef:      "",
	}

	if s.repo == nil {
		return nil, apperr.New(apperr.CodeInternal, "Database repository not configured.")
	}

	if err := s.repo.CreateSession(ctx, sess); err != nil {
		return nil, err
	}

	if s.pool != nil {
		s.pool.UpsertSession(sess)
	}

	s.logger.Info("media session created",
		"session_id", sess.ID,
		"name", sess.Name,
		"provider_family", sess.ProviderFamily,
		"enabled", sess.Enabled,
		"account_set", sess.Account != "",
	)

	view := s.sessionToView(sess)
	return &view, nil
}

// UploadCookies installs or replaces Netscape cookies for a session.
// Returns 409 Conflict if the session is currently in active data-plane use.
// On replacement, validates candidate with probe before promoting; previous credentials remain intact on failure.
func (s *Service) UploadCookies(ctx context.Context, id string, content []byte) (*SessionView, *ProbeResult, error) {
	return s.UploadCookiesForAccount(ctx, id, content, nil)
}

// UploadCookiesForAccount is UploadCookies with the account label of the
// upload form. A non-nil account is what the administrator chose and wins
// over the file: a value sets the label, an empty value clears it. A nil
// account (no form field) takes the label from a "# YTMDL-Account: ..."
// comment line of the file, if it has one; without one the session keeps its
// label. The label is only written once the cookies were accepted.
func (s *Service) UploadCookiesForAccount(ctx context.Context, id string, content []byte, account *string) (*SessionView, *ProbeResult, error) {
	if id == LegacySessionID {
		return nil, nil, apperr.New(apperr.CodeInvalidRequest, "Legacy session cookies are managed externally via environment configuration and cannot be modified through the admin API.")
	}

	explicit := account != nil
	var label string
	if explicit {
		normalized, err := NormalizeAccount(*account)
		if err != nil {
			return nil, nil, err
		}
		label = normalized
	}

	if s.repo == nil {
		return nil, nil, apperr.New(apperr.CodeInternal, "Database repository not configured.")
	}

	sess, err := s.repo.GetSession(ctx, id)
	if err != nil {
		return nil, nil, err
	}

	// In-use guard: reject mutation while session is actively performing downloads
	if s.pool != nil && s.pool.IsInUse(id) {
		return nil, nil, apperr.New(apperr.CodeSessionInUse, "Media session is currently in use by an active download operation.")
	}

	// Netscape structural validation: bounds, record structure, no NUL bytes, no secret echoing
	if err := ValidateNetscapeCookies(content); err != nil {
		return nil, nil, err
	}
	if !explicit {
		label = AccountFromCookies(content)
	}

	if s.storage == nil {
		return nil, nil, apperr.New(apperr.CodeStorageUnavailable, "Cookie storage not configured.")
	}

	hasExistingCredentials := s.storage.HasCookie(sess.CookieRef)

	if !hasExistingCredentials {
		// INITIAL UPLOAD: atomic store without assuming HEALTHY
		cookieRef, err := s.storage.Store(sess.ID, content)
		if err != nil {
			return nil, nil, err
		}

		updated, err := s.repo.UpdateCookieRef(ctx, sess.ID, cookieRef)
		if err != nil {
			// Compensation: delete stored file to prevent DB/file inconsistency
			_ = s.storage.Delete(cookieRef)
			return nil, nil, err
		}
		updated = s.applyUploadedAccount(ctx, updated, label, explicit)

		if s.pool != nil {
			s.pool.UpsertSession(updated)
		}

		s.logger.Info("media session cookies installed", "session_id", sess.ID)
		view := s.sessionToView(updated)
		return &view, nil, nil
	}

	// REPLACEMENT: isolate candidate in temporary file, run probe, promote only if healthy
	candidatePath, cleanup, err := s.storage.SaveCandidate(sess.ID, content)
	if err != nil {
		return nil, nil, err
	}
	defer cleanup()

	var probeRes *ProbeResult
	if s.prober != nil {
		var probeErr error
		probeRes, probeErr = s.prober.Probe(ctx, sess.ID, candidatePath)
		if probeErr != nil || probeRes == nil || probeRes.Status != HealthHealthy {
			// Old cookie file remains completely untouched!
			return nil, probeRes, apperr.Wrap(apperr.CodeSessionAuthFailed, "Replacement cookie credentials failed verification probe; previous credentials preserved.", probeErr)
		}
	}

	// The probe took time. A download that started meanwhile runs on the old
	// cookie file and writes its cookie jar back to that path when it ends,
	// which would overwrite the new credentials. The in-use check is therefore
	// repeated right before the file is replaced.
	if s.pool != nil && s.pool.IsInUse(id) {
		return nil, probeRes, apperr.New(apperr.CodeSessionInUse, "Media session is currently in use by an active download operation.")
	}

	// Candidate probe succeeded: promote candidate atomically over old file
	cookieRef, err := s.storage.PromoteCandidate(sess.ID, candidatePath)
	if err != nil {
		return nil, nil, err
	}

	healthUpdate := HealthUpdate{
		HealthStatus:        HealthUnknown,
		ConsecutiveFailures: 0,
		LastUsedAt:          sess.LastUsedAt,
		LastSuccessAt:       sess.LastSuccessAt,
		LastFailureAt:       sess.LastFailureAt,
		LastFailureReason:   sess.LastFailureReason,
		CooldownUntil:       nil,
	}

	updated, err := s.repo.UpdateHealth(ctx, sess.ID, healthUpdate)
	if err != nil {
		return nil, nil, err
	}

	if updated.CookieRef != cookieRef {
		refreshed, err := s.repo.UpdateCookieRef(ctx, sess.ID, cookieRef)
		if err != nil {
			return nil, nil, err
		}
		updated = refreshed
	}
	updated = s.applyUploadedAccount(ctx, updated, label, explicit)

	if s.pool != nil {
		s.pool.UpsertSession(updated)
	}

	s.logger.Info("media session cookies replaced", "session_id", sess.ID)
	s.notifyRecovery(ctx)
	view := s.sessionToView(updated)
	return &view, probeRes, nil
}

// ProbeSession executes an explicit administrator probe against a session.
// Enforces endpoint debounce protection. The yt-dlp adapter applies global
// and per-session process-start admission at the actual execution boundary.
func (s *Service) ProbeSession(ctx context.Context, id string) (*ProbeResult, *SessionView, error) {
	var cookiePath string
	var sessID string

	if id == LegacySessionID {
		if s.legacyAdapter == nil || !s.legacyAdapter.IsConfigured() {
			return nil, nil, apperr.Newf(apperr.CodeSessionNotFound, "Media session %q was not found or unconfigured.", id)
		}
		cookiePath = s.legacyAdapter.CookiePath()
		sessID = LegacySessionID
	} else {
		if s.repo == nil {
			return nil, nil, apperr.New(apperr.CodeInternal, "Database repository not configured.")
		}
		sess, err := s.repo.GetSession(ctx, id)
		if err != nil {
			return nil, nil, err
		}
		if s.storage == nil || !s.storage.HasCookie(sess.CookieRef) {
			return nil, nil, apperr.New(apperr.CodeInvalidRequest, "Cannot probe session without credentials.")
		}
		resolved, err := s.storage.ResolvePath(sess.CookieRef)
		if err != nil {
			return nil, nil, err
		}
		cookiePath = resolved
		sessID = sess.ID
	}

	// Debounce check: prevent rapid repeated button clicks per session
	s.probeMu.Lock()
	last, ok := s.lastProbe[sessID]
	if ok && time.Since(last) < 2*time.Second {
		s.probeMu.Unlock()
		return nil, nil, apperr.New(apperr.CodeRateLimited, "A probe for this session was recently executed. Please wait a moment before trying again.")
	}
	s.lastProbe[sessID] = time.Now()
	s.probeMu.Unlock()

	if s.prober == nil {
		return nil, nil, apperr.New(apperr.CodeToolUnavailable, "Session prober is not configured.")
	}

	res, probeErr := s.prober.Probe(ctx, sessID, cookiePath)
	if res == nil {
		// A prober that cannot run returns no result at all.
		if probeErr == nil {
			probeErr = apperr.New(apperr.CodeToolUnavailable, "Session prober returned no result.")
		}
		return nil, nil, probeErr
	}
	now := time.Now().UTC()
	if s.pool != nil {
		now = s.pool.Now()
	}

	// Record outcome in runtime pool and update database
	// NOTE: A metadata-only probe success does NOT prove media acquisition health.
	// It must NOT clear protection cooldowns, erase failure history, mark the session
	// HealthHealthy, or wake media waiters.
	// Only confirmed probe failures update session health state.
	if probeErr != nil || (res != nil && res.Status != HealthHealthy) {
		if s.pool != nil {
			errToRecord := probeErr
			if errToRecord == nil && res != nil {
				switch res.Status {
				case HealthBotChallenge:
					errToRecord = apperr.New(apperr.CodeSessionBotChallenge, res.FailureCategory)
				case HealthRateLimited:
					errToRecord = apperr.New(apperr.CodeSessionRateLimited, res.FailureCategory)
				case HealthAuthFailed:
					errToRecord = apperr.New(apperr.CodeSessionAuthFailed, res.FailureCategory)
				default:
					errToRecord = apperr.New(apperr.CodeMediaVerifyFailed, "probe failed")
				}
			} else if errToRecord == nil {
				errToRecord = apperr.New(apperr.CodeMediaVerifyFailed, "probe failed")
			}
			s.pool.RecordFailure(ctx, sessID, errToRecord, now)
		}
	}

	s.recordProbeOutcome(sessID, res)
	s.logger.Info("media session probe executed",
		"session_id", sessID,
		"status", res.Status,
		"metadata_ok", res.MetadataOK,
		"usable_audio_formats", res.UsableAudioFormats,
		"failure_category", res.FailureCategory,
	)

	// Fetch updated session view
	view, _ := s.GetSession(ctx, id)
	return res, view, nil
}

// UpdateSession modifies metadata (name, enabled) for a session.
// Changing enabled immediately excludes the session from new leases without aborting active in-flight operations.
func (s *Service) UpdateSession(ctx context.Context, id string, req UpdateSessionRequest) (*SessionView, error) {
	if id == LegacySessionID {
		return nil, apperr.New(apperr.CodeInvalidRequest, "Legacy session metadata cannot be modified.")
	}

	if s.repo == nil {
		return nil, apperr.New(apperr.CodeInternal, "Database repository not configured.")
	}

	sess, err := s.repo.GetSession(ctx, id)
	if err != nil {
		return nil, err
	}

	meta := SessionMetadata{Name: sess.Name, Account: sess.Account, Enabled: sess.Enabled}
	if req.Name != nil {
		// Same rule as on create: a name is required.
		meta.Name = strings.TrimSpace(*req.Name)
		if meta.Name == "" {
			return nil, apperr.New(apperr.CodeInvalidRequest, "Session name must not be empty.")
		}
	}
	if req.Account != nil {
		account, err := NormalizeAccount(*req.Account)
		if err != nil {
			return nil, err
		}
		meta.Account = account
	}
	if req.Enabled != nil {
		meta.Enabled = *req.Enabled
	}

	updated, err := s.repo.UpdateSessionMetadata(ctx, id, meta)
	if err != nil {
		return nil, err
	}

	if s.pool != nil {
		s.pool.UpsertSession(updated)
	}

	s.logger.Info("media session metadata updated",
		"session_id", id,
		"name", updated.Name,
		"enabled", updated.Enabled,
		"account_set", updated.Account != "",
	)

	view := s.sessionToView(updated)
	return &view, nil
}

// applyUploadedAccount stores the account label of an accepted cookie upload:
// an explicit label (also an empty one) always, one from the file only when
// the file named an account.
// The cookies are already in place, so a failure to store the label is
// logged and the session returned as it is.
func (s *Service) applyUploadedAccount(ctx context.Context, sess *Session, account string, explicit bool) *Session {
	if sess == nil || account == sess.Account || (account == "" && !explicit) {
		return sess
	}
	updated, err := s.repo.UpdateSessionMetadata(ctx, sess.ID, SessionMetadata{Name: sess.Name, Account: account, Enabled: sess.Enabled})
	if err != nil {
		s.logger.Warn("media session account label not stored after cookie upload", "session_id", sess.ID, "error", err)
		return sess
	}
	return updated
}

// DeleteSession safely deletes a media session.
// Rejects deletion with 409 Conflict if the session is currently in active data-plane use.
func (s *Service) DeleteSession(ctx context.Context, id string) error {
	if id == LegacySessionID {
		return apperr.New(apperr.CodeInvalidRequest, "Legacy session cannot be deleted through the admin API.")
	}

	if s.repo == nil {
		return apperr.New(apperr.CodeInternal, "Database repository not configured.")
	}

	sess, err := s.repo.GetSession(ctx, id)
	if err != nil {
		return err
	}

	// In-use guard: reject deletion while session is actively performing downloads
	if s.pool != nil && s.pool.IsInUse(id) {
		return apperr.New(apperr.CodeSessionInUse, "Media session is currently in use by an active download operation.")
	}

	// Delete from DB first
	if err := s.repo.DeleteSession(ctx, id); err != nil {
		return err
	}

	// Remove from runtime pool
	if s.pool != nil {
		s.pool.RemoveSession(id)
	}

	// Delete backing cookie file if present
	if s.storage != nil && sess.CookieRef != "" {
		_ = s.storage.Delete(sess.CookieRef)
	}

	s.logger.Info("media session deleted", "session_id", id)
	return nil
}

func (s *Service) sessionToView(sess *Session) SessionView {
	hasCreds := false
	if s.storage != nil && sess.CookieRef != "" {
		hasCreds = s.storage.HasCookie(sess.CookieRef)
	}

	inUse := false
	if s.pool != nil {
		inUse = s.pool.IsInUse(sess.ID)
	}

	// The pool records every use and success in memory but writes the row only
	// on a status change or once a minute, so the row can lag behind. Show the
	// newer of the two.
	lastUsed, lastSuccess := sess.LastUsedAt, sess.LastSuccessAt
	if s.pool != nil {
		if rs := s.pool.GetSession(sess.ID); rs != nil {
			live := rs.Session()
			lastUsed = laterTime(lastUsed, live.LastUsedAt)
			lastSuccess = laterTime(lastSuccess, live.LastSuccessAt)
		}
	}

	return s.withProbeOutcome(SessionView{
		ID:                sess.ID,
		Name:              sess.Name,
		Account:           sess.Account,
		ProviderFamily:    sess.ProviderFamily,
		Enabled:           sess.Enabled,
		HealthStatus:      sess.HealthStatus,
		HasCredentials:    hasCreds,
		InUse:             inUse,
		CooldownUntil:     sess.CooldownUntil,
		LastUsedAt:        lastUsed,
		LastSuccessAt:     lastSuccess,
		LastFailureAt:     sess.LastFailureAt,
		LastFailureReason: sanitizeFailureReasonStr(sess.LastFailureReason),
		CreatedAt:         sess.CreatedAt,
		UpdatedAt:         sess.UpdatedAt,
	})
}

// laterTime returns the later of two optional timestamps.
func laterTime(a, b *time.Time) *time.Time {
	switch {
	case a == nil:
		return b
	case b == nil:
		return a
	case b.After(*a):
		return b
	}
	return a
}

func (s *Service) legacyToView() SessionView {
	hasCreds := false
	if s.legacyAdapter != nil {
		hasCreds = s.legacyAdapter.IsConfigured()
	}

	inUse := false
	health := HealthUnknown
	if s.pool != nil {
		inUse = s.pool.IsInUse(LegacySessionID)
		if rs := s.pool.GetSession(LegacySessionID); rs != nil {
			health = rs.Session().HealthStatus
		}
	}

	now := time.Now().UTC()
	return s.withProbeOutcome(SessionView{
		ID:             LegacySessionID,
		Name:           "Legacy Cookie File",
		ProviderFamily: provider.FamilyYouTube,
		Enabled:        true,
		HealthStatus:   health,
		HasCredentials: hasCreds,
		InUse:          inUse,
		CreatedAt:      now,
		UpdatedAt:      now,
	})
}

func sanitizeFailureReasonStr(reason string) string {
	if reason == "" {
		return ""
	}
	lower := strings.ToLower(reason)
	switch {
	case strings.Contains(lower, "rate limit") || strings.Contains(lower, "rate-limit") || strings.Contains(lower, "429"):
		return "Session rate limited by provider"
	case strings.Contains(lower, "bot"):
		return "Session encountered bot challenge"
	case strings.Contains(lower, "auth") || strings.Contains(lower, "login") || strings.Contains(lower, "cookie"):
		return "Session authentication expired or failed"
	default:
		return "Provider failure"
	}
}
