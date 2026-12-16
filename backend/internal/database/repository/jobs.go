package repository

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"strconv"
	"strings"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/database"
	"ytdm/backend/internal/jobs"
	"ytdm/backend/internal/music"
)

// Jobs persists jobs and their items.
type Jobs struct {
	db *database.DB
}

// NewJobs returns a job repository.
func NewJobs(db *database.DB) *Jobs { return &Jobs{db: db} }

const jobColumns = `id, type, status, label, metadata_provider, media_provider, target_id,
	options_json, total, completed, failed, skipped, error_code, error_message,
	created_at, updated_at, started_at, finished_at, priority, paused, created_by`

func scanJob(scan func(dest ...any) error) (jobs.Job, error) {
	var (
		j            jobs.Job
		jobType      string
		status       string
		optionsJSON  string
		startedAt    sql.NullTime
		finishedAt   sql.NullTime
		priorityRank int
		paused       bool
		createdBy    sql.NullString
	)
	err := scan(&j.ID, &jobType, &status, &j.Label, &j.MetadataProvider, &j.MediaProvider,
		&j.TargetID, &optionsJSON, &j.Total, &j.Completed, &j.Failed, &j.Skipped,
		&j.ErrorCode, &j.ErrorMessage, &j.CreatedAt, &j.UpdatedAt, &startedAt, &finishedAt,
		&priorityRank, &paused, &createdBy)
	if err != nil {
		return jobs.Job{}, err
	}
	j.CreatedBy = createdBy.String
	j.Type = jobs.Type(jobType)
	j.Status = jobs.Status(status)
	j.Priority = jobs.PriorityFromRank(priorityRank)
	j.Paused = paused
	if err := json.Unmarshal([]byte(optionsJSON), &j.Options); err != nil {
		j.Options = jobs.DefaultOptions()
	}
	j.CreatedAt = j.CreatedAt.UTC()
	j.UpdatedAt = j.UpdatedAt.UTC()
	j.StartedAt = timePtr(startedAt)
	j.FinishedAt = timePtr(finishedAt)
	return j, nil
}

// Create stores a new job.
func (r *Jobs) Create(ctx context.Context, job *jobs.Job) error {
	return insertJob(ctx, r.db, job)
}

// CreateOwned stores a job that job.CreatedBy queued and enforces the limit of
// waiting jobs per user (see jobs.Store). The account row is locked FOR NO KEY
// UPDATE for the count and the insert: two requests of the same user queue up
// behind each other, requests of different users do not, and the foreign key
// checks of other writes (which take FOR KEY SHARE) are not blocked. The role
// is read under the same lock, so a user made administrator or plain user a
// moment ago is counted by the role they have now.
func (r *Jobs) CreateOwned(ctx context.Context, job *jobs.Job, maxWaiting int) error {
	if job.CreatedBy == "" {
		return r.Create(ctx, job)
	}
	return r.db.WithTx(ctx, func(tx *sql.Tx) error {
		var role string
		err := tx.QueryRowContext(ctx,
			`SELECT role FROM users WHERE id = $1 AND enabled FOR NO KEY UPDATE`, job.CreatedBy).Scan(&role)
		if err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				return apperr.New(apperr.CodeUnauthenticated, "Authentifizierung erforderlich.")
			}
			return wrapDB("lock job creator", err)
		}
		if role != roleAdmin && maxWaiting > 0 {
			var waiting int
			if err := tx.QueryRowContext(ctx, countWaitingJobsSQL, job.CreatedBy).Scan(&waiting); err != nil {
				return wrapDB("count waiting jobs", err)
			}
			if waiting >= maxWaiting {
				return jobs.WaitingLimitError(maxWaiting)
			}
		}
		return insertJob(ctx, tx, job)
	})
}

// countWaitingJobsSQL counts a user's waiting jobs for the limit per user.
//
// It is written as an exclusion, so that a waiting state added later counts by
// default. Not counted are finished jobs and jobs a worker is on right now: a
// job with a track in one of the item states a worker or the finaliser holds
// while it processes it (matching, downloading, tagging, finalizing). The job's
// own status is not used for that: it is derived from its items only when the
// dispatcher looks at the job, and right after resolving it reads "matching"
// although no track has started. Items left in such a state by a crash are
// reset on start-up, so the jobs left out are bounded by the workers and the
// single finalisation slot. A paused job counts even while a track still runs.
//
// The literal states keep the partial index idx_jobs_created_by_unfinished
// usable; idx_job_items_job_status serves the item check.
const countWaitingJobsSQL = `
	SELECT count(*) FROM jobs j
	WHERE j.created_by = $1
	  AND j.status NOT IN ('completed', 'failed', 'cancelled')
	  AND (j.paused OR NOT EXISTS (
		SELECT 1 FROM job_items i
		WHERE i.job_id = j.id
		  AND i.status IN ('matching', 'downloading', 'tagging', 'finalizing')))`

// roleAdmin is the stored role of an administrator (auth.RoleAdmin).
const roleAdmin = "admin"

func insertJob(ctx context.Context, db executor, job *jobs.Job) error {
	if job.ID == "" {
		job.ID = music.NewID()
	}
	if job.Priority == "" {
		job.Priority = jobs.PriorityNormal
	}
	now := time.Now().UTC()
	job.CreatedAt, job.UpdatedAt = now, now

	options, err := json.Marshal(job.Options)
	if err != nil {
		return apperr.Wrap(apperr.CodeInternal, "The job options could not be encoded.", err)
	}

	_, err = db.ExecContext(ctx, `
		INSERT INTO jobs (id, type, status, label, metadata_provider, media_provider, target_id,
			options_json, total, completed, failed, skipped, error_code, error_message,
			created_at, updated_at, started_at, finished_at, priority, paused, created_by)
		VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $15, $16, $17, $18, $19, $20)`,
		job.ID, string(job.Type), string(job.Status), job.Label, job.MetadataProvider,
		job.MediaProvider, job.TargetID, string(options), job.Total, job.Completed,
		job.Failed, job.Skipped, job.ErrorCode, job.ErrorMessage,
		now, nullTime(job.StartedAt), nullTime(job.FinishedAt),
		job.Priority.Rank(), job.Paused, nullString(job.CreatedBy))
	if err != nil {
		return wrapDB("create job", err)
	}
	return nil
}

// Access answers what the account userID may do with the job. Owner and role
// are read in one statement from the rows as they are now. A disabled or
// deleted account may do nothing.
func (r *Jobs) Access(ctx context.Context, jobID, userID string) (jobs.Access, error) {
	var access jobs.Access
	err := r.db.QueryRowContext(ctx, `
		SELECT
			COALESCE(u.id IS NOT NULL AND j.created_by = u.id, false),
			COALESCE(u.role = $3, false)
		FROM jobs j
		LEFT JOIN users u ON u.id = $2 AND u.enabled
		WHERE j.id = $1`, jobID, userID, roleAdmin).Scan(&access.Owner, &access.Admin)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return jobs.Access{}, apperr.Newf(apperr.CodeJobNotFound, "Job %q does not exist.", jobID)
		}
		return jobs.Access{}, wrapDB("read job access", err)
	}
	return access, nil
}

