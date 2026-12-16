package auth_test

import (
	"context"
	"errors"
	"strings"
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
	// accept makes SetupFirstAdmin succeed without changing count, so a
	// second setup is not stopped by an existing account.
	accept bool
}

func (u *setupUsers) Count(context.Context) (int, error) { return u.count, nil }

func (u *setupUsers) SetupFirstAdmin(context.Context, auth.User) error {
	u.setupCalls++
	if u.accept {
		return nil
	}
	return errors.New("the test repository stores nothing")
}

type setupSessions struct {
	auth.SessionsRepository
}

func (setupSessions) Create(context.Context, auth.Session) error { return nil }

func newSetupService(t *testing.T, users *setupUsers) *auth.Service {
	t.Helper()
	limiter := auth.NewLimiter(5, 5*time.Minute)
	t.Cleanup(limiter.Close)
	return auth.NewService(users, setupSessions{}, limiter, nil)
}

// withToken returns setupRequest carrying token.
func withToken(token string) auth.SetupRequest {
	req := setupRequest
	req.SetupToken = token
	return req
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
	request := withToken(prepareToken(t, svc))

	for range 5 {
		if _, err := svc.Setup(ctx, request, "203.0.113.7", "test"); apperr.CodeOf(err) == apperr.CodeRateLimited {
			t.Fatal("an attempt within the limit was refused")
		}
	}
	if _, err := svc.Setup(ctx, request, "203.0.113.7", "test"); apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatalf("got %v, want %s", err, apperr.CodeRateLimited)
	}
	if users.setupCalls != 5 {
		t.Fatalf("setup reached the repository %d times, want 5", users.setupCalls)
	}
	if _, err := svc.Setup(ctx, request, "203.0.113.8", "test"); apperr.CodeOf(err) == apperr.CodeRateLimited {
		t.Fatal("another address was refused as well")
	}
}

func prepareToken(t *testing.T, svc *auth.Service) string {
	t.Helper()
	token, err := svc.PrepareSetupToken(context.Background())
	if err != nil {
		t.Fatalf("prepare setup token: %v", err)
	}
	return token
}

// The token is the only thing that ties the first account to someone who can
// read the server log, so a missing or wrong one ends the request before the
// password is hashed. The repository call follows the hash.
func TestSetupWithoutTheRightTokenIsRefusedBeforeHashing(t *testing.T) {
	users := &setupUsers{}
	svc := newSetupService(t, users)
	token := prepareToken(t, svc)

	for i, submitted := range []string{"", "0000000000000000000000000000000000000000", token[:len(token)-1], token + "0"} {
		_, err := svc.Setup(context.Background(), withToken(submitted), "203.0.113.20", "test")
		if apperr.CodeOf(err) != apperr.CodeSetupTokenInvalid {
			t.Fatalf("attempt %d: got %v, want %s", i, err, apperr.CodeSetupTokenInvalid)
		}
		if strings.Contains(err.Error(), token) {
			t.Fatal("the error names the setup token")
		}
	}
	if users.setupCalls != 0 {
		t.Fatalf("setup reached the repository %d times, want 0", users.setupCalls)
	}
}

// Wrong tokens count against the per-address limit like any other attempt,
// and once it is reached even the right token gets 429.
func TestWrongSetupTokensUseUpTheLimit(t *testing.T) {
	users := &setupUsers{accept: true}
	svc := newSetupService(t, users)
	token := prepareToken(t, svc)
	ctx := context.Background()

	for range 5 {
		if _, err := svc.Setup(ctx, withToken("wrong"), "203.0.113.30", "test"); apperr.CodeOf(err) != apperr.CodeSetupTokenInvalid {
			t.Fatalf("got %v, want %s", err, apperr.CodeSetupTokenInvalid)
		}
	}
	_, err := svc.Setup(ctx, withToken(token), "203.0.113.30", "test")
	if apperr.CodeOf(err) != apperr.CodeRateLimited {
		t.Fatalf("got %v, want %s", err, apperr.CodeRateLimited)
	}
	if apperr.HTTPStatus(apperr.CodeOf(err)) != 429 {
		t.Fatalf("rate limit answers %d, want 429", apperr.HTTPStatus(apperr.CodeOf(err)))
	}
	if users.setupCalls != 0 {
		t.Fatalf("setup reached the repository %d times, want 0", users.setupCalls)
	}
}

// Without a token in this process (the database was emptied while the server
// ran) setup is refused rather than left open.
func TestSetupFailsClosedWithoutAToken(t *testing.T) {
	users := &setupUsers{accept: true}
	svc := newSetupService(t, users)

	_, err := svc.Setup(context.Background(), withToken("anything"), "203.0.113.40", "test")
	if apperr.CodeOf(err) != apperr.CodeSetupTokenUnavailable {
		t.Fatalf("got %v, want %s", err, apperr.CodeSetupTokenUnavailable)
	}
	if !strings.Contains(err.Error(), "neu") {
		t.Fatalf("the message does not say that a restart helps: %v", err)
	}
	if users.setupCalls != 0 {
		t.Fatalf("setup reached the repository %d times, want 0", users.setupCalls)
	}
}

// A successful setup uses the token up.
func TestSetupTokenIsGoneAfterSetup(t *testing.T) {
	users := &setupUsers{accept: true}
	svc := newSetupService(t, users)
	token := prepareToken(t, svc)
	ctx := context.Background()

	if _, err := svc.Setup(ctx, withToken(token), "203.0.113.50", "test"); err != nil {
		t.Fatalf("setup with the right token: %v", err)
	}
	_, err := svc.Setup(ctx, withToken(token), "203.0.113.50", "test")
	if apperr.CodeOf(err) != apperr.CodeSetupTokenUnavailable {
		t.Fatalf("second setup: got %v, want %s", err, apperr.CodeSetupTokenUnavailable)
	}
}

// An instance that already has an account gets no token at all.
func TestNoSetupTokenOnceAnAccountExists(t *testing.T) {
	svc := newSetupService(t, &setupUsers{count: 1})
	if token := prepareToken(t, svc); token != "" {
		t.Fatal("a token was created although an account exists")
	}
}

// The token carries at least 128 bits and is one copyable word; every start
// makes a new one.
func TestSetupTokenShape(t *testing.T) {
	svc := newSetupService(t, &setupUsers{})
	first, second := prepareToken(t, svc), prepareToken(t, svc)
	if len(first) != 2*auth.SetupTokenBytes || auth.SetupTokenBytes < 16 {
		t.Fatalf("token length %d", len(first))
	}
	for _, r := range first {
		if !strings.ContainsRune("0123456789abcdef", r) {
			t.Fatalf("token has character %q", r)
		}
	}
	if first == second {
		t.Fatal("two tokens are equal")
	}
	// Only the newest token is accepted.
	if _, err := svc.Setup(context.Background(), withToken(first), "203.0.113.60", "test"); apperr.CodeOf(err) != apperr.CodeSetupTokenInvalid {
		t.Fatalf("old token: got %v, want %s", err, apperr.CodeSetupTokenInvalid)
	}
}
