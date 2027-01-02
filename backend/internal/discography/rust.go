package discography

import (
	"bytes"
	"context"
	"encoding/json"
	"os/exec"
	"path/filepath"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/music"
)

type selection struct {
	Index      *int        `json:"index"`
	Key        string      `json:"key"`
	Reason     MergeReason `json:"reason"`
	Duplicates []int       `json:"duplicates"`
}

func (s *Service) groups(ctx context.Context, tracks []music.Track) ([]Group, error) {
	if len(tracks) == 0 {
		return nil, nil
	}
	if s.rustBinary == "" {
		groups := Deduplicate(tracks, DedupOptions{DurationToleranceMS: s.toleranceMS})
		SortGroups(groups)
		return groups, nil
	}
	failed := apperr.New(apperr.CodeInternal, "Recording grouping failed.")
	if !filepath.IsAbs(s.rustBinary) {
		return nil, failed
	}
	data, err := json.Marshal(struct {
		Tracks    []music.Track `json:"tracks"`
		Tolerance int           `json:"tolerance_ms"`
	}{tracks, s.toleranceMS})
	if err != nil || len(data) > 64<<20 {
		return nil, failed
	}
	ctx, cancel := context.WithTimeout(ctx, 2*time.Minute)
	defer cancel()
	cmd := exec.CommandContext(ctx, s.rustBinary, "group-recordings")
	cmd.Env = []string{}
	cmd.Stdin = bytes.NewReader(data)
	output, err := cmd.Output()
	if ctx.Err() == context.Canceled {
		return nil, apperr.New(apperr.CodeJobCancelled, "The resolution was cancelled.")
	}
	if err != nil {
		return nil, failed
	}
	var selections []selection
	if json.Unmarshal(output, &selections) != nil {
		return nil, failed
	}
	groups, ok := applySelections(tracks, selections)
	if !ok {
		return nil, failed
	}
	return groups, nil
}

// Require a partition of the input. A partial response must never silently
// remove a recording from an artist or subscription job.
func applySelections(tracks []music.Track, selected []selection) ([]Group, bool) {
	seen := make([]bool, len(tracks))
	count := 0
	take := func(i int) bool {
		if i < 0 || i >= len(tracks) || seen[i] {
			return false
		}
		seen[i] = true
		count++
		return true
	}
	groups := make([]Group, 0, len(selected))
	for _, item := range selected {
		if item.Index == nil || !take(*item.Index) || item.Key == "" {
			return nil, false
		}
		switch item.Reason {
		case ReasonUnique:
			if len(item.Duplicates) > 0 {
				return nil, false
			}
		case ReasonTrackID, ReasonISRC, ReasonMetadata:
			if len(item.Duplicates) == 0 {
				return nil, false
			}
		default:
			return nil, false
		}
		group := Group{Track: tracks[*item.Index], Key: item.Key, Reason: item.Reason}
		for _, i := range item.Duplicates {
			if !take(i) {
				return nil, false
			}
			group.Duplicates = append(group.Duplicates, tracks[i])
		}
		groups = append(groups, group)
	}
	return groups, count == len(tracks)
}
