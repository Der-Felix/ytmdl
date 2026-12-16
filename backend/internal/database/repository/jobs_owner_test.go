package repository

import (
	"context"
	"database/sql"
	"strings"
	"sync"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/database"
	"ytdm/backend/internal/jobs"
	"ytdm/backend/internal/music"
)

func insertOwnerTestUser(t *testing.T, db *database.DB, id, role string) {
	t.Helper()
	_, err := db.ExecContext(context.Background(), `
		INSERT INTO users (id, username, display_name, password_hash, role, enabled, created_at, updated_at)
		VALUES ($1, $1, 'Name of ' || $1, 'hash', $2, true, now(), now())`, id, role)
	if err != nil {
		t.Fatalf("insert user %s: %v", id, err)
	}
}

func ownedJob(owner string) *jobs.Job {
	return &jobs.Job{
		Type: jobs.TypeTrack, Status: jobs.StatusQueued, Options: jobs.DefaultOptions(),
		MetadataProvider: "fake", MediaProvider: "fake", TargetID: "t", CreatedBy: owner,
	}
}

func TestJobCreatorIsStoredAndRead(t *testing.T) {
	ctx := context.Background()
	db := openTestDB(t)
	repo := NewJobs(db)
	insertOwnerTestUser(t, db, "owner_a", "user")

	owned := ownedJob("owner_a")
	if err := repo.CreateOwned(ctx, owned, 50); err != nil {
		t.Fatalf("create owned: %v", err)
	}
	system := ownedJob("")
	if err := repo.Create(ctx, system); err != nil {
		t.Fatalf("create system job: %v", err)
	}

	got, err := repo.Get(ctx, owned.ID)
	if err != nil || got.CreatedBy != "owner_a" {
		t.Fatalf("Get creator = %q, %v; want owner_a", got.CreatedBy, err)
	}
	list, _, err := repo.List(ctx, jobs.ListFilter{Limit: 10})
	if err != nil {
		t.Fatal(err)
	}
	creators := map[string]string{}
	for _, j := range list {
		creators[j.ID] = j.CreatedBy
	}
	if creators[owned.ID] != "owner_a" || creators[system.ID] != "" {
		t.Fatalf("List creators = %v", creators)
	}
	refreshed, err := repo.RefreshCounters(ctx, owned.ID)
	if err != nil || refreshed.CreatedBy != "owner_a" {
		t.Fatalf("RefreshCounters creator = %q, %v", refreshed.CreatedBy, err)
	}

	names, err := repo.CreatorNames(ctx, []string{"owner_a", "unknown"})
	if err != nil || len(names) != 1 || names["owner_a"] != "Name of owner_a" {
		t.Fatalf("CreatorNames = %v, %v", names, err)
	}

	// Deleting the account keeps the job and turns it ownerless.
	if _, err := db.ExecContext(ctx, `DELETE FROM users WHERE id = 'owner_a'`); err != nil {
		t.Fatal(err)
	}
	got, err = repo.Get(ctx, owned.ID)
	if err != nil || got.CreatedBy != "" {
		t.Fatalf("after account deletion creator = %q, %v; want empty", got.CreatedBy, err)
	}
}

