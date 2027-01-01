package handlers

import (
	"net/http"
	"strconv"
	"strings"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/api/response"
	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/jobs"
)

// ListJobs answers GET /jobs.
func (h *Handlers) ListJobs(w http.ResponseWriter, r *http.Request) {
	limit, offset, err := pagination(r, 50, 200)
	if err != nil {
		response.Error(w, r, err)
		return
	}

	filter := jobs.ListFilter{Limit: limit, Offset: offset}
	filter.View = jobs.ListView(queryString(r, "view"))
	if !filter.View.Valid() {
		response.Fail(w, r, apperr.CodeInvalidRequest, "The view filter is not a known job group.")
		return
	}
	if raw := queryString(r, "status"); raw != "" {
		status := jobs.Status(raw)
		if !status.Valid() {
			response.Fail(w, r, apperr.CodeInvalidRequest, "The status filter is not a known job status.")
			return
		}
		filter.Status = status
	}
	if raw := queryString(r, "type"); raw != "" {
		jobType := jobs.Type(raw)
		if !jobType.Valid() {
			response.Fail(w, r, apperr.CodeInvalidRequest, "The type filter is not a known job type.")
			return
		}
		filter.Type = jobType
	}
	if raw := queryString(r, "priority"); raw != "" {
		priority := jobs.Priority(raw)
		if !priority.Valid() {
			response.Fail(w, r, apperr.CodeInvalidRequest, "The priority filter is not a known priority.")
			return
		}
		filter.Priority = priority
	}

	list, total, err := h.deps.Jobs.List(r.Context(), filter)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.List(w, h.jobViews(r.Context(), list), response.Meta{Count: len(list), Total: total, Limit: limit, Offset: offset})
}

// JobQueueSummary answers GET /jobs/summary.
func (h *Handlers) JobQueueSummary(w http.ResponseWriter, r *http.Request) {
	summary, err := h.deps.Jobs.GetQueueSummary(r.Context())
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, summary)
}

// GetJob answers GET /jobs/{id}, including the item list and the summary.
func (h *Handlers) GetJob(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")

	job, err := h.deps.Jobs.Get(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	items, err := h.deps.Jobs.Items(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}

	response.Data(w, http.StatusOK, map[string]any{
		"job":     h.jobViewOf(r.Context(), job),
		"items":   items,
		"summary": job.Summary(),
	})
}

// UpdateJobRequest carries fields for PATCH /jobs/{id}.
type UpdateJobRequest struct {
	Priority *jobs.Priority `json:"priority"`
	Paused   *bool          `json:"paused"`
}

// UpdateJob answers PATCH /jobs/{id}.
func (h *Handlers) UpdateJob(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")

	var req UpdateJobRequest
	if err := decodeJSON(r, &req); err != nil {
		response.Error(w, r, err)
		return
	}

	if req.Priority == nil && req.Paused == nil {
		response.Fail(w, r, apperr.CodeInvalidRequest, "The request changes no field.")
		return
	}

	var job *jobs.Job
	var err error

	if req.Priority != nil {
		job, err = h.deps.Jobs.SetPriority(r.Context(), id, *req.Priority)
		if err != nil {
			response.Error(w, r, err)
			return
		}
	}

	if req.Paused != nil {
		if *req.Paused {
			job, err = h.deps.Jobs.Pause(r.Context(), id)
		} else {
			job, err = h.deps.Jobs.Resume(r.Context(), id)
		}
		if err != nil {
			response.Error(w, r, err)
			return
		}
	}

	response.Data(w, http.StatusOK, h.jobViewOf(r.Context(), job))
}

// PauseJob answers POST /jobs/{id}/pause.
func (h *Handlers) PauseJob(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	job, err := h.deps.Jobs.Pause(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, h.jobViewOf(r.Context(), job))
}

// ResumeJob answers POST /jobs/{id}/resume.
func (h *Handlers) ResumeJob(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	job, err := h.deps.Jobs.Resume(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, h.jobViewOf(r.Context(), job))
}

// RetryFailedJob answers POST /jobs/{id}/retry-failed.
func (h *Handlers) RetryFailedJob(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	job, retried, skipped, err := h.deps.Jobs.RetryFailed(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, map[string]any{
		"job":     h.jobViewOf(r.Context(), job),
		"retried": retried,
		"skipped": skipped,
	})
}

// RetryBlockedRequest carries the optional fields of POST /jobs/retry-blocked.
type RetryBlockedRequest struct {
	// IncludeZeroScoreMatches also requeues MATCH_FAILED items whose best
	// candidate scored 0.0, which a blocked extraction used to produce.
	IncludeZeroScoreMatches bool `json:"include_zero_score_matches"`
	// IncludeNoAudioFormats also requeues TRACK_NOT_FOUND items without a
	// usable audio format, which a yt-dlp unable to solve the player
	// challenges produced for every track.
	IncludeNoAudioFormats bool `json:"include_no_audio_formats"`
}

// RetryBlockedFailures answers POST /jobs/retry-blocked: every item that
// failed for good because a provider blocked the server, or yt-dlp could not
// extract, goes back into the queue, across all jobs. The body is optional.
func (h *Handlers) RetryBlockedFailures(w http.ResponseWriter, r *http.Request) {
	var req RetryBlockedRequest
	if r.ContentLength != 0 {
		if err := decodeJSON(r, &req); err != nil {
			response.Error(w, r, err)
			return
		}
	}
	result, err := h.deps.Jobs.RetryBlockedFailures(r.Context(), jobs.RetryBlockedOptions{
		ZeroScoreMatches: req.IncludeZeroScoreMatches,
		NoAudioFormats:   req.IncludeNoAudioFormats,
	})
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, result)
}

