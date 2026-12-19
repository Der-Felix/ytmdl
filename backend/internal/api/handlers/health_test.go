package handlers

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"slices"
	"strings"
	"testing"
	"time"

	"ytdm/backend/internal/api/middleware"
	"ytdm/backend/internal/auth"
	"ytdm/backend/internal/auth/authtest"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/provider"
)

type healthPinger struct {
	err   error
	calls int
}

func (p *healthPinger) PingContext(context.Context) error {
	p.calls++
	return p.err
}

type healthChecker struct {
	err   error
	calls int
}

func (c *healthChecker) Available(context.Context) error {
	c.calls++
	return c.err
}

// healthProvider exposes an availability probe that would represent an
// external provider request. The health endpoint must never invoke it.
type healthProvider struct {
	availabilityCalls int
}

func (*healthProvider) Name() string { return "health-test-provider" }

func (*healthProvider) SearchArtists(context.Context, string) ([]music.Artist, error) {
	panic("health endpoint called provider SearchArtists")
}

func (*healthProvider) GetArtist(context.Context, string) (*music.Artist, error) {
	panic("health endpoint called provider GetArtist")
}

func (*healthProvider) GetDiscography(context.Context, string) ([]music.Release, error) {
	panic("health endpoint called provider GetDiscography")
}

func (*healthProvider) GetRelease(context.Context, string) (*music.Release, error) {
	panic("health endpoint called provider GetRelease")
}

func (*healthProvider) GetReleaseTracks(context.Context, string) ([]music.Track, error) {
	panic("health endpoint called provider GetReleaseTracks")
}

func (p *healthProvider) Available(context.Context) error {
	p.availabilityCalls++
	return nil
}

type healthResponse struct {
	Data struct {
		Status string                 `json:"status"`
		Checks map[string]checkResult `json:"checks"`
	} `json:"data"`
}

func TestHealthDatabaseFailureReturnsServiceUnavailable(t *testing.T) {
	database := &healthPinger{err: errors.New("database is unavailable")}
	tool := &healthChecker{}
	providerProbe := &healthProvider{}
	h := newHealthTestHandler(database, tool, providerProbe)

	response := requestHealth(t, h, "/api/v1/health")

	if response.Code != http.StatusServiceUnavailable {
		t.Fatalf("status code = %d, want %d", response.Code, http.StatusServiceUnavailable)
	}
	body := decodeHealthResponse(t, response)
	if body.Data.Status != "unavailable" {
		t.Errorf("health status = %q, want %q", body.Data.Status, "unavailable")
	}
	if result := body.Data.Checks["database"]; result.OK {
		t.Errorf("database check = %+v, want a failed check", result)
	}
	assertProviderWasNotProbed(t, providerProbe)
}

func TestHealthToolFailureIsDegradedButStillHealthy(t *testing.T) {
	database := &healthPinger{}
	tool := &healthChecker{err: errors.New("tool is unavailable")}
	providerProbe := &healthProvider{}
	h := newHealthTestHandler(database, tool, providerProbe)

	response := requestHealth(t, h, "/api/v1/health")

	if response.Code != http.StatusOK {
		t.Fatalf("status code = %d, want %d", response.Code, http.StatusOK)
	}
	body := decodeHealthResponse(t, response)
	if body.Data.Status != "degraded" {
		t.Errorf("health status = %q, want %q", body.Data.Status, "degraded")
	}
	if result := body.Data.Checks["ffmpeg"]; result.OK {
		t.Errorf("ffmpeg check = %+v, want a failed check", result)
	}
	assertProviderWasNotProbed(t, providerProbe)
}