func TestJobAccessReadsOwnerAndCurrentRole(t *testing.T) {
	ctx := context.Background()
	db := openTestDB(t)
	repo := NewJobs(db)
	insertOwnerTestUser(t, db, "owner", "user")
	insertOwnerTestUser(t, db, "other", "user")
	insertOwnerTestUser(t, db, "boss", "admin")

	owned := ownedJob("owner")
	if err := repo.CreateOwned(ctx, owned, 0); err != nil {
		t.Fatal(err)
	}
	ownerless := ownedJob("")
	if err := repo.Create(ctx, ownerless); err != nil {
		t.Fatal(err)
	}

	cases := []struct {
		job, user string
		want      jobs.Access
	}{
		{owned.ID, "owner", jobs.Access{Owner: true}},
		{owned.ID, "other", jobs.Access{}},
		{owned.ID, "boss", jobs.Access{Admin: true}},
		{owned.ID, "nobody", jobs.Access{}},
		{ownerless.ID, "owner", jobs.Access{}},
		{ownerless.ID, "boss", jobs.Access{Admin: true}},
	}
	for _, tc := range cases {
		got, err := repo.Access(ctx, tc.job, tc.user)
		if err != nil || got != tc.want {
			t.Errorf("Access(%s, %s) = %+v, %v; want %+v", tc.job, tc.user, got, err, tc.want)
		}
	}

	if _, err := repo.Access(ctx, "missing", "boss"); apperr.CodeOf(err) != apperr.CodeJobNotFound {
		t.Fatalf("unknown job: %v, want JOB_NOT_FOUND", err)
	}

	// The role is read now, not taken from an earlier session: a demoted
	// administrator loses access, a disabled owner too.
	if _, err := db.ExecContext(ctx, `UPDATE users SET role = 'user' WHERE id = 'boss'`); err != nil {
		t.Fatal(err)
	}
	if got, _ := repo.Access(ctx, owned.ID, "boss"); got.CanManage() {
		t.Fatalf("demoted administrator may still manage: %+v", got)
	}
	if _, err := db.ExecContext(ctx, `UPDATE users SET enabled = false WHERE id = 'owner'`); err != nil {
		t.Fatal(err)
	}
	if got, _ := repo.Access(ctx, owned.ID, "owner"); got.CanManage() {
		t.Fatalf("disabled owner may still manage: %+v", got)
	}
}

func TestCreateOwnedEnforcesWaitingLimit(t *testing.T) {
	ctx := context.Background()
	db := openTestDB(t)
	repo := NewJobs(db)
	insertOwnerTestUser(t, db, "limited", "user")
	insertOwnerTestUser(t, db, "boss", "admin")

	for range 2 {
		if err := repo.CreateOwned(ctx, ownedJob("limited"), 3); err != nil {
			t.Fatal(err)
		}
	}
	// Finished jobs, a job a worker is on, and ownerless jobs count for nobody.
	for _, status := range []jobs.Status{jobs.StatusCompleted, jobs.StatusFailed, jobs.StatusCancelled} {
		job := ownedJob("limited")
		job.Status = status
		if err := repo.Create(ctx, job); err != nil {
			t.Fatal(err)
		}
	}
	createWithItems(t, repo, "limited", jobs.StatusDownloading, false, jobs.ItemDownloading, jobs.ItemPending)
	finishedPaused := ownedJob("limited")
	finishedPaused.Status, finishedPaused.Paused = jobs.StatusCompleted, true
	if err := repo.Create(ctx, finishedPaused); err != nil {
		t.Fatal(err)
	}
	for range 5 {
		if err := repo.Create(ctx, ownedJob("")); err != nil {
			t.Fatal(err)
		}
	}
	// A paused job counts even while a track still runs.
	createWithItems(t, repo, "limited", jobs.StatusDownloading, true, jobs.ItemDownloading, jobs.ItemPending)

	err := repo.CreateOwned(ctx, ownedJob("limited"), 3)
	if apperr.CodeOf(err) != apperr.CodeJobLimitReached {
		t.Fatalf("fourth waiting job: %v, want JOB_LIMIT_REACHED", err)
	}
	if err := repo.CreateOwned(ctx, ownedJob("limited"), 4); err != nil {
		t.Fatalf("raised limit: %v", err)
	}
	if err := repo.CreateOwned(ctx, ownedJob("limited"), 0); err != nil {
		t.Fatalf("limit 0 means no limit: %v", err)
	}

	for range 5 {
		if err := repo.CreateOwned(ctx, ownedJob("boss"), 1); err != nil {
			t.Fatalf("administrator is exempt: %v", err)
		}
	}

	if err := repo.CreateOwned(ctx, ownedJob("ghost"), 3); apperr.CodeOf(err) != apperr.CodeUnauthenticated {
		t.Fatalf("unknown account: %v, want UNAUTHENTICATED", err)
	}
}

