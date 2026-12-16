package changes

import (
	"bytes"
	"context"
	"log/slog"
	"strings"
	"testing"
)

type horizons [][2]int64

func (h *horizons) TidyChanges(context.Context) (int64, error) { return 0, nil }

func (h *horizons) ChangesHorizon(context.Context) (int64, int64, error) {
	next := (*h)[0]
	*h = (*h)[1:]
	return next[0], next[1], nil
}

// TestWarnsOfATransactionThatDoesNotEnd: only the same open transaction in two
// rounds is worth a warning, not a busy or an idle database.
func TestWarnsOfATransactionThatDoesNotEnd(t *testing.T) {
	for name, test := range map[string]struct {
		rounds horizons
		warns  bool
	}{
		"idle":  {horizons{{100, 100}, {100, 100}}, false},
		"busy":  {horizons{{100, 104}, {230, 235}}, false},
		"stuck": {horizons{{100, 104}, {100, 235}}, true},
	} {
		var log bytes.Buffer
		s := New(&test.rounds, slog.New(slog.NewTextHandler(&log, nil)))
		s.checkHorizon(t.Context())
		s.checkHorizon(t.Context())
		if warned := strings.Contains(log.String(), "level=WARN"); warned != test.warns {
			t.Errorf("%s: warned %v, want %v", name, warned, test.warns)
		}
	}
}