func TestHealthEssentialScopeSkipsExternalChecks(t *testing.T) {
	database := &healthPinger{}
	tool := &healthChecker{err: errors.New("must not be observed")}
	providerProbe := &healthProvider{}
	h := newHealthTestHandler(database, tool, providerProbe)

	response := requestHealth(t, h, "/api/v1/health?scope=essential")

	if response.Code != http.StatusOK {
		t.Fatalf("status code = %d, want %d", response.Code, http.StatusOK)
	}
	body := decodeHealthResponse(t, response)
	if body.Data.Status != "ok" {
		t.Errorf("health status = %q, want %q", body.Data.Status, "ok")
	}
	if database.calls != 1 {
		t.Errorf("database ping calls = %d, want 1", database.calls)
	}
	if tool.calls != 0 {
		t.Errorf("tool availability calls = %d, want 0", tool.calls)
	}
	if _, exists := body.Data.Checks["ffmpeg"]; exists {
		t.Error("essential checks unexpectedly contain ffmpeg")
	}
	assertProviderWasNotProbed(t, providerProbe)
}

func newHealthTestHandler(database Pinger, tool Checker, providerProbe *healthProvider) *Handlers {
	registry := provider.NewRegistry()
	registry.RegisterMetadata(providerProbe)
	return &Handlers{
		deps: Deps{
			Database:  database,
			Registry:  registry,
			Tools:     map[string]Checker{"ffmpeg": tool},
			Version:   "test",
			StartedAt: time.Now(),
		},
		healthCache: make(map[string]checkResult),
	}
}

// requestHealth asks as a signed-in user, who gets the full answer.
func requestHealth(t *testing.T, h *Handlers, target string) *httptest.ResponseRecorder {
	t.Helper()
	request := httptest.NewRequest(http.MethodGet, target, nil)
	user := &auth.User{ID: "health-user", Username: "listener", Role: auth.RoleUser, Enabled: true}
	request = request.WithContext(middleware.ContextWithUser(request.Context(), user))
	recorder := httptest.NewRecorder()
	h.Health(recorder, request)
	return recorder
}

// requestHealthSignedOut asks without a session, like a container check.
func requestHealthSignedOut(t *testing.T, h *Handlers, target, userAgent string) *httptest.ResponseRecorder {
	t.Helper()
	request := httptest.NewRequest(http.MethodGet, target, nil)
	if userAgent != "" {
		request.Header.Set("User-Agent", userAgent)
	}
	recorder := httptest.NewRecorder()
	h.Health(recorder, request)
	return recorder
}

func decodeHealthResponse(t *testing.T, recorder *httptest.ResponseRecorder) healthResponse {
	t.Helper()
	var body healthResponse
	if err := json.NewDecoder(recorder.Body).Decode(&body); err != nil {
		t.Fatalf("decode health response: %v", err)
	}
	return body
}

func assertProviderWasNotProbed(t *testing.T, providerProbe *healthProvider) {
	t.Helper()
	if providerProbe.availabilityCalls != 0 {
		t.Errorf("provider availability calls = %d, want 0", providerProbe.availabilityCalls)
	}
}

// fieldSet lists the fields of a health answer: those of data and, for every
// check, its own, as "checks.<name>.<field>".
func fieldSet(t *testing.T, recorder *httptest.ResponseRecorder) []string {
	t.Helper()
	var body struct {
		Data map[string]json.RawMessage `json:"data"`
	}
	if err := json.Unmarshal(recorder.Body.Bytes(), &body); err != nil {
		t.Fatalf("decode health response: %v", err)
	}
	var fields []string
	for name, raw := range body.Data {
		fields = append(fields, name)
		if name != "checks" {
			continue
		}
		var checks map[string]map[string]json.RawMessage
		if err := json.Unmarshal(raw, &checks); err != nil {
			t.Fatalf("decode checks: %v", err)
		}
		for check, result := range checks {
			for field := range result {
				fields = append(fields, "checks."+check+"."+field)
			}
		}
	}
	slices.Sort(fields)
	return fields
}

