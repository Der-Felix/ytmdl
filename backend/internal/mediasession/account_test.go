package mediasession_test

import (
	"bytes"
	"context"
	"log/slog"
	"strings"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/mediasession"
)

func ptr(s string) *string { return &s }

func cookiesWithHeader(header string) []byte {
	return []byte("# Netscape HTTP Cookie File\n" + header +
		".youtube.com\tTRUE\t/\tTRUE\t2147483647\tSID\tsecret-value\n" +
		"#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t2147483647\tHSID\tother-secret\n")
}

func TestNormalizeAccount(t *testing.T) {
	for _, tc := range []struct {
		in, want string
		ok       bool
	}{
		{"  konto1@example.com  ", "konto1@example.com", true},
		{"", "", true},
		{"   ", "", true},
		{"Zweitkonto (Familie)", "Zweitkonto (Familie)", true},
		{strings.Repeat("ä", 254), strings.Repeat("ä", 254), true},
		{strings.Repeat("a", 255), "", false},
		{"konto1@example.com\nX-Evil: 1", "", false},
		{"konto1\t@example.com", "", false},
		{"konto1@example.com\x00", "", false},
		{"ko" + string(rune(0x85)) + "nto", "", false},
	} {
		got, err := mediasession.NormalizeAccount(tc.in)
		if tc.ok && (err != nil || got != tc.want) {
			t.Errorf("NormalizeAccount(%q) = %q, %v; want %q", tc.in, got, err, tc.want)
		}
		if !tc.ok && apperr.CodeOf(err) != apperr.CodeInvalidRequest {
			t.Errorf("NormalizeAccount(%q) accepted: %q, %v", tc.in, got, err)
		}
	}
}

func TestAccountFromCookies(t *testing.T) {
	for _, tc := range []struct {
		name string
		data []byte
		want string
	}{
		{"after header", cookiesWithHeader("# YTMDL-Account: konto1@example.com\n"), "konto1@example.com"},
		{"case-insensitive key, no space", cookiesWithHeader("#ytmdl-account:konto2@example.com\n"), "konto2@example.com"},
		{"later in the comment block", cookiesWithHeader("# https://curl.se/docs/http-cookies.html\n\n# YTMDL-ACCOUNT :  konto3@example.com \n"), "konto3@example.com"},
		{"CRLF and BOM", []byte("\xef\xbb\xbf# Netscape HTTP Cookie File\r\n# YTMDL-Account: konto4@example.com\r\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tv\r\n"), "konto4@example.com"},
		{"none", cookiesWithHeader(""), ""},
		{"empty value", cookiesWithHeader("# YTMDL-Account:\n"), ""},
		{"after the first record", []byte("# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tv\n# YTMDL-Account: late@example.com\n"), ""},
		{"HttpOnly record ends the block", []byte("# Netscape HTTP Cookie File\n#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tv\n# YTMDL-Account: late@example.com\n"), ""},
		{"other key", cookiesWithHeader("# YTMDL-Accounts: konto1@example.com\n"), ""},
		{"too long", cookiesWithHeader("# YTMDL-Account: " + strings.Repeat("a", 300) + "\n"), ""},
	} {
		if got := mediasession.AccountFromCookies(tc.data); got != tc.want {
			t.Errorf("%s: AccountFromCookies = %q, want %q", tc.name, got, tc.want)
		}
	}
}

// The account line is a plain "#" comment, so the structural validation
// accepts files with and without it.
func TestValidateNetscapeCookiesAcceptsAccountLine(t *testing.T) {
	for _, data := range [][]byte{
		cookiesWithHeader(""),
		cookiesWithHeader("# YTMDL-Account: konto1@example.com\n"),
	} {
		if err := mediasession.ValidateNetscapeCookies(data); err != nil {
			t.Fatalf("ValidateNetscapeCookies: %v", err)
		}
	}
	if err := mediasession.ValidateNetscapeCookies([]byte("# Netscape HTTP Cookie File\n# YTMDL-Account: konto1@example.com\n")); err == nil {
		t.Fatal("a file with only comments was accepted")
	}
}