// CreatorNames maps account ids to their display name, or the username where
// none is set.
func (r *Jobs) CreatorNames(ctx context.Context, userIDs []string) (map[string]string, error) {
	names := make(map[string]string, len(userIDs))
	if len(userIDs) == 0 {
		return names, nil
	}
	rows, err := r.db.QueryContext(ctx, `
		SELECT id, COALESCE(NULLIF(display_name, ''), username)
		FROM users WHERE id = ANY($1)`, userIDs)
	if err != nil {
		return nil, wrapDB("read job creators", err)
	}
	defer rows.Close()
	for rows.Next() {
		var id, name string
		if err := rows.Scan(&id, &name); err != nil {
			return nil, wrapDB("scan job creator", err)
		}
		names[id] = name
	}
	if err := rows.Err(); err != nil {
		return nil, wrapDB("read job creators", err)
	}
	return names, nil
}

// Get loads a job by id, deriving live progress counters from job_items if present.
func (r *Jobs) Get(ctx context.Context, id string) (*jobs.Job, error) {
	query := `
		SELECT
			j.id, j.type, j.status, j.label, j.metadata_provider, j.media_provider, j.target_id,
			j.options_json,
			CASE WHEN counts.total_count IS NOT NULL AND counts.total_count > 0 THEN counts.total_count ELSE j.total END,
			COALESCE(counts.completed_count, j.completed),
			COALESCE(counts.failed_count, j.failed),
			COALESCE(counts.skipped_count, j.skipped),
			j.error_code, j.error_message,
			j.created_at, j.updated_at, j.started_at, j.finished_at, j.priority, j.paused, j.created_by
		FROM jobs j
		LEFT JOIN (
			SELECT
				job_id,
				count(*) AS total_count,
				count(*) FILTER (WHERE status = $2) AS completed_count,
				count(*) FILTER (WHERE status = $3) AS failed_count,
				count(*) FILTER (WHERE status = $4) AS skipped_count
			FROM job_items
			WHERE job_id = $1
			GROUP BY job_id
		) counts ON counts.job_id = j.id
		WHERE j.id = $1`

	row := r.db.QueryRowContext(ctx, query, id,
		string(jobs.ItemCompleted), string(jobs.ItemFailed), string(jobs.ItemSkipped))
	job, err := scanJob(row.Scan)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil, apperr.Newf(apperr.CodeJobNotFound, "Job %q does not exist.", id)
		}
		return nil, wrapDB("get job", err)
	}
	return &job, nil
}

// List returns jobs newest first with total matching count and live progress counters.
func (r *Jobs) List(ctx context.Context, filter jobs.ListFilter) ([]jobs.Job, int, error) {
	limit := clampLimit(filter.Limit, 25, 100)
	offset := clampOffset(filter.Offset)

	var (
		whereClauses []string
		args         []any
		argIdx       = 1
	)
	if !filter.View.Valid() {
		return nil, 0, apperr.New(apperr.CodeInvalidRequest, "The view filter is not a known job group.")
	}
	// These fixed groups match QueueSummary's global counts. Apply them to
	// both COUNT and the paged SELECT so tabs cannot hide matches on other pages.
	switch filter.View {
	case "active":
		whereClauses = append(whereClauses, "status NOT IN ('completed', 'cancelled', 'failed', 'queued')")
	case "queued":
		whereClauses = append(whereClauses, "status = 'queued'")
	case "paused":
		whereClauses = append(whereClauses, "paused AND status NOT IN ('completed', 'cancelled', 'failed')")
	case "done":
		whereClauses = append(whereClauses, "status IN ('completed', 'cancelled')")
	case "failed":
		whereClauses = append(whereClauses, "status = 'failed'")
	}

	if filter.Status != "" {
		whereClauses = append(whereClauses, "status = $"+strconv.Itoa(argIdx))
		args = append(args, string(filter.Status))
		argIdx++
	}
	if filter.Type != "" {
		whereClauses = append(whereClauses, "type = $"+strconv.Itoa(argIdx))
		args = append(args, string(filter.Type))
		argIdx++
	}
	if filter.Priority != "" {
		whereClauses = append(whereClauses, "priority = $"+strconv.Itoa(argIdx))
		args = append(args, filter.Priority.Rank())
		argIdx++
	}

	whereSQL := ""
	if len(whereClauses) > 0 {
		whereSQL = " WHERE " + strings.Join(whereClauses, " AND ")
	}

	var total int
	countSQL := "SELECT COUNT(*) FROM jobs" + whereSQL
	if err := r.db.QueryRowContext(ctx, countSQL, args...).Scan(&total); err != nil {
		return nil, 0, wrapDB("count jobs", err)
	}

	limitArg := "$" + strconv.Itoa(argIdx)
	offsetArg := "$" + strconv.Itoa(argIdx+1)
	statusCompletedArg := "$" + strconv.Itoa(argIdx+2)
	statusFailedArg := "$" + strconv.Itoa(argIdx+3)
	statusSkippedArg := "$" + strconv.Itoa(argIdx+4)

	selectSQL := `
		WITH paged_jobs AS (
			SELECT ` + jobColumns + ` FROM jobs` + whereSQL + `
			ORDER BY created_at DESC, id DESC LIMIT ` + limitArg + ` OFFSET ` + offsetArg + `
		)
		SELECT
			j.id, j.type, j.status, j.label, j.metadata_provider, j.media_provider, j.target_id,
			j.options_json,
			CASE WHEN counts.total_count IS NOT NULL AND counts.total_count > 0 THEN counts.total_count ELSE j.total END,
			COALESCE(counts.completed_count, j.completed),
			COALESCE(counts.failed_count, j.failed),
			COALESCE(counts.skipped_count, j.skipped),
			j.error_code, j.error_message,
			j.created_at, j.updated_at, j.started_at, j.finished_at, j.priority, j.paused, j.created_by
		FROM paged_jobs j
		LEFT JOIN (
			SELECT
				job_id,
				count(*) AS total_count,
				count(*) FILTER (WHERE status = ` + statusCompletedArg + `) AS completed_count,
				count(*) FILTER (WHERE status = ` + statusFailedArg + `) AS failed_count,
				count(*) FILTER (WHERE status = ` + statusSkippedArg + `) AS skipped_count
			FROM job_items
			WHERE job_id IN (SELECT id FROM paged_jobs)
			GROUP BY job_id
		) counts ON counts.job_id = j.id
		ORDER BY j.created_at DESC, j.id DESC`

	pageArgs := append(args, limit, offset,
		string(jobs.ItemCompleted), string(jobs.ItemFailed), string(jobs.ItemSkipped))

	rows, err := r.db.QueryContext(ctx, selectSQL, pageArgs...)
	if err != nil {
		return nil, 0, wrapDB("list jobs", err)
	}
	defer rows.Close()

	list, err := collectJobs(rows, "list jobs")
	if err != nil {
		return nil, 0, err
	}
	return list, total, nil
}