// The exact fields of every health answer. A stranger learns the overall
// status and whether the database answers, nothing else; signed in, the
// answer keeps every field it had, details included. The status codes do not
// depend on the session.
func TestHealthFieldsWithAndWithoutSignIn(t *testing.T) {
	signedIn := []string{
		"checks", "checks.application.ok", "checks.database.ok", "checks.ffmpeg.detail", "checks.ffmpeg.ok",
		"features", "status", "uptime_seconds", "version",
	}
	signedInEssential := []string{
		"checks", "checks.application.ok", "checks.database.ok", "features", "status", "uptime_seconds", "version",
	}
	stranger := []string{"checks", "checks.database.ok", "status"}
	strangerDatabaseDown := stranger
	signedInDatabaseDown := []string{
		"checks", "checks.application.ok", "checks.database.detail", "checks.database.ok", "checks.ffmpeg.detail",
		"checks.ffmpeg.ok", "features", "status", "uptime_seconds", "version",
	}

	cases := []struct {
		name       string
		database   error
		target     string
		signedIn   bool
		wantCode   int
		wantStatus string
		wantFields []string
	}{
		{"signed in", nil, "/api/v1/health", true, http.StatusOK, "degraded", signedIn},
		{"signed in, essential", nil, "/api/v1/health?scope=essential", true, http.StatusOK, "ok", signedInEssential},
		{"stranger", nil, "/api/v1/health", false, http.StatusOK, "degraded", stranger},
		{"stranger, essential", nil, "/api/v1/health?scope=essential", false, http.StatusOK, "ok", stranger},
		{"signed in, database down", errors.New("connection refused"), "/api/v1/health", true, http.StatusServiceUnavailable, "unavailable", signedInDatabaseDown},
		{"stranger, database down", errors.New("connection refused"), "/api/v1/health", false, http.StatusServiceUnavailable, "unavailable", strangerDatabaseDown},
		{"stranger, essential, database down", errors.New("connection refused"), "/api/v1/health?scope=essential", false, http.StatusServiceUnavailable, "unavailable", strangerDatabaseDown},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			// The tool fails, so a full check is degraded and has a detail.
			h := newHealthTestHandler(&healthPinger{err: tc.database}, &healthChecker{err: errors.New("ffmpeg is missing")}, &healthProvider{})
			var recorder *httptest.ResponseRecorder
			if tc.signedIn {
				recorder = requestHealth(t, h, tc.target)
			} else {
				recorder = requestHealthSignedOut(t, h, tc.target, "Mozilla/5.0")
			}
			if recorder.Code != tc.wantCode {
				t.Fatalf("status code = %d, want %d", recorder.Code, tc.wantCode)
			}
			if got := recorder.Header().Get("Cache-Control"); got != "no-store" {
				t.Errorf("Cache-Control = %q, want no-store", got)
			}
			fields := fieldSet(t, recorder)
			if !slices.Equal(fields, tc.wantFields) {
				t.Fatalf("fields = %v\nwant     %v", fields, tc.wantFields)
			}
			body := decodeHealthResponse(t, recorder)
			if body.Data.Status != tc.wantStatus {
				t.Errorf("status = %q, want %q", body.Data.Status, tc.wantStatus)
			}
			if !tc.signedIn && strings.Contains(recorder.Body.String(), "connection refused") {
				t.Error("a stranger was told why the database failed")
			}
		})
	}
}