// ProbeProvider answers POST /jobs/provider-pause/probe: a running provider
// pause ends now and a single item probes whether the block is over.
func (h *Handlers) ProbeProvider(w http.ResponseWriter, r *http.Request) {
	ended := h.deps.Jobs.ProbeProviderNow()
	summary, err := h.deps.Jobs.GetQueueSummary(r.Context())
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, map[string]any{
		"pause_ended": ended,
		"summary":     summary,
	})
}

// RetryJobItem answers POST /jobs/{id}/items/{item_id}/retry. The job id is
// named {id} like on every other job route, so that RequireJobManager finds it.
func (h *Handlers) RetryJobItem(w http.ResponseWriter, r *http.Request) {
	jobID := chi.URLParam(r, "id")
	itemID := chi.URLParam(r, "item_id")

	item, err := h.deps.Jobs.RetryItem(r.Context(), jobID, itemID)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, item)
}

// CancelJob answers DELETE /jobs/{id}. The job is cancelled, not deleted: its
// history stays readable.
func (h *Handlers) CancelJob(w http.ResponseWriter, r *http.Request) {
	job, err := h.deps.Jobs.Cancel(r.Context(), chi.URLParam(r, "id"))
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, h.jobViewOf(r.Context(), job))
}

// DeleteJobHistoryRequest carries options for DELETE /jobs/history.
type DeleteJobHistoryRequest struct {
	OlderThanDays int           `json:"older_than_days"`
	Statuses      []jobs.Status `json:"statuses"`
}

// DeleteJobHistory answers DELETE /jobs/history (Admin only).
func (h *Handlers) DeleteJobHistory(w http.ResponseWriter, r *http.Request) {
	days := 30
	var req DeleteJobHistoryRequest
	if r.Body != nil && r.ContentLength > 0 {
		if err := decodeJSON(r, &req); err != nil {
			response.Error(w, r, err)
			return
		}
	}
	if req.OlderThanDays > 0 {
		if req.OlderThanDays < 7 {
			response.Fail(w, r, apperr.CodeInvalidRequest, "older_than_days must be at least 7.")
			return
		}
		days = req.OlderThanDays
	}

	if raw := queryString(r, "older_than_days"); raw != "" {
		if d, err := strconv.Atoi(raw); err == nil && d >= 7 {
			days = d
		} else if err != nil || d < 7 {
			response.Fail(w, r, apperr.CodeInvalidRequest, "older_than_days must be at least 7.")
			return
		}
	}

	statuses := []jobs.Status{jobs.StatusCompleted, jobs.StatusCancelled}
	if len(req.Statuses) > 0 {
		statuses = req.Statuses
	} else if rawStatuses := queryString(r, "statuses"); rawStatuses != "" {
		parts := strings.Split(rawStatuses, ",")
		statuses = make([]jobs.Status, 0, len(parts))
		for _, p := range parts {
			s := jobs.Status(strings.TrimSpace(p))
			if s == jobs.StatusCompleted || s == jobs.StatusCancelled || s == jobs.StatusFailed {
				statuses = append(statuses, s)
			}
		}
	}

	deletedJobs, deletedItems, err := h.deps.Jobs.DeleteHistory(r.Context(), days, statuses)
	if err != nil {
		response.Error(w, r, err)
		return
	}

	response.Data(w, http.StatusOK, map[string]any{
		"deleted_jobs":  deletedJobs,
		"deleted_items": deletedItems,
	})
}

// JobRuntime keeps the worker state local to the dispatcher during migration.
func (h *Handlers) JobRuntime(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	response.OK(w, r, h.deps.Jobs.RuntimeSnapshot(r.Context()))
}

// JobAdmission supplies the current dispatcher configuration for the Rust writer.
func (h *Handlers) JobAdmission(w http.ResponseWriter, r *http.Request) {
	w.Header().Set("Cache-Control", "no-store")
	response.OK(w, r, h.deps.Jobs.Admission())
}