// ListUnfinished returns every job that has not reached a terminal state and is not paused.
func (r *Jobs) ListUnfinished(ctx context.Context) ([]jobs.Job, error) {
	rows, err := r.db.QueryContext(ctx, `SELECT `+jobColumns+`
		FROM jobs WHERE status NOT IN ($1, $2, $3) AND NOT paused ORDER BY priority DESC, created_at ASC, id ASC`,
		string(jobs.StatusCompleted), string(jobs.StatusFailed), string(jobs.StatusCancelled))
	if err != nil {
		return nil, wrapDB("list unfinished jobs", err)
	}
	defer rows.Close()

	return collectJobs(rows, "list unfinished jobs")
}

// HasNonTerminalJob reports whether any queued, active, paused, or waiting job
// already covers the target. Pausing affects dispatch only; it must not remove
// a job from enqueue deduplication.
func (r *Jobs) HasNonTerminalJob(ctx context.Context, jobType jobs.Type, targetID string) (bool, error) {
	var exists bool
	err := r.db.QueryRowContext(ctx, `SELECT EXISTS (
		SELECT 1 FROM jobs
		WHERE type = $1 AND target_id = $2
		  AND status NOT IN ($3, $4, $5)
	)`, string(jobType), targetID,
		string(jobs.StatusCompleted), string(jobs.StatusFailed), string(jobs.StatusCancelled)).Scan(&exists)
	if err != nil {
		return false, wrapDB("check non-terminal job", err)
	}
	return exists, nil
}

func collectJobs(rows *sql.Rows, operation string) ([]jobs.Job, error) {
	out := make([]jobs.Job, 0, 16)
	for rows.Next() {
		job, err := scanJob(rows.Scan)
		if err != nil {
			return nil, wrapDB("scan job", err)
		}
		out = append(out, job)
	}
	if err := rows.Err(); err != nil {
		return nil, wrapDB(operation, err)
	}
	return out, nil
}

// SetStatus moves a job into a new state. The transition is validated against
// the state machine; an illegal move is rejected instead of silently applied.
//
// The row is locked while the current state is read, so that a cancellation and
// a worker's progress update cannot both act on the same stale status and undo
// each other.
func (r *Jobs) SetStatus(ctx context.Context, id string, status jobs.Status, errorCode, errorMessage string) error {
	return r.db.WithTx(ctx, func(tx *sql.Tx) error {
		var current string
		err := tx.QueryRowContext(ctx, `SELECT status FROM jobs WHERE id = $1 FOR UPDATE`, id).Scan(&current)
		if err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				return apperr.Newf(apperr.CodeJobNotFound, "Job %q does not exist.", id)
			}
			return wrapDB("read job status", err)
		}
		from := jobs.Status(current)
		if !from.CanTransitionTo(status) {
			return apperr.Newf(apperr.CodeInvalidRequest,
				"A job cannot move from %q to %q.", from, status)
		}

		now := time.Now().UTC()
		var startedAt any
		if from == jobs.StatusQueued && status != jobs.StatusQueued {
			startedAt = now
		}
		var finishedAt any
		if status.Terminal() {
			finishedAt = now
		}

		_, err = tx.ExecContext(ctx, `
			UPDATE jobs SET
				status        = $1,
				error_code    = $2,
				error_message = $3,
				updated_at    = $4,
				started_at    = COALESCE(started_at, $5),
				finished_at   = COALESCE($6, finished_at)
			WHERE id = $7`,
			string(status), errorCode, errorMessage, now, startedAt, finishedAt, id)
		if err != nil {
			return wrapDB("update job status", err)
		}
		return nil
	})
}

// SetLabel stores the human readable name a job got while it was resolved.
// Until the catalogue is read the label is only the target id, which is what a
// client would otherwise keep showing for the whole run.
func (r *Jobs) SetLabel(ctx context.Context, id, label string) error {
	_, err := r.db.ExecContext(ctx,
		`UPDATE jobs SET label = $1, updated_at = $2 WHERE id = $3`,
		label, time.Now().UTC(), id)
	if err != nil {
		return wrapDB("set job label", err)
	}
	return nil
}

// SetTotal records how many items a job contains.
func (r *Jobs) SetTotal(ctx context.Context, id string, total int) error {
	_, err := r.db.ExecContext(ctx,
		`UPDATE jobs SET total = $1, updated_at = $2 WHERE id = $3`,
		total, time.Now().UTC(), id)
	if err != nil {
		return wrapDB("set job total", err)
	}
	return nil
}

// RefreshCounters recomputes the completed, failed and skipped counters from
// the item table and returns the updated job. Recomputing and reading back in
// one statement keeps the returned counters consistent with the row that was
// just written, even when several workers finish at the same moment.
func (r *Jobs) RefreshCounters(ctx context.Context, id string) (*jobs.Job, error) {
	row := r.db.QueryRowContext(ctx, `
		UPDATE jobs SET
			completed  = counts.completed_count,
			failed     = counts.failed_count,
			skipped    = counts.skipped_count,
			updated_at = $2
		FROM (
			SELECT
				count(*) FILTER (WHERE status = $3) AS completed_count,
				count(*) FILTER (WHERE status = $4) AS failed_count,
				count(*) FILTER (WHERE status = $5) AS skipped_count
			FROM job_items WHERE job_id = $1
		) AS counts
		WHERE jobs.id = $1
		RETURNING `+jobColumns,
		id, time.Now().UTC(),
		string(jobs.ItemCompleted), string(jobs.ItemFailed), string(jobs.ItemSkipped))

	job, err := scanJob(row.Scan)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil, apperr.Newf(apperr.CodeJobNotFound, "Job %q does not exist.", id)
		}
		return nil, wrapDB("refresh job counters", err)
	}
	return &job, nil
}

const itemColumns = `id, job_id, position, status, track_id, track_json, label,
	media_provider, media_id, media_url, match_score, file_id, attempts,
	max_attempts, next_retry_at, staging_relpath, staged_size, staged_sha256,
	error_code, error_message, created_at, updated_at, started_at, finished_at`

