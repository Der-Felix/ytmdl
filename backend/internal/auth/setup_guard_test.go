package auth_test

import (
	"context"
	"errors"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/auth"
)

// setupUsers answers only what Setup needs. Every other repository call hits
// the nil embedded interface and panics, which is the point: these tests are
// about what Setup must not reach.
type setupUsers struct {
	auth.UsersRepository
	count      int
	setupCalls int
}

func (u *setupUsers) Count(context.Context) (int, error) { return u.count, nil }

func (u *setupUsers) SetupFirstAdmin(context.Context, auth.User) error {
	u.setupCalls++
	return errors.New("the test repository stores nothing")
}

func newSetupService(t *testing.T, users *setupUsers) *auth.Service {
	t.Helper()
	limiter := auth.NewLimiter(5, 5*time.Minute)
	t.Cleanup(limiter.Close)
	return auth.NewService(users, nil, limiter, nil)
}

var setupRequest = auth.SetupRequest{Username: "first_admin", Password: "fixture_password_123"}

// Setup needs no sign-in and hashing a password is expensive, so a finished
// setup must be refused before the password is hashed. The repository call
// follows the hash; never reaching it shows the request ended before both.
func TestSetupIsRefusedBeforeHashingOnceAnAccountExists(t *testing.T) {
	users := &setupUsers{count: 1}
	svc := newSetupService(t, users)

	for range 20 {
		_, err := svc.Setup(context.Background(), setupRequest, "203.0.113.7", "test")
		if apperr.CodeOf(err) != apperr.CodeSetupCompleted {
			t.Fatalf("got %v, want %s", err, apperr.CodeSetupCompleted)
		}
	}
	if users.setupCalls != 0 {
		t.Fatalf("setup reached the repository %d times, want 0", users.setupCalls)
	}
}

// On an instance that still waits for its first account, attempts are counted
// per address like sign-ins.
func TestSetupAttemptsAreLimitedPerAddress(t *testing.T) {
	users := &setupUsers{}
	svc := newSetupService(t, users)
	ctx := context.Background()

	for range 5 {
		if _, err := svc.Setup(ctx, setupRequest, "203.0.113.7", "test"); apperr.CodeOf(err) == apperr.CodeRateLimited {
			t.Fatal("an attempt within the limit was refused")
		}
	}
	if _, err := svc.Setup(ctx, setupRequest, "203.0.113.7", "test"); apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatalf("got %v, want %s", err, apperr.CodeRateLimited)
	}
	if users.setupCalls != 5 {
		t.Fatalf("setup reached the repository %d times, want 5", users.setupCalls)
	}
	if _, err := svc.Setup(ctx, setupRequest, "203.0.113.8", "test"); apperr.CodeOf(err) == apperr.CodeRateLimited {
		t.Fatal("another address was refused as well")
	}
}
