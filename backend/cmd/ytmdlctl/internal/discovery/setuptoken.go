package discovery

import (
	"context"
	"errors"
	"fmt"
	"regexp"
	"strconv"
	"strings"

	"ytdm/backend/cmd/ytmdlctl/internal/engine"
)

// setupTokenPattern finds the first-administrator setup token in a backend log
// line, in the JSON format ("setup_token":"…") and in the text format
// (setup_token=…). The token is 40 lowercase hex characters.
var setupTokenPattern = regexp.MustCompile(`"?setup_token"?\s*[:=]\s*"?([0-9a-f]{40})\b`)

// LatestSetupToken returns the last setup token in a backend log, or "" when
// there is none. A log that spans several starts holds one token per start
// without an account; only the last one is still valid.
func LatestSetupToken(log string) string {
	matches := setupTokenPattern.FindAllStringSubmatch(log, -1)
	if len(matches) == 0 {
		return ""
	}
	return matches[len(matches)-1][1]
}

// QueryUserCount counts the accounts in the database. Setup is open, and the
// backend issues a setup token, only while it is zero.
func QueryUserCount(ctx context.Context, eng engine.Engine, projectDir, composeFile, user, database string) (int, error) {
	if eng == nil || composeFile == "" {
		return 0, errors.New("engine or compose file missing")
	}
	if user == "" {
		user = "ytmdl"
	}
	if database == "" {
		database = "ytmdl"
	}
	if !isValidIdentifier(user) {
		return 0, fmt.Errorf("invalid database user %q", user)
	}
	if !isValidIdentifier(database) {
		return 0, fmt.Errorf("invalid database name %q", database)
	}
	res, err := eng.Exec(ctx, projectDir, composeFile, "db", nil,
		"psql", "-U", user, "-d", database, "-t", "-A", "-c", "SELECT count(*) FROM users;")
	if err != nil {
		return 0, fmt.Errorf("failed counting accounts: %w", err)
	}
	raw := strings.TrimSpace(string(res.Stdout))
	count, err := strconv.Atoi(raw)
	if err != nil {
		return 0, fmt.Errorf("invalid account count %q returned by database", raw)
	}
	return count, nil
}