func scanItem(scan func(dest ...any) error) (jobs.Item, error) {
	var (
		it          jobs.Item
		status      string
		trackID     sql.NullString
		trackJSON   string
		fileID      sql.NullString
		nextRetryAt sql.NullTime
		startedAt   sql.NullTime
		finishedAt  sql.NullTime
	)
	err := scan(&it.ID, &it.JobID, &it.Position, &status, &trackID, &trackJSON, &it.Label,
		&it.MediaProvider, &it.MediaID, &it.MediaURL, &it.MatchScore, &fileID, &it.Attempts,
		&it.MaxAttempts, &nextRetryAt, &it.StagingRelPath, &it.StagedSize, &it.StagedSHA256,
		&it.ErrorCode, &it.ErrorMessage, &it.CreatedAt, &it.UpdatedAt, &startedAt, &finishedAt)
	if err != nil {
		return jobs.Item{}, err
	}
	it.Status = jobs.ItemStatus(status)
	it.TrackID = stringOf(trackID)
	it.FileID = stringOf(fileID)
	if nextRetryAt.Valid {
		t := nextRetryAt.Time.UTC()
		it.NextRetryAt = &t
	}
	if err := json.Unmarshal([]byte(trackJSON), &it.Track); err != nil {
		return jobs.Item{}, apperr.Wrap(apperr.CodeInternal, "The stored track could not be decoded.", err)
	}
	it.CreatedAt = it.CreatedAt.UTC()
	it.UpdatedAt = it.UpdatedAt.UTC()
	it.StartedAt = timePtr(startedAt)
	it.FinishedAt = timePtr(finishedAt)
	return it, nil
}

// AddItems stores the items of a job in one transaction and updates the total,
// so that a job never has a partially written item list.
func (r *Jobs) AddItems(ctx context.Context, jobID string, items []jobs.Item) error {
	if len(items) == 0 {
		return r.SetTotal(ctx, jobID, 0)
	}
	now := time.Now().UTC()

	return r.db.WithTx(ctx, func(tx *sql.Tx) error {
		stmt, err := tx.PrepareContext(ctx, `
			INSERT INTO job_items (id, job_id, position, status, track_id, track_json, label,
				media_provider, media_id, media_url, match_score, file_id, attempts,
				max_attempts, next_retry_at, staging_relpath, staged_size, staged_sha256,
				error_code, error_message, created_at, updated_at)
			VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $21)`)
		if err != nil {
			return wrapDB("prepare item insert", err)
		}
		defer stmt.Close()

		for i := range items {
			item := &items[i]
			if item.ID == "" {
				item.ID = music.NewID()
			}
			item.JobID = jobID
			if item.Status == "" {
				item.Status = jobs.ItemPending
			}
			if item.MaxAttempts <= 0 {
				item.MaxAttempts = 5
			}
			trackJSON, err := json.Marshal(item.Track)
			if err != nil {
				return apperr.Wrap(apperr.CodeInternal, "The track could not be encoded.", err)
			}
			if _, err := stmt.ExecContext(ctx,
				item.ID, jobID, item.Position, string(item.Status), nullString(item.TrackID),
				string(trackJSON), item.Label, item.MediaProvider, item.MediaID, item.MediaURL,
				item.MatchScore, nullString(item.FileID), item.Attempts,
				item.MaxAttempts, nullTime(item.NextRetryAt), item.StagingRelPath, item.StagedSize, item.StagedSHA256,
				item.ErrorCode, item.ErrorMessage, now); err != nil {
				return wrapDB("insert job item", err)
			}
		}

		if _, err := tx.ExecContext(ctx,
			`UPDATE jobs SET total = $1, updated_at = $2 WHERE id = $3`,
			len(items), now, jobID); err != nil {
			return wrapDB("update job total", err)
		}
		return nil
	})
}

// ListItems returns the items of a job in processing order.
func (r *Jobs) ListItems(ctx context.Context, jobID string) ([]jobs.Item, error) {
	rows, err := r.db.QueryContext(ctx,
		`SELECT `+itemColumns+` FROM job_items WHERE job_id = $1 ORDER BY position`, jobID)
	if err != nil {
		return nil, wrapDB("list job items", err)
	}
	defer rows.Close()

	return collectItems(rows, "list job items")
}

var _ jobs.ItemBatchLister = (*Jobs)(nil)

// ListItemsForJobs returns the items of every given job, keyed by job id and
// ordered by position, in one round trip. The dispatcher reads the queue in
// batches with it instead of asking once per job.
func (r *Jobs) ListItemsForJobs(ctx context.Context, jobIDs []string) (map[string][]jobs.Item, error) {
	out := make(map[string][]jobs.Item, len(jobIDs))
	if len(jobIDs) == 0 {
		return out, nil
	}
	rows, err := r.db.QueryContext(ctx,
		`SELECT `+itemColumns+` FROM job_items WHERE job_id = ANY($1) ORDER BY job_id, position`, jobIDs)
	if err != nil {
		return nil, wrapDB("list items of jobs", err)
	}
	defer rows.Close()

	items, err := collectItems(rows, "list items of jobs")
	if err != nil {
		return nil, err
	}
	for _, item := range items {
		out[item.JobID] = append(out[item.JobID], item)
	}
	return out, nil
}

// ItemStatuses reports the stored status of the given items. An id without a
// row is absent from the result; the caller decides what an unknown item
// means.
func (r *Jobs) ItemStatuses(ctx context.Context, ids []string) (map[string]jobs.ItemStatus, error) {
	out := make(map[string]jobs.ItemStatus, len(ids))
	if len(ids) == 0 {
		return out, nil
	}
	rows, err := r.db.QueryContext(ctx, `SELECT id, status FROM job_items WHERE id = ANY($1)`, ids)
	if err != nil {
		return nil, wrapDB("read item statuses", err)
	}
	defer rows.Close()
	for rows.Next() {
		var id, status string
		if err := rows.Scan(&id, &status); err != nil {
			return nil, wrapDB("read item statuses", err)
		}
		out[id] = jobs.ItemStatus(status)
	}
	if err := rows.Err(); err != nil {
		return nil, wrapDB("read item statuses", err)
	}
	return out, nil
}

// ListPendingItems returns the items of a job that still have to be processed.
func (r *Jobs) ListPendingItems(ctx context.Context, jobID string) ([]jobs.Item, error) {
	rows, err := r.db.QueryContext(ctx,
		`SELECT `+itemColumns+` FROM job_items
		 WHERE job_id = $1 AND status NOT IN ($2, $3, $4, $5) ORDER BY position`,
		jobID, string(jobs.ItemCompleted), string(jobs.ItemFailed),
		string(jobs.ItemSkipped), string(jobs.ItemCancelled))
	if err != nil {
		return nil, wrapDB("list pending items", err)
	}
	defer rows.Close()

	return collectItems(rows, "list pending items")
}

func collectItems(rows *sql.Rows, operation string) ([]jobs.Item, error) {
	out := make([]jobs.Item, 0, 32)
	for rows.Next() {
		item, err := scanItem(rows.Scan)
		if err != nil {
			return nil, wrapDB("scan job item", err)
		}
		out = append(out, item)
	}
	if err := rows.Err(); err != nil {
		return nil, wrapDB(operation, err)
	}
	return out, nil
}

// GetItem loads a single item.
func (r *Jobs) GetItem(ctx context.Context, id string) (*jobs.Item, error) {
	row := r.db.QueryRowContext(ctx, `SELECT `+itemColumns+` FROM job_items WHERE id = $1`, id)
	item, err := scanItem(row.Scan)
	if err != nil {
		if errors.Is(err, sql.ErrNoRows) {
			return nil, apperr.Newf(apperr.CodeJobNotFound, "Job item %q does not exist.", id)
		}
		return nil, wrapDB("get job item", err)
	}
	return &item, nil
}