// TestCreateOwnedLimitHoldsUnderConcurrency sends many requests at once for a
// user one place below the limit: exactly one may pass.
func TestCreateOwnedLimitHoldsUnderConcurrency(t *testing.T) {
	ctx := context.Background()
	db := openTestDB(t)
	repo := NewJobs(db)
	insertOwnerTestUser(t, db, "racer", "user")

	const limit = 50
	for range limit - 1 {
		if err := repo.CreateOwned(ctx, ownedJob("racer"), limit); err != nil {
			t.Fatal(err)
		}
	}

	const callers = 8
	var (
		wg      sync.WaitGroup
		start   = make(chan struct{})
		results = make(chan error, callers)
	)
	for range callers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			results <- repo.CreateOwned(ctx, ownedJob("racer"), limit)
		}()
	}
	close(start)
	wg.Wait()
	close(results)

	passed, refused := 0, 0
	for err := range results {
		switch apperr.CodeOf(err) {
		case "":
			passed++
		case apperr.CodeJobLimitReached:
			refused++
		default:
			t.Fatalf("unexpected error: %v", err)
		}
	}
	if passed != 1 || refused != callers-1 {
		t.Fatalf("passed %d, refused %d; want 1 and %d", passed, refused, callers-1)
	}
	var waiting int
	if err := db.QueryRowContext(ctx, `SELECT count(*) FROM jobs WHERE created_by = 'racer'`).Scan(&waiting); err != nil {
		t.Fatal(err)
	}
	if waiting != limit {
		t.Fatalf("stored %d jobs, want %d", waiting, limit)
	}
}

// TestCreateOwnedDoesNotSerialiseUsers holds one user's lock and checks that
// another user still enqueues.
func TestCreateOwnedDoesNotSerialiseUsers(t *testing.T) {
	ctx := context.Background()
	db := openTestDB(t)
	repo := NewJobs(db)
	insertOwnerTestUser(t, db, "busy", "user")
	insertOwnerTestUser(t, db, "free", "user")

	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	var id string
	if err := tx.QueryRowContext(ctx, `SELECT id FROM users WHERE id = 'busy' FOR NO KEY UPDATE`).Scan(&id); err != nil {
		t.Fatal(err)
	}

	done := make(chan error, 1)
	go func() {
		quick, cancel := context.WithTimeout(ctx, 5*time.Second)
		defer cancel()
		done <- repo.CreateOwned(quick, ownedJob("free"), 50)
	}()
	if err := <-done; err != nil {
		t.Fatalf("another user's enqueue waited for a foreign lock: %v", err)
	}

	// The locked user waits until the lock is released.
	blocked := make(chan error, 1)
	go func() { blocked <- repo.CreateOwned(ctx, ownedJob("busy"), 50) }()
	select {
	case err := <-blocked:
		t.Fatalf("same user did not wait for its lock: %v", err)
	case <-time.After(200 * time.Millisecond):
	}
	if err := tx.Rollback(); err != nil && err != sql.ErrTxDone {
		t.Fatal(err)
	}
	if err := <-blocked; err != nil {
		t.Fatalf("enqueue after the lock was released: %v", err)
	}
}

// createWithItems stores a job of owner in status with one item per given item
// state.
func createWithItems(t *testing.T, repo *Jobs, owner string, status jobs.Status, paused bool, items ...jobs.ItemStatus) {
	t.Helper()
	ctx := context.Background()
	job := ownedJob(owner)
	job.Status, job.Paused = status, paused
	if err := repo.Create(ctx, job); err != nil {
		t.Fatal(err)
	}
	list := make([]jobs.Item, 0, len(items))
	for i, st := range items {
		list = append(list, jobs.Item{Position: i, Status: st, Track: music.Track{Title: "t"}, Label: "t"})
	}
	if len(list) > 0 {
		if err := repo.AddItems(ctx, job.ID, list); err != nil {
			t.Fatal(err)
		}
	}
}

