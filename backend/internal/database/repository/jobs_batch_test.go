package repository

import (
	"context"
	"testing"

	"ytdm/backend/internal/jobs"
	"ytdm/backend/internal/music"
)

func TestListItemsForJobsGroupsByJobInPositionOrder(t *testing.T) {
	ctx := context.Background()
	repo := NewJobs(openTestDB(t))

	ids := make([]string, 0, 3)
	for n := range 3 {
		job := &jobs.Job{Type: jobs.TypeRelease, Status: jobs.StatusQueued, Options: jobs.DefaultOptions()}
		if err := repo.Create(ctx, job); err != nil {
			t.Fatalf("create job: %v", err)
		}
		items := make([]jobs.Item, 0, n+1)
		// Added in reverse so the result order comes from the position.
		for pos := n; pos >= 0; pos-- {
			items = append(items, jobs.Item{Position: pos, Status: jobs.ItemPending, Track: music.Track{Title: "t"}})
		}
		if err := repo.AddItems(ctx, job.ID, items); err != nil {
			t.Fatalf("add items: %v", err)
		}
		ids = append(ids, job.ID)
	}

	got, err := repo.ListItemsForJobs(ctx, ids[1:])
	if err != nil {
		t.Fatalf("ListItemsForJobs: %v", err)
	}
	if len(got) != 2 || len(got[ids[1]]) != 2 || len(got[ids[2]]) != 3 {
		t.Fatalf("unexpected grouping: %d jobs, %d and %d items", len(got), len(got[ids[1]]), len(got[ids[2]]))
	}
	if _, ok := got[ids[0]]; ok {
		t.Fatal("a job that was not asked for is in the result")
	}
	for _, id := range ids[1:] {
		for i, item := range got[id] {
			if item.Position != i || item.JobID != id {
				t.Fatalf("job %s item %d: position %d job %s", id, i, item.Position, item.JobID)
			}
		}
	}

	empty, err := repo.ListItemsForJobs(ctx, nil)
	if err != nil || len(empty) != 0 {
		t.Fatalf("no ids: %v, %v", empty, err)
	}
}