// UpdateItem applies a worker update to an item, validating the state
// transition. The row is locked for the read-modify-write so that a job
// cancellation and a worker update cannot cross each other.
func (r *Jobs) UpdateItem(ctx context.Context, id string, update jobs.ItemUpdate) error {
	return r.db.WithTx(ctx, func(tx *sql.Tx) error {
		var current string
		err := tx.QueryRowContext(ctx,
			`SELECT status FROM job_items WHERE id = $1 FOR UPDATE`, id).Scan(&current)
		if err != nil {
			if errors.Is(err, sql.ErrNoRows) {
				return apperr.Newf(apperr.CodeJobNotFound, "Job item %q does not exist.", id)
			}
			return wrapDB("read item status", err)
		}
		from := jobs.ItemStatus(current)
		if update.Status != "" && !from.CanTransitionTo(update.Status) {
			return apperr.Newf(apperr.CodeInvalidRequest,
				"A job item cannot move from %q to %q.", from, update.Status)
		}

		now := time.Now().UTC()
		status := update.Status
		if status == "" {
			status = from
		}

		var startedAt any
		if from == jobs.ItemPending && status != jobs.ItemPending {
			startedAt = now
		}
		var finishedAt any
		if status.Terminal() {
			finishedAt = now
		}
		var attempts any
		if update.Attempts != nil {
			attempts = *update.Attempts
		}
		var maxAttempts any
		if update.MaxAttempts != nil {
			maxAttempts = *update.MaxAttempts
		}
		var stagingRelPath any
		if update.StagingRelPath != nil {
			stagingRelPath = *update.StagingRelPath
		}
		var stagedSize any
		if update.StagedSize != nil {
			stagedSize = *update.StagedSize
		}
		var stagedSHA256 any
		if update.StagedSHA256 != nil {
			stagedSHA256 = *update.StagedSHA256
		}

		_, err = tx.ExecContext(ctx, `
			UPDATE job_items SET
				status          = $1,
				media_provider  = CASE WHEN $2::text <> '' THEN $2::text ELSE media_provider END,
				media_id        = CASE WHEN $3::text <> '' THEN $3::text ELSE media_id END,
				media_url       = CASE WHEN $4::text <> '' THEN $4::text ELSE media_url END,
				match_score     = CASE WHEN $5::double precision > 0 THEN $5::double precision ELSE match_score END,
				file_id         = COALESCE($6, file_id),
				track_id        = COALESCE($7, track_id),
				attempts        = COALESCE($8, attempts),
				max_attempts    = COALESCE($9, max_attempts),
				next_retry_at   = CASE WHEN $10::boolean THEN NULL WHEN $11::timestamptz IS NOT NULL THEN $11::timestamptz ELSE next_retry_at END,
				staging_relpath = COALESCE($12, staging_relpath),
				staged_size     = COALESCE($13, staged_size),
				staged_sha256   = COALESCE($14, staged_sha256),
				error_code      = $15,
				error_message   = $16,
				updated_at      = $17,
				started_at      = COALESCE(started_at, $18),
				finished_at     = COALESCE($19, finished_at)
			WHERE id = $20`,
			string(status),
			update.MediaProvider, update.MediaID, update.MediaURL, update.MatchScore,
			nullString(update.FileID), nullString(update.TrackID), attempts,
			maxAttempts, update.ClearNextRetry, nullTime(update.NextRetryAt),
			stagingRelPath, stagedSize, stagedSHA256,
			update.ErrorCode, update.ErrorMessage,
			now, startedAt, finishedAt, id)
		if err != nil {
			return wrapDB("update job item", err)
		}
		return nil
	})
}

// ListRetryDueItems returns items in retry_wait that are ready to be retried.
func (r *Jobs) ListRetryDueItems(ctx context.Context, jobID string, now time.Time) ([]jobs.Item, error) {
	rows, err := r.db.QueryContext(ctx,
		`SELECT `+itemColumns+` FROM job_items
		 WHERE job_id = $1 AND status = $2 AND (next_retry_at IS NULL OR next_retry_at <= $3)
		 ORDER BY position`,
		jobID, string(jobs.ItemRetryWait), now.UTC())
	if err != nil {
		return nil, wrapDB("list retry due items", err)
	}
	defer rows.Close()

	return collectItems(rows, "list retry due items")
}

// ListWaitingStorageItems returns all items that are waiting for library or staging storage.
func (r *Jobs) ListWaitingStorageItems(ctx context.Context) ([]jobs.Item, error) {
	rows, err := r.db.QueryContext(ctx,
		`SELECT `+itemColumns+` FROM job_items
		 WHERE status IN ($1, $2)
		 ORDER BY created_at`,
		string(jobs.ItemWaitingStorage), string(jobs.ItemWaitingSpace))
	if err != nil {
		return nil, wrapDB("list waiting storage items", err)
	}
	defer rows.Close()

	return collectItems(rows, "list waiting storage items")
}

// CancelPendingItems marks every item of a job that has not finished yet as
// cancelled and returns how many were affected.
func (r *Jobs) CancelPendingItems(ctx context.Context, jobID string) (int, error) {
	now := time.Now().UTC()
	result, err := r.db.ExecContext(ctx, `
		UPDATE job_items SET status = $1, updated_at = $2, finished_at = COALESCE(finished_at, $2)
		WHERE job_id = $3 AND status NOT IN ($4, $5, $6, $1)`,
		string(jobs.ItemCancelled), now, jobID,
		string(jobs.ItemCompleted), string(jobs.ItemFailed), string(jobs.ItemSkipped))
	if err != nil {
		return 0, wrapDB("cancel job items", err)
	}
	return rowsAffected(result, "cancel job items")
}

// ResetInFlightItems returns items that a previous process left in an active
// working state (matching, downloading, tagging, finalizing) back to pending so they are
// resumed. Staged partials, hashes, and attempts are preserved. Items in
// retry_wait, waiting_for_storage, waiting_for_space remain untouched.
func (r *Jobs) ResetInFlightItems(ctx context.Context) (int, error) {
	result, err := r.db.ExecContext(ctx, `
		UPDATE job_items SET status = $1, updated_at = $2, started_at = NULL
		WHERE status IN ($3, $4, $5, $6)`,
		string(jobs.ItemPending), time.Now().UTC(),
		string(jobs.ItemMatching), string(jobs.ItemDownloading), string(jobs.ItemTagging),
		string(jobs.ItemFinalizing))
	if err != nil {
		return 0, wrapDB("reset in flight items", err)
	}
	return rowsAffected(result, "reset in flight items")
}

