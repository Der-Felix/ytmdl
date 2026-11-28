package mediasession_test

import (
	"context"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/mediasession"
)

// A probe that finds metadata but no audio leaves the session's health alone
// - the session is not at fault - and the row says what the probe found
// instead of only "unknown". A later healthy probe clears it.
func TestProbeWithoutAudioIsShownOnTheSession(t *testing.T) {
	svc, _, _, pool, prober := setupTestService(t)
	ctx := context.Background()
	now := time.Date(2026, 11, 27, 11, 50, 0, 0, time.UTC)
	pool.SetNow(func() time.Time { return now })

	sess, _ := svc.CreateSession(ctx, mediasession.CreateSessionRequest{Name: "Logged in"})
	_, _, _ = svc.UploadCookies(ctx, sess.ID, validNetscapeCookie("probe-outcome"))

	prober.mu.Lock()
	prober.res = &mediasession.ProbeResult{
		Status:          mediasession.HealthUnknown,
		TestedAt:        now,
		MetadataOK:      true,
		FailureCategory: "NO_USABLE_AUDIO_FORMATS",
	}
	prober.err = apperr.New(apperr.CodeMediaVerifyFailed, "no usable audio formats found")
	prober.mu.Unlock()

	_, view, err := svc.ProbeSession(ctx, sess.ID)
	if err != nil {
		t.Fatalf("ProbeSession: %v", err)
	}
	if view.HealthStatus == mediasession.HealthHealthy {
		t.Fatal("a probe without audio made the session healthy")
	}
	if view.LastProbeFailure != "NO_USABLE_AUDIO_FORMATS" || view.LastProbeAt == nil || !view.LastProbeAt.Equal(now) {
		t.Fatalf("view = %+v, want the probe's category", view)
	}
	listed, _ := svc.ListSessions(ctx)
	if len(listed) != 1 || listed[0].LastProbeFailure != "NO_USABLE_AUDIO_FORMATS" {
		t.Fatalf("list = %+v", listed)
	}

	prober.mu.Lock()
	prober.res = &mediasession.ProbeResult{Status: mediasession.HealthHealthy, TestedAt: now.Add(time.Minute), MetadataOK: true, UsableAudioFormats: true}
	prober.err = nil
	prober.mu.Unlock()
	time.Sleep(2100 * time.Millisecond) // the probe endpoint is debounced
	_, view, err = svc.ProbeSession(ctx, sess.ID)
	if err != nil {
		t.Fatalf("second ProbeSession: %v", err)
	}
	if view.LastProbeFailure != "" || view.LastProbeAt != nil {
		t.Fatalf("a healthy probe left the failure on the row: %+v", view)
	}
}
