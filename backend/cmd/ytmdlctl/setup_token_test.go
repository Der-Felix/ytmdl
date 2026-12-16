package main

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"ytdm/backend/cmd/ytmdlctl/internal/runner"
)

const (
	oldSetupToken = "1111111111111111111111111111111111111111"
	newSetupToken = "abcdef0123456789abcdef0123456789abcdef01"
)

var userCountQuery = []string{"compose", "-f", "compose.yaml", "exec", "-T", "db", "psql", "-U", "ytmdl", "-d", "ytmdl", "-t", "-A", "-c", "SELECT count(*) FROM users;"}

// setupTokenFixture registers a running backend whose database holds the
// given number of accounts.
func setupTokenFixture(t *testing.T, bin string, running bool, accounts string) (string, *runner.FakeProcessRunner) {
	t.Helper()
	t.Setenv("POSTGRES_USER", "")
	t.Setenv("POSTGRES_DB", "")
	dir := t.TempDir()
	_ = os.WriteFile(filepath.Join(dir, "compose.yaml"), []byte("services: {}"), 0o644)
	fake := runner.NewFake()
	services := "db\n"
	if running {
		services = "db\nbackend\nfrontend\n"
	}
	fake.Register(bin, []string{"compose", "-f", "compose.yaml", "ps", "--format", "{{.Service}}"}, &runner.RunResult{Stdout: []byte(services)}, nil)
	fake.Register(bin, userCountQuery, &runner.RunResult{Stdout: []byte(accounts + "\n")}, nil)
	fake.Register(bin, []string{"compose", "-f", "compose.yaml", "ps", "-q", "backend"}, &runner.RunResult{Stdout: []byte("cid123\n")}, nil)
	return dir, fake
}

func runSetupTokenCLI(t *testing.T, dir, bin string, fake *runner.FakeProcessRunner) (int, string, string) {
	t.Helper()
	var stdout, stderr bytes.Buffer
	code := runCLIWithDeps(context.Background(), []string{"--project-dir", dir, "--engine", bin, "--file", "compose.yaml", "setup-token"}, &stdout, &stderr, CLIDependencies{Runner: fake})
	return code, stdout.String(), stderr.String()
}

// The token of the current start is printed alone and unredacted, read only
// from the log since the container started, and the last one wins.
func TestSetupTokenPrintsTheLatestTokenOfTheCurrentStart(t *testing.T) {
	for _, tc := range []struct{ bin, startedAt, since string }{
		{"docker", "2026-12-16T10:20:30.123456789Z", "2026-12-16T10:20:30.123456789Z"},
		{"podman", "2026-12-16 11:20:30.5 +0100 CET", "2026-12-16T10:20:30.5Z"},
	} {
		t.Run(tc.bin, func(t *testing.T) {
			dir, fake := setupTokenFixture(t, tc.bin, true, "0")
			fake.Register(tc.bin, []string{"inspect", "--format", "{{.State.StartedAt}}", "cid123"}, &runner.RunResult{Stdout: []byte(tc.startedAt + "\n")}, nil)
			log := `{"level":"WARN","msg":"no account exists yet","setup_token":"` + oldSetupToken + "\"}\n" +
				`time=2026-12-16T10:20:31Z level=WARN msg="no account exists yet" setup_token=` + newSetupToken + "\n"
			fake.Register(tc.bin, []string{"logs", "--since", tc.since, "cid123"}, &runner.RunResult{Stdout: []byte(log)}, nil)

			code, stdout, stderr := runSetupTokenCLI(t, dir, tc.bin, fake)
			if code != 0 {
				t.Fatalf("exit %d; stderr: %s", code, stderr)
			}
			if stdout != newSetupToken+"\n" {
				t.Fatalf("stdout = %q, want the latest token alone", stdout)
			}
			if strings.Contains(stdout+stderr, "REDACTED") {
				t.Fatal("the token was redacted")
			}
		})
	}
}

func TestSetupTokenSaysWhenTheInstanceIsSetUp(t *testing.T) {
	dir, fake := setupTokenFixture(t, "docker", true, "1")
	code, stdout, stderr := runSetupTokenCLI(t, dir, "docker", fake)
	if code != 1 || stdout != "" || !strings.Contains(stderr, "already set up") {
		t.Fatalf("exit %d, stdout %q, stderr %q", code, stdout, stderr)
	}
}

func TestSetupTokenSaysWhenTheBackendIsNotRunning(t *testing.T) {
	dir, fake := setupTokenFixture(t, "podman", false, "0")
	code, stdout, stderr := runSetupTokenCLI(t, dir, "podman", fake)
	if code != 1 || stdout != "" || !strings.Contains(stderr, "not running") {
		t.Fatalf("exit %d, stdout %q, stderr %q", code, stdout, stderr)
	}
}

// ytmdlctl does not manage the single image; it says so instead of calling a
// running stack stopped.
func TestSetupTokenNamesTheSingleImageInstallation(t *testing.T) {
	dir, fake := setupTokenFixture(t, "docker", false, "0")
	fake.Register("docker", []string{"compose", "-f", "compose.yaml", "ps", "--format", "{{.Service}}"}, &runner.RunResult{Stdout: []byte("db\nytmdl\n")}, nil)
	code, stdout, stderr := runSetupTokenCLI(t, dir, "docker", fake)
	if code != 1 || stdout != "" || !strings.Contains(stderr, "single-image") || strings.Contains(stderr, "not running") {
		t.Fatalf("exit %d, stdout %q, stderr %q", code, stdout, stderr)
	}
}

func TestSetupTokenSaysWhenTheLogHoldsNone(t *testing.T) {
	dir, fake := setupTokenFixture(t, "docker", true, "0")
	fake.Register("docker", []string{"inspect", "--format", "{{.State.StartedAt}}", "cid123"}, &runner.RunResult{Stdout: []byte("2026-12-16T10:20:30Z\n")}, nil)
	fake.Register("docker", []string{"logs", "--since", "2026-12-16T10:20:30Z", "cid123"}, &runner.RunResult{Stdout: []byte(`{"level":"INFO","msg":"library ready"}` + "\n")}, nil)
	code, stdout, stderr := runSetupTokenCLI(t, dir, "docker", fake)
	if code != 1 || stdout != "" || !strings.Contains(stderr, "no setup token found") {
		t.Fatalf("exit %d, stdout %q, stderr %q", code, stdout, stderr)
	}
}

func TestUsageListsSetupToken(t *testing.T) {
	var buf bytes.Buffer
	printUsage(&buf)
	if !strings.Contains(buf.String(), "setup-token") {
		t.Fatal("help does not list setup-token")
	}
}