// ResetInterruptedJobs puts every job that a previous process left in an active
// state back into the queue. It deliberately bypasses the forward-only state
// machine: after a crash the recorded state describes work that is no longer
// running, and returning it to "queued" is the one transition that makes the
// job start again in a defined way. Terminal jobs are never touched.
func (r *Jobs) ResetInterruptedJobs(ctx context.Context) (int, error) {
	result, err := r.db.ExecContext(ctx, `
		UPDATE jobs SET status = $1, updated_at = $2, error_code = '', error_message = ''
		WHERE status NOT IN ($1, $3, $4, $5)`,
		string(jobs.StatusQueued), time.Now().UTC(),
		string(jobs.StatusCompleted), string(jobs.StatusFailed), string(jobs.StatusCancelled))
	if err != nil {
		return 0, wrapDB("reset interrupted jobs", err)
	}
	return rowsAffected(result, "reset interrupted jobs")
}

// HasItems reports whether a job already has items.
func (r *Jobs) HasItems(ctx context.Context, jobID string) (bool, error) {
	var exists bool
	if err := r.db.QueryRowContext(ctx,
		`SELECT EXISTS (SELECT 1 FROM job_items WHERE job_id = $1)`, jobID).Scan(&exists); err != nil {
		return false, wrapDB("count job items", err)
	}
	return exists, nil
}

// SetPriority updates a job's priority rank.
func (r *Jobs) SetPriority(ctx context.Context, id string, priority jobs.Priority) error {
	if !priority.Valid() {
		return apperr.Newf(apperr.CodeInvalidRequest, "Invalid priority: %s", priority)
	}
	res, err := r.db.ExecContext(ctx, `
		UPDATE jobs SET priority = $2, updated_at = $3 WHERE id = $1`,
		id, priority.Rank(), time.Now().UTC())
	if err != nil {
		return wrapDB("set job priority", err)
	}
	affected, err := res.RowsAffected()
	if err != nil {
		return wrapDB("check rows affected", err)
	}
	if affected == 0 {
		return apperr.Newf(apperr.CodeJobNotFound, "Job %q does not exist.", id)
	}
	return nil
}

// SetPaused sets or clears the paused flag on a job.
func (r *Jobs) SetPaused(ctx context.Context, id string, paused bool) error {
	res, err := r.db.ExecContext(ctx, `
		UPDATE jobs SET paused = $2, updated_at = $3 WHERE id = $1`,
		id, paused, time.Now().UTC())
	if err != nil {
		return wrapDB("set job paused", err)
	}
	affected, err := res.RowsAffected()
	if err != nil {
		return wrapDB("check rows affected", err)
	}
	if affected == 0 {
		return apperr.Newf(apperr.CodeJobNotFound, "Job %q does not exist.", id)
	}
	return nil
}

// DeleteHistory removes completed or cancelled jobs older than the given cutoff time.
// job_items are cascade deleted by PostgreSQL foreign key constraint.
// Library tracks and files remain completely untouched.
func (r *Jobs) DeleteHistory(ctx context.Context, olderThan time.Time, allowedStatuses []jobs.Status) (int, int, error) {
	if len(allowedStatuses) == 0 {
		allowedStatuses = []jobs.Status{jobs.StatusCompleted}
	}
	statusPlaceholders := make([]string, len(allowedStatuses))
	args := []any{olderThan.UTC()}
	for i, s := range allowedStatuses {
		statusPlaceholders[i] = "$" + strconv.Itoa(i+2)
		args = append(args, string(s))
	}

	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, 0, wrapDB("begin delete history tx", err)
	}
	defer tx.Rollback()

	countQuery := "SELECT COUNT(ji.id), COUNT(DISTINCT j.id) FROM jobs j LEFT JOIN job_items ji ON ji.job_id = j.id WHERE j.created_at < $1 AND j.status IN (" + strings.Join(statusPlaceholders, ", ") + ")"

	var (
		itemCount int
		jobCount  int
	)
	if err := tx.QueryRowContext(ctx, countQuery, args...).Scan(&itemCount, &jobCount); err != nil {
		return 0, 0, wrapDB("count history to delete", err)
	}

	if jobCount == 0 {
		return 0, 0, nil
	}

	deleteQuery := "DELETE FROM jobs WHERE created_at < $1 AND status IN (" + strings.Join(statusPlaceholders, ", ") + ")"

	if _, err := tx.ExecContext(ctx, deleteQuery, args...); err != nil {
		return 0, 0, wrapDB("delete history jobs", err)
	}

	if err := tx.Commit(); err != nil {
		return 0, 0, wrapDB("commit delete history tx", err)
	}

	return jobCount, itemCount, nil
}

// ResetItemForRetry resets an item that is in a failed or retry_wait state so it can be picked up fresh.
func (r *Jobs) ResetItemForRetry(ctx context.Context, jobID, itemID string) error {
	now := time.Now().UTC()

	// The item and its job change together: an item reset to pending under a
	// job that stays terminal would never be dispatched.
	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return wrapDB("begin reset item tx", err)
	}
	defer tx.Rollback()

	res, err := tx.ExecContext(ctx, `
		UPDATE job_items
		SET status = $3,
		    attempts = 0,
		    error_code = '',
		    error_message = '',
		    next_retry_at = NULL,
		    updated_at = $4
		WHERE id = $1 AND job_id = $2
		  AND status IN ($5, $6)`,
		itemID, jobID, string(jobs.ItemPending), now,
		string(jobs.ItemFailed), string(jobs.ItemRetryWait))
	if err != nil {
		return wrapDB("reset item for retry", err)
	}
	affected, err := res.RowsAffected()
	if err != nil {
		return wrapDB("check rows affected", err)
	}
	if affected == 0 {
		return apperr.New(apperr.CodeInvalidRequest, "The item is not in a retryable state (failed or retry_wait).")
	}

	if err := requeueTerminalJob(ctx, tx, jobID, now); err != nil {
		return err
	}
	if err := tx.Commit(); err != nil {
		return wrapDB("commit reset item tx", err)
	}
	return nil
}

// requeueTerminalJob returns a finished job to the queue because one of its
// items is pending again. A cancelled job is included: its failed items can be
// retried too, and left cancelled it would never be dispatched.
func requeueTerminalJob(ctx context.Context, tx *sql.Tx, jobID string, now time.Time) error {
	_, err := tx.ExecContext(ctx, `
		UPDATE jobs
		SET status = $2, error_code = '', error_message = '', updated_at = $3, finished_at = NULL
		WHERE id = $1 AND status IN ($4, $5, $6)`,
		jobID, string(jobs.StatusQueued), now,
		string(jobs.StatusFailed), string(jobs.StatusCompleted), string(jobs.StatusCancelled))
	if err != nil {
		return wrapDB("requeue job for retry", err)
	}
	return nil
}

