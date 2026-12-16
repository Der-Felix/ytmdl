package covers

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strings"
	"time"

	"ytdm/backend/internal/logging"
)

const (
	sweepDelay    = 10 * time.Minute
	sweepInterval = 24 * time.Hour
	batch         = 500
)

// Replace runs change, which replaces the cover of an artist or a release or
// deletes either. Around it, it drops what is known about the old cover and the
// small versions nobody else shows. Only change can make it fail: the sweep
// catches up on what is left.
func (s *Service) Replace(ctx context.Context, kind, id string, change func() error) error {
	if s == nil {
		return change()
	}
	before := s.forget(ctx, kind, id)
	err := change()
	// What was changed has to be cleaned up even if the client is gone.
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), 30*time.Second)
	defer cancel()
	// Somebody may have asked for the old cover in the meantime.
	s.discard(ctx, append(before, s.forget(ctx, kind, id)...))
	return err
}

func (s *Service) forget(ctx context.Context, kind, id string) []string {
	hashes, err := s.store.ForgetCover(ctx, kind, id)
	if err != nil {
		s.logger.Warn("a changed cover could not be noted", logging.KeyOperation, "covers", logging.KeyError, err.Error())
	}
	return hashes
}

// discard removes the small versions of covers that are no longer used.
func (s *Service) discard(ctx context.Context, hashes []string) {
	if s.cacheDir == "" || len(hashes) == 0 {
		return
	}
	used, err := s.store.CoverHashesInUse(ctx, hashes)
	if err != nil {
		return
	}
	for _, hash := range hashes {
		if ValidHash(hash) && !used[hash] {
			s.remove(hash)
		}
	}
}

// Start runs the daily sweep in the background until Stop.
func (s *Service) Start() {
	ctx, cancel := context.WithCancel(context.Background())
	s.stop = cancel
	s.done.Go(func() {
		timer := time.NewTimer(sweepDelay)
		defer timer.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-timer.C:
			}
			changed, removed, err := s.Sweep(ctx)
			if err != nil && ctx.Err() == nil {
				s.logger.Warn("cover sweep failed", logging.KeyOperation, "covers", logging.KeyError, err.Error())
			} else if changed+removed > 0 {
				s.logger.Info("cover sweep finished", "changed_covers", changed, "removed_files", removed)
			}
			timer.Reset(sweepInterval)
		}
	})
}

// Stop ends the sweep and waits for it.
func (s *Service) Stop() {
	if s == nil || s.stop == nil {
		return
	}
	s.stop()
	s.done.Wait()
}

// Sweep looks for cover files that were changed by another program, and
// removes small versions no cover uses any more. A file that cannot be found
// is left alone: the music share may just be away.
func (s *Service) Sweep(ctx context.Context) (changed, removed int, err error) {
	if err := s.findChanged(ctx, &changed); err != nil {
		return changed, 0, err
	}
	if s.cacheDir == "" {
		return changed, 0, nil
	}
	folders, err := os.ReadDir(s.cacheDir)
	if err != nil {
		return changed, 0, err
	}
	for _, folder := range folders {
		if !folder.IsDir() || len(folder.Name()) != 2 {
			continue
		}
		if err := s.sweepFolder(ctx, filepath.Join(s.cacheDir, folder.Name()), &removed); err != nil {
			return changed, removed, err
		}
	}
	return changed, removed, nil
}

func (s *Service) findChanged(ctx context.Context, changed *int) error {
	root, err := os.OpenRoot(s.root)
	if err != nil {
		return nil
	}
	defer root.Close()
	for after := ""; ; {
		files, err := s.store.CoverFiles(ctx, after, batch)
		if err != nil || len(files) == 0 {
			return err
		}
		for _, known := range files {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			info, err := root.Stat(filepath.FromSlash(known.Path))
			if err != nil || (info.Size() == known.Size && info.ModTime().UnixNano() == known.ModTimeNS) {
				continue
			}
			if _, err := s.store.ForgetCoverFile(ctx, known.Path); err != nil {
				return err
			}
			*changed++
		}
		after = files[len(files)-1].Path
	}
}

func (s *Service) sweepFolder(ctx context.Context, dir string, removed *int) error {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	files := map[string][]string{}
	for _, entry := range entries {
		info, err := entry.Info()
		if errors.Is(err, fs.ErrNotExist) || (err == nil && time.Since(info.ModTime()) < keepUnused) {
			continue
		}
		hash, _, _ := strings.Cut(entry.Name(), "-")
		files[hash] = append(files[hash], filepath.Join(dir, entry.Name()))
	}
	hashes := make([]string, 0, len(files))
	for hash := range files {
		hashes = append(hashes, hash)
	}
	for start := 0; start < len(hashes); start += batch {
		part := hashes[start:min(start+batch, len(hashes))]
		used, err := s.store.CoverHashesInUse(ctx, part)
		if err != nil {
			return err
		}
		for _, hash := range part {
			if used[hash] {
				continue
			}
			for _, path := range files[hash] {
				if os.Remove(path) == nil {
					*removed++
				}
			}
		}
	}
	return nil
}
