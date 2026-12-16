package handlers

import (
	"context"
	"net/http"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/api/middleware"
	"ytdm/backend/internal/api/response"
	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/auth"
	"ytdm/backend/internal/jobs"
)

// RequireJobManager guards every change under /jobs. The router puts it on the
// whole group of mutating job routes, so a new route there is covered without
// anybody remembering it:
//
//   - A route with a job id ({id}) passes for the job's creator and for
//     administrators and answers 403 FORBIDDEN to everybody else. An unknown
//     id stays 404 JOB_NOT_FOUND.
//   - A route without a job id acts on the queue as a whole and passes for
//     administrators only.
//
// The decision is read from the database in one statement, with the job's
// owner and the account's role as they are at that moment, not from the role
// the session was loaded with or from a job read earlier. A job's owner is set
// once on creation and can only turn empty when the account is deleted.
func (h *Handlers) RequireJobManager(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		user := middleware.UserFromContext(r.Context())
		if user == nil || !user.Enabled {
			response.Fail(w, r, apperr.CodeUnauthenticated, "Authentifizierung erforderlich.")
			return
		}
		jobID := chi.URLParam(r, "id")
		if jobID == "" {
			if user.Role != auth.RoleAdmin {
				response.Fail(w, r, apperr.CodeForbidden, "Administratorrechte erforderlich.")
				return
			}
			next.ServeHTTP(w, r)
			return
		}
		access, err := h.deps.Jobs.Access(r.Context(), jobID, user.ID)
		if err != nil {
			response.Error(w, r, err)
			return
		}
		if !access.CanManage() {
			response.Fail(w, r, apperr.CodeForbidden,
				"Diesen Auftrag dürfen nur die Person, die ihn angelegt hat, und Administratoren ändern.")
			return
		}
		next.ServeHTTP(w, r)
	})
}

// jobView is a job as the API reports it to one signed-in account.
//
// Everybody may read every job; the flags tell the client whether the caller
// may change it and whether it is their own. The creator's name goes to
// administrators only. The creator's id never leaves the server
// (jobs.Job.CreatedBy is not serialised).
type jobView struct {
	jobs.Job
	// CanManage reports that the caller may pause, resume, reprioritise,
	// retry or cancel the job. It is a hint for the client; the server
	// checks every change again (RequireJobManager).
	CanManage bool `json:"can_manage"`
	// Own reports that the caller queued the job.
	Own bool `json:"own"`
	// CreatedByName is the creator's display name, for administrators only.
	// It is absent for jobs without an owner and for plain users.
	CreatedByName string `json:"created_by_name,omitempty"`
}

// jobViews turns jobs into what the signed-in account may see of them.
func (h *Handlers) jobViews(ctx context.Context, list []jobs.Job) []jobView {
	user := middleware.UserFromContext(ctx)
	admin := user != nil && user.Role == auth.RoleAdmin
	var names map[string]string
	if admin {
		// A missing name is no reason to fail the whole list: the job is
		// still shown, only without its creator.
		names, _ = h.deps.Jobs.CreatorNames(ctx, list)
	}
	out := make([]jobView, len(list))
	for i, job := range list {
		own := user != nil && job.CreatedBy != "" && job.CreatedBy == user.ID
		out[i] = jobView{Job: job, CanManage: admin || own, Own: own}
		if admin {
			out[i].CreatedByName = names[job.CreatedBy]
		}
	}
	return out
}

// jobViewOf is jobViews for a single job. A nil job stays nil.
func (h *Handlers) jobViewOf(ctx context.Context, job *jobs.Job) *jobView {
	if job == nil {
		return nil
	}
	view := h.jobViews(ctx, []jobs.Job{*job})[0]
	return &view
}

// requestCreator is the account a new job is recorded for: the signed-in user,
// never a value from the request body.
func requestCreator(r *http.Request) string {
	if user := middleware.UserFromContext(r.Context()); user != nil {
		return user.ID
	}
	return ""
}
