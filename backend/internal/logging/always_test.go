package logging

import (
	"bytes"
	"context"
	"log/slog"
	"strings"
	"testing"
)

// The setup token line has to reach the log at every configured level and in
// both formats.
func TestAlwaysIgnoresTheConfiguredLevel(t *testing.T) {
	for _, format := range []string{"json", "text"} {
		var buf bytes.Buffer
		logger := New(&buf, "error", format).With("service", "ytdm")
		logger.Warn("filtered")
		Always(context.Background(), logger, slog.LevelWarn, "operator notice", "setup_token", "0123abcd")
		out := buf.String()
		if strings.Contains(out, "filtered") {
			t.Fatalf("%s: the level filter no longer applies to ordinary lines: %s", format, out)
		}
		want := `setup_token=0123abcd`
		if format == "json" {
			want = `"setup_token":"0123abcd"`
		}
		if !strings.Contains(out, want) || !strings.Contains(out, "operator notice") || !strings.Contains(out, "ytdm") {
			t.Fatalf("%s: line missing or incomplete: %s", format, out)
		}
	}
}