func TestServiceAccountLabel(t *testing.T) {
	_, repo, storage, pool, prober := setupTestService(t)
	var logs bytes.Buffer
	svc := mediasession.NewService(mediasession.ServiceOptions{
		Repo:    repo,
		Storage: storage,
		Pool:    pool,
		Prober:  prober,
		Logger:  slog.New(slog.NewTextHandler(&logs, &slog.HandlerOptions{Level: slog.LevelDebug})),
	})
	ctx := context.Background()

	created, err := svc.CreateSession(ctx, mediasession.CreateSessionRequest{Name: "Acc1", Account: " konto1@example.com "})
	if err != nil || created.Account != "konto1@example.com" {
		t.Fatalf("CreateSession: %+v, %v", created, err)
	}
	if _, err := svc.CreateSession(ctx, mediasession.CreateSessionRequest{Name: "Bad", Account: "a\nb"}); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Fatalf("control character accepted on create: %v", err)
	}

	// The form value wins over the file's comment line.
	view, _, err := svc.UploadCookiesForAccount(ctx, created.ID, cookiesWithHeader("# YTMDL-Account: file@example.com\n"), ptr("form@example.com"))
	if err != nil || view.Account != "form@example.com" {
		t.Fatalf("upload with form account: %+v, %v", view, err)
	}

	// Without a form value the comment line is used (replacement path).
	view, _, err = svc.UploadCookiesForAccount(ctx, created.ID, cookiesWithHeader("# YTMDL-Account: konto2@example.com\n"), nil)
	if err != nil || view.Account != "konto2@example.com" {
		t.Fatalf("upload with comment line: %+v, %v", view, err)
	}

	// Neither: the label stays.
	view, _, err = svc.UploadCookies(ctx, created.ID, cookiesWithHeader(""))
	if err != nil || view.Account != "konto2@example.com" {
		t.Fatalf("upload without label: %+v, %v", view, err)
	}

	// A rejected replacement does not change the label.
	prober.mu.Lock()
	prober.res = &mediasession.ProbeResult{Status: mediasession.HealthAuthFailed, TestedAt: time.Now().UTC()}
	prober.mu.Unlock()
	if _, _, err := svc.UploadCookiesForAccount(ctx, created.ID, cookiesWithHeader(""), ptr("rejected@example.com")); err == nil {
		t.Fatal("failed probe accepted")
	}
	if got, _ := svc.GetSession(ctx, created.ID); got.Account != "konto2@example.com" {
		t.Fatalf("label changed by a rejected upload: %q", got.Account)
	}

	// An invalid form value is refused before anything is stored.
	if _, _, err := svc.UploadCookiesForAccount(ctx, created.ID, cookiesWithHeader(""), ptr(strings.Repeat("x", 255))); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Fatalf("too long account accepted on upload: %v", err)
	}

	// A present but empty form value wins over the file and clears the label.
	prober.mu.Lock()
	prober.res = &mediasession.ProbeResult{Status: mediasession.HealthHealthy, TestedAt: time.Now().UTC(), MetadataOK: true, UsableAudioFormats: true}
	prober.mu.Unlock()
	view, _, err = svc.UploadCookiesForAccount(ctx, created.ID, cookiesWithHeader("# YTMDL-Account: file@example.com\n"), ptr("  "))
	if err != nil || view.Account != "" {
		t.Fatalf("explicitly cleared account: %+v, %v", view, err)
	}

	// Initial upload of a second session takes the comment line too.
	second, err := svc.CreateSession(ctx, mediasession.CreateSessionRequest{Name: "Acc2"})
	if err != nil {
		t.Fatal(err)
	}
	view, _, err = svc.UploadCookies(ctx, second.ID, cookiesWithHeader("# YTMDL-Account: konto3@example.com\n"))
	if err != nil || view.Account != "konto3@example.com" || !view.HasCredentials {
		t.Fatalf("initial upload with comment line: %+v, %v", view, err)
	}

	// Update: rename and relabel, then clear the label; enabled is untouched.
	name, account := "  Familie  ", "konto4@example.com"
	updated, err := svc.UpdateSession(ctx, second.ID, mediasession.UpdateSessionRequest{Name: &name, Account: &account})
	if err != nil || updated.Name != "Familie" || updated.Account != "konto4@example.com" || !updated.Enabled {
		t.Fatalf("UpdateSession: %+v, %v", updated, err)
	}
	empty := ""
	updated, err = svc.UpdateSession(ctx, second.ID, mediasession.UpdateSessionRequest{Account: &empty})
	if err != nil || updated.Account != "" || updated.Name != "Familie" {
		t.Fatalf("clearing the account: %+v, %v", updated, err)
	}
	blank := "   "
	if _, err := svc.UpdateSession(ctx, second.ID, mediasession.UpdateSessionRequest{Name: &blank}); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Fatalf("empty name accepted on update: %v", err)
	}
	bad := "a\u0007b"
	if _, err := svc.UpdateSession(ctx, second.ID, mediasession.UpdateSessionRequest{Account: &bad}); apperr.CodeOf(err) != apperr.CodeInvalidRequest {
		t.Fatalf("control character accepted on update: %v", err)
	}

	// The label is personal data and never reaches the log.
	for _, leaked := range []string{"konto1@", "konto2@", "konto3@", "konto4@", "form@", "file@", "rejected@"} {
		if strings.Contains(logs.String(), leaked) {
			t.Fatalf("account %q was logged:\n%s", leaked, logs.String())
		}
	}
	if !strings.Contains(logs.String(), "account_set=true") {
		t.Fatalf("expected account_set in the log:\n%s", logs.String())
	}
}
