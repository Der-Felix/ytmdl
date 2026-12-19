// Package changes looks after the list of library changes that clients with a
// copy of the library read (GET /api/v1/library/changes).
package changes

import (
	"context"
	"log/slog"
	"sync"
	"time"

	"ytdm/backend/internal/logging"
)

// interval is how often the list is reduced to one entry per artist, release
// and track. Until then it has one entry for each time something changed.
const interval = time.Hour

// startDelay keeps the first round out of the busy time after a start.
const startDelay = 5 * time.Minute

// Store keeps the list.
type Store interface {
	TidyChanges(ctx context.Context) (int64, error)
	ChangesHorizon(ctx context.Context) (horizon, next int64, err error)
}

// Service tidies the list in the background.
type Service struct {
	store  Store
	logger *slog.Logger
	stop   context.CancelFunc
	done   sync.WaitGroup

	// lastHorizon is the one of the round before.
	lastHorizon int64
}

// New returns a service that does nothing until Start.
func New(store Store, logger *slog.Logger) *Service {
	return &Service{store: store, logger: logger}
}

// Start tidies soon after the start and then once every interval, until Stop.
func (s *Service) Start() {
	ctx, cancel := context.WithCancel(context.Background())
	s.stop = cancel
	s.done.Go(func() {
		timer := time.NewTimer(startDelay)
		defer timer.Stop()
		for {
			select {
			case <-ctx.Done():
				return
			case <-timer.C:
				timer.Reset(interval)
			}
			s.checkHorizon(ctx)
			if removed, err := s.store.TidyChanges(ctx); err != nil && ctx.Err() == nil {
				s.logger.Warn("the list of library changes could not be tidied", logging.KeyOperation, "changes", logging.KeyError, err.Error())
			} else if removed > 0 {
				s.logger.Debug("library changes tidied", "removed", removed)
			}
		}
	})
}

// checkHorizon warns when the same transaction has been open since the round
// before. Clients hear of no change that was made after it began.
func (s *Service) checkHorizon(ctx context.Context) {
	horizon, next, err := s.store.ChangesHorizon(ctx)
	if err != nil {
		return
	}
	if horizon == s.lastHorizon && horizon < next {
		s.logger.Warn("a database transaction has been open for a long time; clients do not hear of library changes until it ends", logging.KeyOperation, "changes")
	}
	s.lastHorizon = horizon
}

// Stop ends the work and waits for it.
func (s *Service) Stop() {
	if s == nil || s.stop == nil {
		return
	}
	s.stop()
	s.done.Wait()
}
