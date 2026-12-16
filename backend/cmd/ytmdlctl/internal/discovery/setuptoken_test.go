package discovery

import "testing"

func TestLatestSetupTokenReadsBothFormatsAndTakesTheLast(t *testing.T) {
	first := "1111111111111111111111111111111111111111"
	second := "2222222222222222222222222222222222222222"
	third := "abcdef0123456789abcdef0123456789abcdef01"
	log := `{"time":"2026-12-16T10:00:00Z","level":"WARN","msg":"no account exists yet","setup_token":"` + first + `"}
{"time":"2026-12-16T10:00:01Z","level":"INFO","msg":"library ready"}
time=2026-12-16T11:00:00Z level=WARN msg="no account exists yet" setup_token=` + second + `
{"time":"2026-12-16T12:00:00Z","level":"WARN","msg":"no account exists yet","setup_token":"` + third + `"}
`
	if got := LatestSetupToken(log); got != third {
		t.Fatalf("got %q, want the last token", got)
	}
	if got := LatestSetupToken("time=x level=WARN msg=\"no account\" setup_token=" + second + "\n"); got != second {
		t.Fatalf("text format: got %q", got)
	}
	for _, none := range []string{"", `{"msg":"library ready"}`, "setup_token=***REDACTED***", "setup_token=abc"} {
		if got := LatestSetupToken(none); got != "" {
			t.Fatalf("%q: got %q, want none", none, got)
		}
	}
}