// TestWaitingJobsCountEveryWaitingState pins what the limit counts: every
// unfinished job no worker is on, whatever its derived status, and every
// paused unfinished job.
func TestWaitingJobsCountEveryWaitingState(t *testing.T) {
	ctx := context.Background()
	cases := []struct {
		name   string
		status jobs.Status
		paused bool
		items  []jobs.ItemStatus
		counts bool
	}{
		{"queued, not resolved yet", jobs.StatusQueued, false, nil, true},
		{"queued", jobs.StatusQueued, false, []jobs.ItemStatus{jobs.ItemPending, jobs.ItemPending}, true},
		{"retry_wait", jobs.StatusRetryWait, false, []jobs.ItemStatus{jobs.ItemRetryWait, jobs.ItemPending, jobs.ItemCompleted}, true},
		{"waiting_for_storage", jobs.StatusWaitingStorage, false, []jobs.ItemStatus{jobs.ItemWaitingStorage, jobs.ItemPending}, true},
		{"waiting_for_space", jobs.StatusWaitingSpace, false, []jobs.ItemStatus{jobs.ItemWaitingSpace, jobs.ItemPending}, true},
		{"paused", jobs.StatusQueued, true, []jobs.ItemStatus{jobs.ItemPending}, true},
		{"paused with a running track", jobs.StatusDownloading, true, []jobs.ItemStatus{jobs.ItemDownloading, jobs.ItemPending}, true},
		// A stale active status without a running track still waits: right
		// after resolving a job reads "matching" before any track started.
		{"active status, no running track", jobs.StatusMatching, false, []jobs.ItemStatus{jobs.ItemPending, jobs.ItemCompleted}, true},
		{"resolving", jobs.StatusResolvingReleases, false, nil, true},
		{"downloading", jobs.StatusDownloading, false, []jobs.ItemStatus{jobs.ItemDownloading, jobs.ItemPending, jobs.ItemRetryWait}, false},
		{"matching", jobs.StatusMatching, false, []jobs.ItemStatus{jobs.ItemMatching, jobs.ItemPending}, false},
		{"tagging", jobs.StatusTagging, false, []jobs.ItemStatus{jobs.ItemTagging}, false},
		{"finalizing", jobs.StatusWaitingStorage, false, []jobs.ItemStatus{jobs.ItemFinalizing, jobs.ItemWaitingStorage}, false},
		{"completed", jobs.StatusCompleted, false, []jobs.ItemStatus{jobs.ItemCompleted}, false},
		{"failed and paused", jobs.StatusFailed, true, []jobs.ItemStatus{jobs.ItemFailed}, false},
		{"cancelled", jobs.StatusCancelled, false, []jobs.ItemStatus{jobs.ItemCancelled, jobs.ItemPending}, false},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			db := openTestDB(t)
			repo := NewJobs(db)
			insertOwnerTestUser(t, db, "u", "user")
			createWithItems(t, repo, "u", tc.status, tc.paused, tc.items...)

			err := repo.CreateOwned(ctx, ownedJob("u"), 1)
			counted := apperr.CodeOf(err) == apperr.CodeJobLimitReached
			if err != nil && !counted {
				t.Fatal(err)
			}
			if counted != tc.counts {
				t.Fatalf("job counted = %v, want %v", counted, tc.counts)
			}
		})
	}
}

// TestWaitingJobsCountUsesThePartialIndex checks that the count reads the
// user's unfinished jobs through idx_jobs_created_by_unfinished.
func TestWaitingJobsCountUsesThePartialIndex(t *testing.T) {
	ctx := context.Background()
	db := openTestDB(t)
	repo := NewJobs(db)
	insertOwnerTestUser(t, db, "u", "user")
	for range 3 {
		createWithItems(t, repo, "u", jobs.StatusQueued, false, jobs.ItemPending)
	}
	if _, err := db.ExecContext(ctx, `ANALYZE jobs; ANALYZE job_items`); err != nil {
		t.Fatal(err)
	}
	// A three-row table is read sequentially whatever indexes exist; the
	// setting asks whether the index can serve the query at all.
	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback()
	if _, err := tx.ExecContext(ctx, `SET LOCAL enable_seqscan = off`); err != nil {
		t.Fatal(err)
	}
	rows, err := tx.QueryContext(ctx, "EXPLAIN "+strings.Replace(countWaitingJobsSQL, "$1", "'u'", 1))
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var plan strings.Builder
	for rows.Next() {
		var line string
		if err := rows.Scan(&line); err != nil {
			t.Fatal(err)
		}
		plan.WriteString(line + "\n")
	}
	if !strings.Contains(plan.String(), "idx_jobs_created_by_unfinished") {
		t.Fatalf("count does not use the partial index:\n%s", plan.String())
	}
}