// ResetFailedItemsInJob resets all items with status 'failed' in a job to 'pending'.
func (r *Jobs) ResetFailedItemsInJob(ctx context.Context, jobID string) (int, int, error) {
	now := time.Now().UTC()

	var totalFailed int
	err := r.db.QueryRowContext(ctx, `
		SELECT COUNT(*) FROM job_items
		WHERE job_id = $1 AND status = $2`,
		jobID, string(jobs.ItemFailed)).Scan(&totalFailed)
	if err != nil {
		return 0, 0, wrapDB("count failed items", err)
	}

	if totalFailed == 0 {
		return 0, 0, nil
	}

	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, 0, wrapDB("begin reset failed items tx", err)
	}
	defer tx.Rollback()

	res, err := tx.ExecContext(ctx, `
		UPDATE job_items
		SET status = $2,
		    attempts = 0,
		    error_code = '',
		    error_message = '',
		    next_retry_at = NULL,
		    updated_at = $3
		WHERE job_id = $1 AND status = $4`,
		jobID, string(jobs.ItemPending), now, string(jobs.ItemFailed))
	if err != nil {
		return 0, 0, wrapDB("reset failed items in job", err)
	}
	retried, err := res.RowsAffected()
	if err != nil {
		return 0, 0, wrapDB("check rows affected", err)
	}

	if err := requeueTerminalJob(ctx, tx, jobID, now); err != nil {
		return 0, 0, err
	}
	if err := tx.Commit(); err != nil {
		return 0, 0, wrapDB("commit reset failed items tx", err)
	}

	return int(retried), 0, nil
}

// zeroScoreMatchPattern matches the message of a MATCH_FAILED whose best
// candidate scored 0.0, as jobs and the orchestrator word it.
const zeroScoreMatchPattern = `%(best score 0.0, required %`

// failedItemCondition builds the WHERE condition that selects the failed
// items of filter. Placeholders start at $first; the arguments follow in order.
func failedItemCondition(filter jobs.FailedItemFilter, first int) (string, []any) {
	var (
		parts []string
		args  []any
	)
	if len(filter.Codes) > 0 {
		placeholders := make([]string, len(filter.Codes))
		for i, code := range filter.Codes {
			placeholders[i] = "$" + strconv.Itoa(first+len(args))
			args = append(args, code)
		}
		parts = append(parts, "error_code IN ("+strings.Join(placeholders, ", ")+")")
	}
	if filter.ZeroScoreMatchFailures {
		codeAt := "$" + strconv.Itoa(first+len(args))
		args = append(args, string(apperr.CodeMatchFailed))
		patternAt := "$" + strconv.Itoa(first+len(args))
		args = append(args, zeroScoreMatchPattern)
		parts = append(parts, "(error_code = "+codeAt+" AND error_message LIKE "+patternAt+")")
	}
	if filter.NoAudioFormatFailures {
		codeAt := "$" + strconv.Itoa(first+len(args))
		args = append(args, string(apperr.CodeTrackNotFound))
		likes := make([]string, len(jobs.NoAudioFormatMessages))
		for i, pattern := range jobs.NoAudioFormatMessages {
			likes[i] = "error_message LIKE $" + strconv.Itoa(first+len(args))
			args = append(args, pattern)
		}
		parts = append(parts, "(error_code = "+codeAt+" AND ("+strings.Join(likes, " OR ")+"))")
	}
	if len(parts) == 0 {
		return "FALSE", nil
	}
	return "(" + strings.Join(parts, " OR ") + ")", args
}

// ResetFailedItems puts every failed item that filter selects, across all
// jobs, back into the queue as pending with a fresh attempt budget, and
// requeues the finished jobs they belong to. Item and job changes are one
// transaction. It returns the number of items and jobs.
func (r *Jobs) ResetFailedItems(ctx context.Context, filter jobs.FailedItemFilter) (int, int, error) {
	now := time.Now().UTC()
	condition, condArgs := failedItemCondition(filter, 3)

	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return 0, 0, wrapDB("begin reset failed items tx", err)
	}
	defer tx.Rollback()

	// The jobs first: afterwards the items no longer carry the failure that
	// selects them.
	jobArgs := append([]any{now, string(jobs.ItemFailed)}, condArgs...)
	jobArgs = append(jobArgs,
		string(jobs.StatusQueued), string(jobs.StatusFailed), string(jobs.StatusCompleted), string(jobs.StatusCancelled))
	n := 2 + len(condArgs)
	if _, err := tx.ExecContext(ctx, `
		UPDATE jobs
		SET status = $`+strconv.Itoa(n+1)+`, error_code = '', error_message = '', updated_at = $1, finished_at = NULL
		WHERE id IN (SELECT DISTINCT job_id FROM job_items WHERE status = $2 AND `+condition+`)
		  AND status IN ($`+strconv.Itoa(n+2)+`, $`+strconv.Itoa(n+3)+`, $`+strconv.Itoa(n+4)+`)`,
		jobArgs...); err != nil {
		return 0, 0, wrapDB("requeue jobs of blocked items", err)
	}

	itemArgs := append([]any{now, string(jobs.ItemFailed)}, condArgs...)
	itemArgs = append(itemArgs, string(jobs.ItemPending))
	var items, touchedJobs int
	err = tx.QueryRowContext(ctx, `
		WITH reset AS (
			UPDATE job_items
			SET status = $`+strconv.Itoa(n+1)+`,
			    attempts = 0,
			    error_code = '',
			    error_message = '',
			    next_retry_at = NULL,
			    updated_at = $1
			WHERE status = $2 AND `+condition+`
			RETURNING job_id
		)
		SELECT count(*), count(DISTINCT job_id) FROM reset`,
		itemArgs...).Scan(&items, &touchedJobs)
	if err != nil {
		return 0, 0, wrapDB("reset blocked items", err)
	}
	if err := tx.Commit(); err != nil {
		return 0, 0, wrapDB("commit reset blocked items", err)
	}
	return items, touchedJobs, nil
}

// WakeSessionWaiters advances next_retry_at to now for any items currently in retry_wait
// due to session unavailability whose cooldown has not yet elapsed.
func (r *Jobs) WakeSessionWaiters(ctx context.Context) (int, error) {
	now := time.Now().UTC()
	res, err := r.db.ExecContext(ctx, `
		UPDATE job_items
		SET next_retry_at = $1, updated_at = $1
		WHERE status = $2
		  AND error_code = $3
		  AND (next_retry_at IS NULL OR next_retry_at > $1)`,
		now, string(jobs.ItemRetryWait), string(apperr.CodeSessionUnavailable))
	if err != nil {
		return 0, wrapDB("wake session waiters", err)
	}
	affected, err := res.RowsAffected()
	if err != nil {
		return 0, wrapDB("wake session waiters rows affected", err)
	}
	return int(affected), nil
}

