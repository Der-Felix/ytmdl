package jobs

import (
	"context"

	"sync/atomic"

	"ytdm/backend/internal/apperr"
)

// Who may change a job, and how many jobs one user may have waiting.
//
// A job remembers the account that queued it (Job.CreatedBy). A plain user may
// change only the jobs they queued; jobs of other users, jobs without an owner
// and the queue as a whole are for administrators. Everybody may read every
// job.

const (
	// DefaultMaxWaitingJobsPerUser is the limit of waiting jobs per plain
	// user when neither the environment nor a saved setting chooses one.
	DefaultMaxWaitingJobsPerUser = 50
	// MaxWaitingJobsLimit is the highest limit that can be configured. 0
	// turns the limit off.
	MaxWaitingJobsLimit = 1000
)

// Access is what one account may do with one job.
type Access struct {
	// Owner reports that the account queued the job.
	Owner bool
	// Admin reports that the account is an administrator right now.
	Admin bool
}

// CanManage reports whether the account may change the job: pause, resume,
// reprioritise, retry or cancel it.
func (a Access) CanManage() bool { return a.Owner || a.Admin }

// WaitingLimitError is the answer to a new job of a user who already has limit
// jobs waiting. The message names the limit and what frees a place.
func WaitingLimitError(limit int) error {
	return apperr.Newf(apperr.CodeJobLimitReached,
		"Du hast bereits %d wartende Aufträge, mehr sind pro Benutzer nicht erlaubt. "+
			"Als wartend zählt jeder nicht abgeschlossene Auftrag, an dem gerade kein Download läuft, "+
			"und jeder pausierte. Warte, bis einige fertig sind, oder brich wartende Aufträge ab.", limit)
}

// waitingLimit holds the configured limit of waiting jobs per user.
type waitingLimit struct{ value atomic.Int32 }

func (w *waitingLimit) get() int { return int(w.value.Load()) }

func (w *waitingLimit) set(limit int) {
	if limit < 0 {
		limit = 0
	}
	if limit > MaxWaitingJobsLimit {
		limit = MaxWaitingJobsLimit
	}
	w.value.Store(int32(limit))
}

// MaxWaitingJobsPerUser returns how many waiting jobs one plain user may have;
// 0 means no limit.
func (m *Manager) MaxWaitingJobsPerUser() int { return m.waitingLimit.get() }

// SetMaxWaitingJobsPerUser changes the limit of waiting jobs per plain user. It
// applies to the next enqueue; jobs already queued stay.
func (m *Manager) SetMaxWaitingJobsPerUser(limit int) { m.waitingLimit.set(limit) }

// Access answers what the account userID may do with the job. The answer comes
// from the database in one statement, with the job's owner and the account's
// role as they are now, not as a session or an earlier read saw them.
func (m *Manager) Access(ctx context.Context, jobID, userID string) (Access, error) {
	return m.store.Access(ctx, jobID, userID)
}

// CreatorNames maps the creators of the given jobs to the name an
// administrator sees. Jobs without an owner are left out.
func (m *Manager) CreatorNames(ctx context.Context, list []Job) (map[string]string, error) {
	seen := make(map[string]struct{}, len(list))
	ids := make([]string, 0, len(list))
	for _, job := range list {
		if job.CreatedBy == "" {
			continue
		}
		if _, ok := seen[job.CreatedBy]; ok {
			continue
		}
		seen[job.CreatedBy] = struct{}{}
		ids = append(ids, job.CreatedBy)
	}
	if len(ids) == 0 {
		return map[string]string{}, nil
	}
	return m.store.CreatorNames(ctx, ids)
}
