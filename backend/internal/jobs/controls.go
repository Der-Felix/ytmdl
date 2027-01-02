package jobs

import (
	"context"
	"time"
)

type ControlChange struct {
	Created  bool   `json:"created"`
	Wake     bool   `json:"wake"`
	ID       string `json:"id"`
	Priority bool   `json:"priority"`
	Pause    bool   `json:"pause"`
	Retry    bool   `json:"retry"`
	Item     string `json:"item"`
	Cancel   bool   `json:"cancel"`
}

// FollowControls belongs to the manager lifetime. Notifications contain no job
// data other than its ID and which fields changed. Always read committed state.
func (m *Manager) FollowControls(listen func(context.Context, bool, func(ControlChange)) error) {
	m.wg.Go(func() {
		reconnect := false
		for m.ctx.Err() == nil {
			_ = listen(m.ctx, reconnect, func(change ControlChange) {
				if change.Wake {
					m.signal()
					return
				}
				id := change.ID
				job, err := m.store.Get(m.ctx, id)
				if err != nil {
					return
				}
				if change.Created && job.Status == StatusQueued && !job.Paused && m.accepting.Load() {
					m.broker.Publish(Event{Type: EventJobCreated, JobID: id, Status: job.Status, Label: job.Label})
					m.registerRun(id)
					m.queueForResolve(id)
					return
				}
				if change.Priority {
					m.broker.Publish(Event{Type: EventJobPriorityChanged, JobID: id, Status: job.Status, Label: job.Label, Priority: job.Priority})
					m.signal()
				}
				if change.Cancel && job.Status == StatusCancelled {
					m.cancelRun(id)
					m.dropFinishedStaging(m.ctx, id)
					m.broker.Publish(Event{Type: EventJobCancelled, JobID: id, Status: job.Status, Label: job.Label, Summary: ptr(job.Summary())})
				}
				if change.Retry {
					if change.Item == "" {
						m.broker.Publish(Event{Type: EventJobRetried, JobID: id, Status: job.Status, Label: job.Label})
					} else if item, err := m.store.GetItem(m.ctx, change.Item); err == nil && item.JobID == id {
						m.broker.Publish(Event{Type: EventItemStatus, JobID: id, Status: job.Status, Label: job.Label, ItemID: item.ID, ItemStatus: item.Status})
					}
					m.signal()
				}
				if change.Pause {
					if job.Paused {
						m.broker.Publish(Event{Type: EventJobPaused, JobID: id, Status: job.Status, Label: job.Label, Paused: ptr(true)})
					} else {
						m.resumed(m.ctx, job)
					}
				}
			})
			if m.ctx.Err() != nil {
				return
			}
			reconnect = true
			m.logger.Warn("job control listener disconnected, reconnecting")
			select {
			case <-m.ctx.Done():
				return
			case <-time.After(time.Second):
			}
		}
	})
}

// Admission describes effective limits and registered provider names. It
// never probes a provider or exposes credentials.
type Admission struct {
	Accepting    bool     `json:"accepting"`
	MaxWaiting   int      `json:"max_waiting"`
	SkipExisting bool     `json:"skip_existing"`
	Metadata     []string `json:"metadata"`
	Media        []string `json:"media"`
}

func (m *Manager) Admission() Admission {
	a := Admission{Accepting: m.accepting.Load(), MaxWaiting: m.MaxWaitingJobsPerUser(), SkipExisting: m.defaultSkipExisting.Load(), Metadata: []string{}, Media: []string{}}
	for _, p := range m.registry.MetadataChain("") {
		a.Metadata = append(a.Metadata, p.Name())
	}
	for _, p := range m.registry.MediaChain("") {
		a.Media = append(a.Media, p.Name())
	}
	return a
}
