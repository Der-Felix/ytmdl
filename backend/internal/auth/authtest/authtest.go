// Package authtest helps tests through the first-administrator setup. It goes
// the way a real client goes, with the setup token the server would write to
// its log, so production code needs no way around the token.
package authtest

import (
	"context"
	"testing"

	"ytdm/backend/internal/auth"
)

// Setup creates the setup token, as the server does at startup, and runs the
// first-administrator setup with it.
func Setup(ctx context.Context, svc *auth.Service, req auth.SetupRequest, ip, userAgent string) (*auth.AuthResult, error) {
	token, err := svc.PrepareSetupToken(ctx)
	if err != nil {
		return nil, err
	}
	req.SetupToken = token
	return svc.Setup(ctx, req, ip, userAgent)
}

// Token creates the setup token for a test that sends the setup request over
// HTTP. It fails the test when an account already exists.
func Token(t testing.TB, svc *auth.Service) string {
	t.Helper()
	token, err := svc.PrepareSetupToken(context.Background())
	if err != nil {
		t.Fatalf("prepare setup token: %v", err)
	}
	if token == "" {
		t.Fatal("no setup token: an account already exists")
	}
	return token
}