// ytmdlctl 1.14 and older read the version without signing in to verify an
// update; they still get it, and nobody else does.
func TestHealthVersionForLegacyControlTool(t *testing.T) {
	h := newHealthTestHandler(&healthPinger{}, &healthChecker{}, &healthProvider{})
	// The frontend container of compose.ghcr.yaml; loopback stays trusted.
	middleware.SetTrustedProxies([]string{"127.0.0.1/32", "::1/128", "172.31.250.0/28"})
	t.Cleanup(func() { middleware.SetTrustedProxies(nil) })
	fieldsFor := func(userAgent, remoteAddr, forwardedFor string) map[string]any {
		var body struct {
			Data map[string]any `json:"data"`
		}
		request := httptest.NewRequest(http.MethodGet, "/api/v1/health", nil)
		request.RemoteAddr = remoteAddr
		request.Header.Set("User-Agent", userAgent)
		if forwardedFor != "" {
			request.Header.Set("X-Forwarded-For", forwardedFor)
		}
		recorder := httptest.NewRecorder()
		h.Health(recorder, request)
		if err := json.Unmarshal(recorder.Body.Bytes(), &body); err != nil {
			t.Fatal(err)
		}
		return body.Data
	}
	versionOf := func(userAgent, remoteAddr, forwardedFor string) (string, bool) {
		version, ok := fieldsFor(userAgent, remoteAddr, forwardedFor)["version"].(string)
		return version, ok
	}

	// ytmdlctl 1.14 on the host asks 127.0.0.1:<port>; the frontend passes
	// on what it saw: loopback or a container network's gateway.
	local := []struct{ remote, forwarded string }{
		{"127.0.0.1:40000", ""},
		{"[::1]:40000", ""},
		{"172.31.250.2:40000", "172.31.250.1"}, // Docker: gateway of ytmdl-net
		{"172.31.250.2:40000", "10.89.0.1"},    // Podman's default network range
		{"172.31.250.2:40000", "192.168.1.20"}, // the host's LAN address
		{"172.31.250.2:40000", "fd00::5"},      // unique local IPv6
		{"172.31.250.2:40000", "fe80::1"},      // link-local
		{"10.0.0.7:40000", ""},                 // a private peer, no proxy
	}
	for _, agent := range []string{"ytmdlctl/update", "ytmdlctl/rollback", "ytmdlctl/1.14.1", "ytmdlctl/dev"} {
		for _, c := range local {
			if version, ok := versionOf(agent, c.remote, c.forwarded); !ok || version != "test" {
				t.Errorf("%s from %s (XFF %q): version = %q, %v; want the running version", agent, c.remote, c.forwarded, version, ok)
			}
		}
	}
	// Only the version is added, nothing else of the full answer.
	got := fieldsFor("ytmdlctl/update", "127.0.0.1:40000", "")
	keys := make([]string, 0, len(got))
	for key := range got {
		keys = append(keys, key)
	}
	slices.Sort(keys)
	if strings.Join(keys, ",") != "checks,status,version" {
		t.Errorf("fields for old ytmdlctl = %v, want checks, status and version only", keys)
	}
	if checks, _ := got["checks"].(map[string]any); len(checks) != 1 {
		t.Errorf("checks for old ytmdlctl = %v, want the database check only", got["checks"])
	}

	// Not from outside the local network: a public client behind the trusted
	// frontend, a public peer, and a public peer that claims a private
	// address in X-Forwarded-For without being a trusted proxy.
	remote := []struct{ remote, forwarded string }{
		{"172.31.250.2:40000", "203.0.113.9"},
		{"172.31.250.2:40000", "2001:db8::9"},
		{"198.51.100.4:40000", ""},
		{"198.51.100.4:40000", "127.0.0.1"},
		{"198.51.100.4:40000", "10.0.0.1, 192.168.1.20"},
	}
	for _, c := range remote {
		if version, ok := versionOf("ytmdlctl/update", c.remote, c.forwarded); ok {
			t.Errorf("from %s (XFF %q): got version %q, want none", c.remote, c.forwarded, version)
		}
	}
	// The single image serves the web application itself; ytmdlctl does not
	// manage it, so it never gives the version.
	h.deps.ServesWebApp = true
	if version, ok := versionOf("ytmdlctl/update", "127.0.0.1:40000", ""); ok {
		t.Errorf("single image: got version %q, want none", version)
	}
	h.deps.ServesWebApp = false

	// Other agents never get it, not even from loopback.
	for _, agent := range []string{"", "Mozilla/5.0", "ytmdlctl/1.15.0 (exec)", "curl/8.0 ytmdlctl/1.14.1", "xytmdlctl/1"} {
		if version, ok := versionOf(agent, "127.0.0.1:40000", ""); ok {
			t.Errorf("%q: got version %q, want none", agent, version)
		}
	}
}

