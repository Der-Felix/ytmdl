package mediasession_test

import (
	"context"
	"testing"
	"time"

	"ytdm/backend/internal/mediasession"
)

func healthWriteCount(repo *mockRepo) int {
	repo.mu.Lock()
	defer repo.mu.Unlock()
	return len(repo.healthUpdates)
}

// A session that downloads every few seconds must show its real last success
// in the list, although the row is written at most once per minute.
func TestListSessionsShowsRuntimeLastSuccess(t *testing.T) {
	svc, repo, _, pool, _ := setupTestService(t)
	ctx := context.Background()
	start := time.Date(2026, 11, 28, 10, 0, 0, 0, time.UTC)
	pool.SetNow(func() time.Time { return start })

	sess, _ := svc.CreateSession(ctx, mediasession.CreateSessionRequest{Name: "Konto 1", Account: "konto1@example.com"})
	_, _, _ = svc.UploadCookies(ctx, sess.ID, validNetscapeCookie("last-success"))

	// First success changes the status unknown -> healthy: written.
	pool.RecordSuccess(ctx, sess.ID, start)
	if got := healthWriteCount(repo); got != 1 {
		t.Fatalf("writes after first success = %d, want 1", got)
	}

	// Further successes within the minute are not written ...
	var last time.Time
	for i := 1; i <= 5; i++ {
		last = start.Add(time.Duration(i) * 10 * time.Second)
		pool.RecordSuccess(ctx, sess.ID, last)
	}
	if got := healthWriteCount(repo); got != 1 {
		t.Fatalf("writes within a minute = %d, want 1", got)
	}
	row, _ := repo.GetSession(ctx, sess.ID)
	if row.LastSuccessAt == nil || !row.LastSuccessAt.Equal(start) {
		t.Fatalf("stored last success = %v, want %v", row.LastSuccessAt, start)
	}

	// ... but the list shows the real value.
	listed, err := svc.ListSessions(ctx)
	if err != nil || len(listed) != 1 {
		t.Fatalf("ListSessions = %v, %v", listed, err)
	}
	if listed[0].LastSuccessAt == nil || !listed[0].LastSuccessAt.Equal(last) {
		t.Fatalf("listed last success = %v, want %v", listed[0].LastSuccessAt, last)
	}
	if listed[0].LastUsedAt == nil || !listed[0].LastUsedAt.Equal(last) {
		t.Fatalf("listed last used = %v, want %v", listed[0].LastUsedAt, last)
	}
	view, _ := svc.GetSession(ctx, sess.ID)
	if view.LastSuccessAt == nil || !view.LastSuccessAt.Equal(last) {
		t.Fatalf("GetSession last success = %v, want %v", view.LastSuccessAt, last)
	}

	// After a minute the next success refreshes the row, so a restart does
	// not fall back to a stale value.
	later := start.Add(61 * time.Second)
	pool.RecordSuccess(ctx, sess.ID, later)
	if got := healthWriteCount(repo); got != 2 {
		t.Fatalf("writes after a minute = %d, want 2", got)
	}
	row, _ = repo.GetSession(ctx, sess.ID)
	if row.LastSuccessAt == nil || !row.LastSuccessAt.Equal(later) {
		t.Fatalf("stored last success = %v, want %v", row.LastSuccessAt, later)
	}
}

// A probe that found metadata and audio is remembered as passed - without
// making the session healthy - so the view can say the test succeeded.
func TestPassedProbeIsShownOnTheSession(t *testing.T) {
	svc, _, _, pool, _ := setupTestService(t)
	ctx := context.Background()
	now := time.Date(2026, 11, 27, 11, 50, 0, 0, time.UTC)
	pool.SetNow(func() time.Time { return now })

	sess, _ := svc.CreateSession(ctx, mediasession.CreateSessionRequest{Name: "Konto 1"})
	_, _, _ = svc.UploadCookies(ctx, sess.ID, validNetscapeCookie("probe-passed"))

	_, view, err := svc.ProbeSession(ctx, sess.ID)
	if err != nil {
		t.Fatalf("ProbeSession: %v", err)
	}
	if view.HealthStatus == mediasession.HealthHealthy {
		t.Fatal("a probe made the session healthy")
	}
	if !view.LastProbeOK || view.LastProbeFailure != "" || view.LastProbeAt == nil {
		t.Fatalf("view = %+v, want a passed probe", view)
	}
	listed, _ := svc.ListSessions(ctx)
	if len(listed) != 1 || !listed[0].LastProbeOK {
		t.Fatalf("list = %+v", listed)
	}
}
