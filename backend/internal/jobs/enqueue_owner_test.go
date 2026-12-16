package jobs

import (
	"context"
	"io"
	"log/slog"
	"sync"
	"testing"

	"ytdm/backend/internal/provider"
)

// ownerRecordingStore records which create path a job took.
type ownerRecordingStore struct {
	Store
	mu      sync.Mutex
	plain   []Job
	owned   []Job
	limits  []int
	refused error
}

func (s *ownerRecordingStore) HasNonTerminalJob(context.Context, Type, string) (bool, error) {
	return false, nil
}

func (s *ownerRecordingStore) Create(_ context.Context, job *Job) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	job.ID = "plain"
	s.plain = append(s.plain, *job)
	return nil
}

func (s *ownerRecordingStore) CreateOwned(_ context.Context, job *Job, maxWaiting int) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.refused != nil {
		return s.refused
	}
	job.ID = "owned"
	s.owned = append(s.owned, *job)
	s.limits = append(s.limits, maxWaiting)
	return nil
}

func newOwnerTestManager(store Store) *Manager {
	registry := provider.NewRegistry()
	registry.RegisterMetadata(enqueueMetadata{})
	m := &Manager{
		store: store, registry: registry, broker: NewBroker(nil),
		logger:       slog.New(slog.NewTextHandler(io.Discard, nil)),
		resolveQueue: make(chan string, 64), wake: make(chan struct{}, 1),
	}
	m.accepting.Store(true)
	m.waitingLimit.set(DefaultMaxWaitingJobsPerUser)
	return m
}

func TestEnqueueRecordsCreatorAndAppliesLimit(t *testing.T) {
	store := &ownerRecordingStore{}
	m := newOwnerTestManager(store)
	ctx := context.Background()

	m.SetMaxWaitingJobsPerUser(7)
	job, err := m.Enqueue(ctx, Request{Type: TypeArtist, MetadataProvider: "ytmusic", TargetID: "a", CreatedBy: " user-1 "})
	if err != nil {
		t.Fatal(err)
	}
	if job.CreatedBy != "user-1" || len(store.owned) != 1 || store.owned[0].CreatedBy != "user-1" || store.limits[0] != 7 {
		t.Fatalf("owned enqueue: job %+v, owned %+v, limits %v", job, store.owned, store.limits)
	}

	if _, err := m.Enqueue(ctx, Request{Type: TypeTrack, MetadataProvider: "ytmusic", TargetID: "t"}); err != nil {
		t.Fatal(err)
	}
	if _, err := m.EnqueueReleaseWithPriority(ctx, "ytmusic", "r1", "Sub", PriorityLow); err != nil {
		t.Fatal(err)
	}
	if _, err := m.EnqueueCopies(ctx, "ytmusic", "r2", "Copies"); err != nil {
		t.Fatal(err)
	}
	if len(store.plain) != 3 {
		t.Fatalf("server jobs took the owned path: plain %d", len(store.plain))
	}
	for _, j := range store.plain {
		if j.CreatedBy != "" {
			t.Fatalf("server job has an owner: %+v", j)
		}
	}
}

func TestEnqueueReportsLimitWithoutEvent(t *testing.T) {
	store := &ownerRecordingStore{refused: WaitingLimitError(50)}
	m := newOwnerTestManager(store)
	events, unsubscribe := m.broker.Subscribe()
	defer unsubscribe()

	_, err := m.Enqueue(context.Background(), Request{Type: TypeTrack, MetadataProvider: "ytmusic", TargetID: "t", CreatedBy: "u"})
	if err == nil || err != store.refused {
		t.Fatalf("Enqueue error = %v, want the limit error", err)
	}
	select {
	case ev := <-events:
		t.Fatalf("a refused job published %+v", ev)
	default:
	}
}

func TestWaitingLimitBounds(t *testing.T) {
	m := newOwnerTestManager(&ownerRecordingStore{})
	for in, want := range map[int]int{-3: 0, 0: 0, 50: 50, MaxWaitingJobsLimit: MaxWaitingJobsLimit, MaxWaitingJobsLimit + 1: MaxWaitingJobsLimit} {
		m.SetMaxWaitingJobsPerUser(in)
		if got := m.MaxWaitingJobsPerUser(); got != want {
			t.Errorf("SetMaxWaitingJobsPerUser(%d) -> %d, want %d", in, got, want)
		}
	}
}