// QueueCounts returns aggregated item counts and completion metrics for queue preview.
func (r *Jobs) QueueCounts(ctx context.Context) (jobs.QueueCounts, error) {
	var counts jobs.QueueCounts
	blockedCondition, blockedArgs := failedItemCondition(jobs.BlockedFailureFilter(), 13)
	row := r.db.QueryRowContext(ctx, `
		SELECT
			COALESCE((
				SELECT count(ji.id)
				FROM job_items ji
				JOIN jobs j ON j.id = ji.job_id
				WHERE j.status NOT IN ($1, $2, $3)
				  AND NOT j.paused
				  AND ji.status IN ($4, $5, $6, $7, $8, $9)
			), 0) AS runnable_items,
			COALESCE((
				SELECT count(ji.id)
				FROM job_items ji
				JOIN jobs j ON j.id = ji.job_id
				WHERE j.status NOT IN ($1, $2, $3)
				  AND NOT j.paused
				  AND ji.status IN ($5, $6, $7, $8)
			), 0) AS active_items,
			COALESCE((
				SELECT count(ji.id)
				FROM job_items ji
				JOIN jobs j ON j.id = ji.job_id
				WHERE j.status NOT IN ($1, $2, $3)
				  AND NOT j.paused
				  AND ji.status = $9
			), 0) AS retry_wait_items,
			COALESCE((
				SELECT count(*)
				FROM jobs
				WHERE paused AND status NOT IN ($1, $2, $3)
			), 0) AS paused_jobs,
			COALESCE((
				SELECT count(*)
				FROM job_items
				WHERE status = $10 AND finished_at >= NOW() - INTERVAL '1 hour'
			), 0) AS completed_1h,
			COALESCE((
				SELECT count(*)
				FROM job_items
				WHERE status = $10 AND finished_at >= NOW() - INTERVAL '6 hours'
			), 0) AS completed_6h,
			COALESCE((
				SELECT count(ji.id)
				FROM job_items ji
				JOIN jobs j ON j.id = ji.job_id
				WHERE j.status NOT IN ($1, $2, $3)
				  AND NOT j.paused
			), 0) AS total_relevant,
			COALESCE((
				SELECT count(ji.id)
				FROM job_items ji
				JOIN jobs j ON j.id = ji.job_id
				WHERE j.status NOT IN ($1, $2, $3)
				  AND NOT j.paused
				  AND ji.status = $10
			), 0) AS completed_relevant,
			COALESCE((SELECT count(*) FROM jobs), 0) AS total_jobs,
			COALESCE((SELECT count(*) FROM jobs WHERE status NOT IN ($1, $2, $3, $11)), 0) AS active_jobs,
			COALESCE((SELECT count(*) FROM jobs WHERE status = $11), 0) AS queued_jobs,
			COALESCE((SELECT count(*) FROM jobs WHERE status IN ($1, $3)), 0) AS done_jobs,
			COALESCE((SELECT count(*) FROM jobs WHERE status = $2), 0) AS failed_jobs,
			COALESCE((
				SELECT count(*)
				FROM job_items
				WHERE status = $12 AND `+blockedCondition+`
			), 0) AS blocked_failed_items
	`, append([]any{
		string(jobs.StatusCompleted), string(jobs.StatusFailed), string(jobs.StatusCancelled),
		string(jobs.ItemPending), string(jobs.ItemMatching), string(jobs.ItemDownloading), string(jobs.ItemTagging), string(jobs.ItemFinalizing), string(jobs.ItemRetryWait),
		string(jobs.ItemCompleted),
		string(jobs.StatusQueued),
		string(jobs.ItemFailed),
	}, blockedArgs...)...,
	)

	err := row.Scan(
		&counts.RunnableItems,
		&counts.ActiveItems,
		&counts.RetryWaitItems,
		&counts.PausedJobs,
		&counts.CompletedLast1h,
		&counts.CompletedLast6h,
		&counts.TotalRelevant,
		&counts.CompletedRelevant,
		&counts.TotalJobs,
		&counts.ActiveJobs,
		&counts.QueuedJobs,
		&counts.DoneJobs,
		&counts.FailedJobs,
		&counts.BlockedFailedItems,
	)
	if err != nil {
		return jobs.QueueCounts{}, wrapDB("get queue counts", err)
	}
	return counts, nil
}

// EffectivePrioritySQL expresses priority rank in SQL matching jobs.EffectivePriority:
// 3 = Urgent, 2 = High, 1 = Normal, 0 = Low
const EffectivePrioritySQL = `j.priority`

// NextUpJobs returns the upcoming unpaused candidate jobs in dispatcher order.
func (r *Jobs) NextUpJobs(ctx context.Context, limit int) ([]jobs.NextUpJob, error) {
	if limit <= 0 {
		limit = 5
	}
	rows, err := r.db.QueryContext(ctx, `
		SELECT
			j.id,
			COALESCE((
				SELECT COALESCE(track_json->'artists'->>0, track_json->>'album_artist')
				FROM job_items
				WHERE job_id = j.id AND (track_json->'artists'->>0 IS NOT NULL OR track_json->>'album_artist' IS NOT NULL)
				LIMIT 1
			), '') as artist,
			j.label as release,
			COALESCE(count(ji.id) FILTER (WHERE ji.status IN ($4, $5, $6, $7)), 0) as open_tracks,
			COALESCE(count(ji.id), 0) as total_tracks,
			COALESCE((
				SELECT track_json->>'cover_url'
				FROM job_items
				WHERE job_id = j.id AND track_json->>'cover_url' IS NOT NULL AND track_json->>'cover_url' <> ''
				LIMIT 1
			), '') as cover_url
		FROM jobs j
		LEFT JOIN job_items ji ON ji.job_id = j.id
		WHERE j.status NOT IN ($1, $2, $3)
		  AND NOT j.paused
		GROUP BY j.id
		HAVING COALESCE(count(ji.id) FILTER (WHERE ji.status IN ($4, $5, $6, $7)), 0) > 0
		ORDER BY `+EffectivePrioritySQL+` DESC, j.created_at ASC, j.id ASC
		LIMIT $8
	`,
		string(jobs.StatusCompleted), string(jobs.StatusFailed), string(jobs.StatusCancelled),
		string(jobs.ItemPending), string(jobs.ItemRetryWait), string(jobs.ItemWaitingStorage), string(jobs.ItemWaitingSpace),
		limit,
	)
	if err != nil {
		return nil, wrapDB("list next up jobs", err)
	}
	defer rows.Close()

	out := make([]jobs.NextUpJob, 0, limit)
	for rows.Next() {
		var j jobs.NextUpJob
		if err := rows.Scan(&j.JobID, &j.Artist, &j.Release, &j.OpenTracks, &j.TotalTracks, &j.CoverURL); err != nil {
			return nil, wrapDB("scan next up job", err)
		}
		if j.Artist == "" && strings.Contains(j.Release, " - ") {
			parts := strings.SplitN(j.Release, " - ", 2)
			j.Artist = strings.TrimSpace(parts[0])
			j.Release = strings.TrimSpace(parts[1])
		}
		out = append(out, j)
	}
	if err := rows.Err(); err != nil {
		return nil, wrapDB("list next up jobs", err)
	}
	return out, nil
}

func rowsAffected(result sql.Result, operation string) (int, error) {
	affected, err := result.RowsAffected()
	if err != nil {
		return 0, wrapDB(operation, err)
	}
	return int(affected), nil
}
