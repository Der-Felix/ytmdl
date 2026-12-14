package mediasession

import (
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/provider"
)

func TestWorkerCapacityCountsUsableSessions(t *testing.T) {
	now := time.Date(2026, 12, 14, 12, 0, 0, 0, time.UTC)
	past := now.Add(-time.Minute)
	future := now.Add(10 * time.Minute)
	session := func(id string, enabled bool, health HealthStatus, cooldown *time.Time) Session {
		return Session{
			ID:             id,
			ProviderFamily: provider.FamilyYouTube,
			Name:           id,
			CookieRef:      CookieRefPrefix + id,
			Enabled:        enabled,
			HealthStatus:   health,
			CooldownUntil:  cooldown,
		}
	}
	sessions := []Session{
		session("healthy-a", true, HealthHealthy, nil),
		session("healthy-b", true, HealthHealthy, nil),
		session("unknown", true, HealthUnknown, nil),
		session("cooling", true, HealthRateLimited, &future),
		session("cooldown-over", true, HealthBotChallenge, &past),
		session("auth-failed", true, HealthAuthFailed, nil),
		session("disabled", false, HealthHealthy, nil),
	}
	ids := make([]string, 0, len(sessions))
	for _, s := range sessions {
		ids = append(ids, s.ID)
	}

	cfg := DefaultPoolConfig(provider.FamilyYouTube)
	cfg.MaxLeasesPerSession = 2
	pool := NewSessionPool(cfg, createTestStorage(t, ids...), newMockRepo(sessions), nil)
	pool.SetNow(func() time.Time { return now })
	pool.SetSyncPersist(true)
	pool.ReloadSessions(sessions)

	// Two healthy sessions with two leases each, one unknown and one whose
	// cooldown has run out may each be probed once: 2+2+1+1.
	capacity, configured := pool.WorkerCapacity()
	if !configured || capacity != 6 {
		t.Fatalf("WorkerCapacity() = %d, %v; want 6, true", capacity, configured)
	}

	pool.RecordPlatformFailure(apperr.New(apperr.CodeProviderRateLimited, "IP blocked"), 10*time.Minute)
	capacity, configured = pool.WorkerCapacity()
	if !configured || capacity != 0 {
		t.Fatalf("during a platform cooldown WorkerCapacity() = %d, %v; want 0, true", capacity, configured)
	}
}

func TestWorkerCapacityWithoutSessions(t *testing.T) {
	pool := NewSessionPool(DefaultPoolConfig(provider.FamilyYouTube), createTestStorage(t), newMockRepo(nil), nil)
	pool.ReloadSessions(nil)
	if capacity, configured := pool.WorkerCapacity(); configured || capacity != 0 {
		t.Fatalf("WorkerCapacity() = %d, %v; want 0, false", capacity, configured)
	}

	var nilPool *SessionPool
	if capacity, configured := nilPool.WorkerCapacity(); configured || capacity != 0 {
		t.Fatalf("nil pool WorkerCapacity() = %d, %v; want 0, false", capacity, configured)
	}
}
