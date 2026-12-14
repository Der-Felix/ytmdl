package jobs

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"testing"
	"time"

	"ytdm/backend/internal/music"
)

// batchSchedulerStore lists items for many jobs at once and records every
// read, so a test can see how much of the queue a dispatch pass touched.
type batchSchedulerStore struct {
	*memorySchedulerStore
	batches   [][]string
	perJob    int
	failBatch bool
}

func (s *batchSchedulerStore) ListItemsForJobs(_ context.Context, ids []string) (map[string][]Item, error) {
	s.batches = append(s.batches, append([]string(nil), ids...))
	if s.failBatch {
		return nil, errors.New("database unavailable")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	out := make(map[string][]Item, len(ids))
	for _, id := range ids {
		out[id] = s.items[id]
	}
	return out, nil
}

func (s *batchSchedulerStore) ListItems(ctx context.Context, jobID string) ([]Item, error) {
	s.perJob++
	return s.memorySchedulerStore.ListItems(ctx, jobID)
}

func (s *batchSchedulerStore) jobsRead() int {
	n := 0
	for _, b := range s.batches {
		n += len(b)
	}
	return n
}

// newQueueOf builds a store with count jobs of one pending item each; job i is
// created i seconds after base, so the queue order is job-0000, job-0001, ...
func newQueueOf(count int, base time.Time) *batchSchedulerStore {
	store := &batchSchedulerStore{memorySchedulerStore: newMemorySchedulerStore()}
	for i := range count {
		id := fmt.Sprintf("job-%04d", i)
		store.addJob(Job{
			ID:        id,
			Status:    StatusQueued,
			Priority:  PriorityLow,
			Total:     1,
			CreatedAt: base.Add(time.Duration(i) * time.Second),
		}, []Item{{ID: id + "-item", JobID: id, Status: ItemPending, Track: music.Track{ID: id + "-track"}}})
	}
	return store
}

func newScanManager(store Store, now *time.Time) *Manager {
	mgr := &Manager{
		store:   store,
		logger:  slog.New(slog.NewTextHandler(io.Discard, nil)),
		nowFunc: func() time.Time { return *now },
	}
	mgr.maxWorkers.Store(5)
	start, end, empty := "00:00", "23:59", ""
	mgr.scheduleStart.Store(&start)
	mgr.scheduleEnd.Store(&end)
	mgr.scheduleTimezone.Store(&empty)
	mgr.rateLimit.Store(&empty)
	return mgr
}

func TestDispatchScanStopsOnceFreeWorkersHaveWork(t *testing.T) {
	now := time.Date(2026, 12, 14, 12, 0, 0, 0, time.UTC)
	store := newQueueOf(1000, now.Add(-time.Hour))
	mgr := newScanManager(store, &now)

	// The first pass reads the whole queue, in batches rather than job by job.
	if got := len(mgr.collectCandidatesFor(context.Background(), 5)); got != 1000 {
		t.Fatalf("first pass: %d candidates, want all 1000", got)
	}
	if store.perJob != 0 || len(store.batches) != 1000/dispatchBatchSize {
		t.Fatalf("first pass read %d jobs singly and %d batches", store.perJob, len(store.batches))
	}

	// Within fullScanInterval a pass stops once the free workers have work,
	// and keeps the priority order.
	store.batches = nil
	now = now.Add(5 * time.Second)
	candidates := mgr.collectCandidatesFor(context.Background(), 5)
	if len(candidates) != 5*candidateJobsPerFreeWorker {
		t.Fatalf("early pass: %d candidates, want %d", len(candidates), 5*candidateJobsPerFreeWorker)
	}
	for i, c := range candidates {
		if want := fmt.Sprintf("job-%04d", i); c.job.ID != want {
			t.Fatalf("candidate %d is %s, want %s", i, c.job.ID, want)
		}
	}
	if read := store.jobsRead(); read > dispatchBatchSize {
		t.Fatalf("early pass read %d jobs, want at most one batch of %d", read, dispatchBatchSize)
	}

	// After fullScanInterval the whole queue is read again.
	store.batches = nil
	now = now.Add(fullScanInterval)
	if got := len(mgr.collectCandidatesFor(context.Background(), 5)); got != 1000 {
		t.Fatalf("full pass after the interval: %d candidates, want 1000", got)
	}
}

func TestDispatchScanSkipsJobsWithoutReadyWork(t *testing.T) {
	now := time.Date(2026, 12, 14, 12, 0, 0, 0, time.UTC)
	store := newQueueOf(300, now.Add(-time.Hour))
	// The first 250 jobs are running; their items are not ready work.
	store.mu.Lock()
	for i := range 250 {
		store.items[fmt.Sprintf("job-%04d", i)][0].Status = ItemDownloading
	}
	store.mu.Unlock()
	mgr := newScanManager(store, &now)
	mgr.lastFullScan.Store(now.UnixNano())

	candidates := mgr.collectCandidatesFor(context.Background(), 2)
	if len(candidates) != 2*candidateJobsPerFreeWorker || candidates[0].job.ID != "job-0250" {
		t.Fatalf("got %d candidates starting at %v, want %d from job-0250",
			len(candidates), candidates[0].job.ID, 2*candidateJobsPerFreeWorker)
	}
}

func TestDispatchScanReportsAFailedBatchOnce(t *testing.T) {
	now := time.Date(2026, 12, 14, 12, 0, 0, 0, time.UTC)
	store := newQueueOf(450, now.Add(-time.Hour))
	store.failBatch = true
	mgr := newScanManager(store, &now)

	if got := len(mgr.collectCandidates(context.Background())); got != 0 {
		t.Fatalf("%d candidates from failed reads, want 0", got)
	}
	// 450 jobs are three batches; each failed batch is asked for once.
	if len(store.batches) != 3 {
		t.Fatalf("%d batch reads, want 3", len(store.batches))
	}
}

func TestDispatchScanWithoutBatchingAsksPerJob(t *testing.T) {
	now := time.Date(2026, 12, 14, 12, 0, 0, 0, time.UTC)
	store := newMemorySchedulerStore()
	for i := range 3 {
		id := fmt.Sprintf("job-%d", i)
		store.addJob(Job{ID: id, Status: StatusQueued, Priority: PriorityLow, Total: 1, CreatedAt: now.Add(time.Duration(i) * time.Second)},
			[]Item{{ID: id + "-item", JobID: id, Status: ItemPending}})
	}
	mgr := newScanManager(store, &now)
	if got := len(mgr.collectCandidatesFor(context.Background(), 1)); got != 3 {
		t.Fatalf("%d candidates, want 3", got)
	}
}