// Through the real middleware: a valid session gets the full answer; when the
// database cannot be reached, the session cannot be checked either, and the
// answer is the stranger's, with 503.
func TestHealthSessionThroughAuthenticate(t *testing.T) {
	h, authService := newTestAuthHandlers(t)
	db := dbtest.Open(t)
	h.deps.Database = db
	h.deps.Version = "test"
	setup, err := authtest.Setup(context.Background(), authService, auth.SetupRequest{
		Username: "admin", DisplayName: "Admin", Password: "password_123",
	}, "127.0.0.1", "Test")
	if err != nil {
		t.Fatal(err)
	}
	handler := middleware.Authenticate(authService)(http.HandlerFunc(h.Health))
	askWith := func(ctx context.Context, target, token string) *httptest.ResponseRecorder {
		request := httptest.NewRequest(http.MethodGet, target, nil).WithContext(ctx)
		if token != "" {
			request.AddCookie(&http.Cookie{Name: middleware.SessionCookieName, Value: token})
		}
		recorder := httptest.NewRecorder()
		handler.ServeHTTP(recorder, request)
		return recorder
	}
	ask := func(ctx context.Context, withCookie bool) *httptest.ResponseRecorder {
		request := httptest.NewRequest(http.MethodGet, "/api/v1/health?scope=essential", nil).WithContext(ctx)
		if withCookie {
			request.AddCookie(&http.Cookie{Name: middleware.SessionCookieName, Value: setup.SessionToken})
		}
		recorder := httptest.NewRecorder()
		handler.ServeHTTP(recorder, request)
		return recorder
	}

	full := ask(context.Background(), true)
	if full.Code != http.StatusOK || !slices.Contains(fieldSet(t, full), "version") {
		t.Fatalf("signed in: %d %s", full.Code, full.Body.String())
	}
	anonymous := ask(context.Background(), false)
	if anonymous.Code != http.StatusOK || !slices.Equal(fieldSet(t, anonymous), []string{"checks", "checks.database.ok", "status"}) {
		t.Fatalf("signed out: %d %s", anonymous.Code, anonymous.Body.String())
	}
	// A request whose context is already over reaches no database: neither
	// the session lookup nor the ping succeeds.
	unreachable, cancel := context.WithCancel(context.Background())
	cancel()
	down := ask(unreachable, true)
	if down.Code != http.StatusServiceUnavailable || !slices.Equal(fieldSet(t, down), []string{"checks", "checks.database.ok", "status"}) {
		t.Fatalf("database down: %d %s", down.Code, down.Body.String())
	}

	// A session that ended (expired, signed out, unknown) gets the 401 of
	// every protected route, with and without scope, not the stranger's 200.
	ended := "a-session-token-the-server-does-not-know"
	for _, target := range []string{"/api/v1/health", "/api/v1/health?scope=essential"} {
		stale := askWith(context.Background(), target, ended)
		var body struct {
			Error struct {
				Code string `json:"code"`
			} `json:"error"`
		}
		_ = json.Unmarshal(stale.Body.Bytes(), &body)
		if stale.Code != http.StatusUnauthorized || body.Error.Code != "UNAUTHENTICATED" || strings.Contains(stale.Body.String(), "version") {
			t.Fatalf("%s with an ended session: %d %s", target, stale.Code, stale.Body.String())
		}
	}
	// The session can only be checked with a database; without one an ended
	// session is answered like a stranger, with 503.
	if staleDown := askWith(unreachable, "/api/v1/health", ended); staleDown.Code != http.StatusServiceUnavailable ||
		!slices.Equal(fieldSet(t, staleDown), []string{"checks", "checks.database.ok", "status"}) {
		t.Fatalf("ended session, database down: %d %s", staleDown.Code, staleDown.Body.String())
	}
	// An empty cookie is no session.
	if empty := askWith(context.Background(), "/api/v1/health", ""); empty.Code != http.StatusOK {
		t.Fatalf("no cookie: %d %s", empty.Code, empty.Body.String())
	}
}
