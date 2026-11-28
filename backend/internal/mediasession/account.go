package mediasession

import (
	"bufio"
	"bytes"
	"strings"
	"unicode"
	"unicode/utf8"

	"ytdm/backend/internal/apperr"
)

// MaxAccountLength bounds the account label of a session (the longest
// e-mail address RFC 5321 allows in practice).
const MaxAccountLength = 254

// accountCommentKey is the key of the comment line a cookie export may carry
// to name the account it belongs to: "# YTMDL-Account: someone@example.com".
const accountCommentKey = "ytmdl-account"

// NormalizeAccount trims an account label and checks it. The label is free
// text the administrator supplies (usually the e-mail address of the Google
// account); the server never verifies it. An empty result clears the label.
func NormalizeAccount(raw string) (string, error) {
	account := strings.TrimSpace(raw)
	if account == "" {
		return "", nil
	}
	if !utf8.ValidString(account) {
		return "", apperr.New(apperr.CodeInvalidRequest, "Session account must be valid UTF-8 text.")
	}
	if utf8.RuneCountInString(account) > MaxAccountLength {
		return "", apperr.Newf(apperr.CodeInvalidRequest, "Session account must not be longer than %d characters.", MaxAccountLength)
	}
	for _, r := range account {
		if unicode.IsControl(r) {
			return "", apperr.New(apperr.CodeInvalidRequest, "Session account must not contain control characters.")
		}
	}
	return account, nil
}

// AccountFromCookies returns the account named by a "# YTMDL-Account: ..."
// comment line in the leading comment block of a Netscape cookie file, or ""
// when there is none or its value is not a valid account label. The key is
// matched case-insensitively. "#HttpOnly_" lines are cookie records, not
// comments, so they end the leading block like any other record.
func AccountFromCookies(data []byte) string {
	scanner := bufio.NewScanner(bytes.NewReader(data))
	scanner.Buffer(make([]byte, 0, 4096), MaxCookieLineLength+1)
	for scanner.Scan() {
		line := strings.TrimSpace(strings.TrimPrefix(scanner.Text(), "\xef\xbb\xbf"))
		if line == "" {
			continue
		}
		if !strings.HasPrefix(line, "#") || strings.HasPrefix(line, "#HttpOnly_") {
			return ""
		}
		body := strings.TrimSpace(strings.TrimPrefix(line, "#"))
		key, value, ok := strings.Cut(body, ":")
		if !ok || !strings.EqualFold(strings.TrimSpace(key), accountCommentKey) {
			continue
		}
		account, err := NormalizeAccount(value)
		if err != nil {
			return ""
		}
		return account
	}
	return ""
}
