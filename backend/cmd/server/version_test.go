package main

import (
	"flag"
	"io"
	"os"
	"os/exec"
	"strings"
	"testing"
)

// TestVersionHelperProcess is not a test of its own: the version tests below
// run the test binary again with it, so that run() sees real arguments and a
// real environment.
func TestVersionHelperProcess(t *testing.T) {
	if os.Getenv("YTMDL_VERSION_HELPER") != "1" {
		t.Skip("helper process only")
	}
	args := strings.Fields(os.Getenv("YTMDL_VERSION_ARGS"))
	os.Args = append([]string{"musicdl"}, args...)
	flag.CommandLine = flag.NewFlagSet("musicdl", flag.ContinueOnError)
	flag.CommandLine.SetOutput(io.Discard)
	version = "9.8.7"
	if err := run(); err != nil {
		os.Stderr.WriteString("run: " + err.Error() + "\n")
		os.Exit(2)
	}
	os.Exit(0)
}

// "musicdl version" and "musicdl -version" print the version and exit before
// the configuration is read: without a database URL or library, a real start
// would fail, and a configuration file that cannot be parsed is never opened.
func TestVersionNeedsNoConfigurationOrDatabase(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(dir+"/config.yaml", []byte("server: [this is not a mapping\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, args := range []string{"version", "-version", "--version"} {
		t.Run(args, func(t *testing.T) {
			cmd := exec.Command(os.Args[0], "-test.run=^TestVersionHelperProcess$")
			cmd.Dir = dir
			cmd.Env = []string{"YTMDL_VERSION_HELPER=1", "YTMDL_VERSION_ARGS=" + args, "PATH=" + os.Getenv("PATH")}
			out, err := cmd.Output()
			if err != nil {
				t.Fatalf("%s failed: %v", args, err)
			}
			if got := strings.TrimSpace(string(out)); got != "9.8.7" {
				t.Fatalf("%s printed %q, want only the version", args, got)
			}
		})
	}

	// The control: without the version request the same environment does
	// try to start, and fails on the configuration.
	cmd := exec.Command(os.Args[0], "-test.run=^TestVersionHelperProcess$")
	cmd.Dir = dir
	cmd.Env = []string{"YTMDL_VERSION_HELPER=1", "YTMDL_VERSION_ARGS=", "PATH=" + os.Getenv("PATH")}
	if err := cmd.Run(); err == nil {
		t.Fatal("a start without configuration succeeded; the test proves nothing")
	}
}
