package discovery_test

import (
	"context"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"ytdm/backend/cmd/ytmdlctl/internal/discovery"
	"ytdm/backend/cmd/ytmdlctl/internal/engine"
	"ytdm/backend/cmd/ytmdlctl/internal/runner"
)

func TestCheckBackendHealthSuccess(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		// Not the bare "ytmdlctl/<word>" of 1.14 and older, to which a newer
		// server still tells its version.
		if r.Header.Get("User-Agent") != "ytmdlctl/test-v1 (version-by-exec)" {
			t.Errorf("User-Agent = %q, want ytmdlctl/test-v1 (version-by-exec)", r.Header.Get("User-Agent"))
		}
		if r.URL.Path != "/api/v1/health" {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write([]byte(`{
			"data": {
				"status": "ok",
				"version": "0.15.0",
				"uptime_seconds": 120,
				"checks": {
					"database": {"ok": true}
				}
			}
		}`))
	}))
	defer server.Close()

	ctx := context.Background()
	client := discovery.NewHealthClient(server.URL, "test-v1", nil)

	h, err := client.Check(ctx)
	if err != nil {
		t.Fatalf("Check failed: %v", err)
	}

	if h.Status != "ok" {
		t.Errorf("Status = %q, want ok", h.Status)
	}
	if h.Version != "0.15.0" {
		t.Errorf("Version = %q, want 0.15.0", h.Version)
	}
	if !h.DatabaseHealthy {
		t.Errorf("DatabaseHealthy = false, want true")
	}
}

func TestCheckBackendHealthVersionMismatch(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusOK)
		_, _ = w.Write([]byte(`{"data":{"status":"ok","version":"0.15.0","checks":{"database":{"ok":true}}}}`))
	}))
	defer server.Close()

	ctx := context.Background()
	client := discovery.NewHealthClient(server.URL, "dev", nil)

	h, err := client.Check(ctx)
	if err != nil {
		t.Fatalf("Check failed: %v", err)
	}

	// Compare with configured version "0.16.0"
	mismatch := h.CheckVersionMismatch("0.16.0")
	if !mismatch {
		t.Error("expected version mismatch between running 0.15.0 and configured 0.16.0")
	}

	// Compare with configured version "0.15.0"
	mismatch = h.CheckVersionMismatch("0.15.0")
	if mismatch {
		t.Error("did not expect version mismatch for identical version 0.15.0")
	}
}

func TestCheckBackendHealthServiceUnavailable(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusServiceUnavailable)
		_, _ = w.Write([]byte(`{"data":{"status":"unavailable","version":"0.15.0","checks":{"database":{"ok":false}}}}`))
	}))
	defer server.Close()

	ctx := context.Background()
	client := discovery.NewHealthClient(server.URL, "dev", nil)

	h, err := client.Check(ctx)
	if err != nil {
		t.Fatalf("Check returned err: %v", err)
	}

	if h.Status != "unavailable" {
		t.Errorf("Status = %q, want unavailable", h.Status)
	}
	if h.DatabaseHealthy {
		t.Error("expected DatabaseHealthy = false")
	}
}

func TestHealthCrossOriginRedirectRejected(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "https://external-malicious.com/api/v1/health", http.StatusFound)
	}))
	defer server.Close()

	client := discovery.NewHealthClient(server.URL, "dev", nil)
	_, err := client.Check(context.Background())
	if err == nil || !strings.Contains(err.Error(), "cross-origin redirect") {
		t.Errorf("expected cross-origin redirect error, got: %v", err)
	}
}

// A 1.15 server tells a client without a session only its status and
// whether the database answers. That still parses; the version stays empty.
func TestCheckBackendHealthWithoutVersion(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		_, _ = w.Write([]byte(`{"data":{"status":"ok","checks":{"database":{"ok":true}}}}`))
	}))
	defer server.Close()

	health, err := discovery.NewHealthClient(server.URL, "test", nil).Check(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if health.Status != "ok" || !health.DatabaseHealthy || health.Version != "" {
		t.Fatalf("health = %+v, want ok, database healthy, no version", health)
	}
}

func TestQueryBackendVersion(t *testing.T) {
	command := []string{"compose", "-f", "compose.yaml", "exec", "-T", "backend", "/app/musicdl", "-version"}
	cases := []struct {
		name    string
		result  *runner.RunResult
		want    string
		wantErr bool
	}{
		{"release", &runner.RunResult{Stdout: []byte("1.15.0\n")}, "1.15.0", false},
		{"candidate", &runner.RunResult{Stdout: []byte("1.15.0-rc.1\n")}, "1.15.0-rc.1", false},
		{"failed", &runner.RunResult{ExitCode: 1, Stdout: []byte("1.15.0\n")}, "", true},
		{"not a version", &runner.RunResult{Stdout: []byte("starting server\n")}, "", true},
		{"empty", &runner.RunResult{}, "", true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fake := runner.NewFake()
			fake.Register("docker", command, tc.result, nil)
			got, err := discovery.QueryBackendVersion(context.Background(), engine.NewDocker(fake), ".", "compose.yaml")
			if (err != nil) != tc.wantErr || got != tc.want {
				t.Fatalf("QueryBackendVersion = %q, %v; want %q, error %v", got, err, tc.want, tc.wantErr)
			}
		})
	}
}
