package repository

import (
	"strings"
	"testing"
)

func TestSharedRadioPredicates(t *testing.T) {
	for name, want := range map[string]string{"exclusions": exclusionCTE, "penalty": skipPenaltySQL, "filter": exclusionFilter("t")} {
		if radioPart(name) != strings.TrimSpace(want) {
			t.Errorf("Rust radio fragment differs from Go: %s", name)
		}
	}
}
