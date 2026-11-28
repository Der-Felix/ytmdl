package jobs

import (
	"context"
	"errors"
	"testing"
	"time"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/provider"
	"ytdm/backend/internal/ytdlp"
)

// The answers of the 2026-11-27 incident, as the classifier turns them into
// errors: the plain ERROR line (all that reached it under --no-warnings), and
// the same with yt-dlp's warning that the player challenge was not solved.
const (
	incidentStderr  = "ERROR: [youtube] 0aBcDeFgHiJ: Requested format is not available. Use --list-formats for a list of available formats"
	challengeStderr = "WARNING: [youtube] 0aBcDeFgHiJ: n challenge solving failed: Some formats may be missing. Ensure you have a supported JavaScript runtime and challenge solver script distribution installed.\n" + incidentStderr
)

func classifiedStderr(stderr string) error {
	return ytdlp.ClassifyError(stderr, errors.New("exit status 1"))
}

// breakerEnv is a manager whose only YouTube candidate fails with err for
// every item, and n pending items.
func breakerEnv(t *testing.T, err error, n int) (*Manager, *fakeStore, *testClock) {
	t.Helper()
	candidates := []provider.MediaCandidate{{ID: "cand-1", Title: "The Visitors", Artists: []string{"ABBA"}, DurationMS: 349000, Provider: "youtube"}}
	prov := newMockFallbackMediaProvider("youtube", candidates)
	if err != nil {
		prov.resolveErrors["cand-1"] = err
	}
	mgr, store := setupTestFallbackEnvironment(t, prov)
	clock := &testClock{now: time.Date(2026, 11, 27, 11, 17, 0, 0, time.UTC)}
	mgr.nowFunc = clock.Now
	template := store.items["item-1"]
	delete(store.items, "item-1")
	for i := 1; i <= n; i++ {
		it := template
		it.ID = itemName(i)
		store.items[it.ID] = it
	}
	return mgr, store, clock
}

func itemName(i int) string { return "item-" + string(rune('0'+i)) }

func processItem(mgr *Manager, store *fakeStore, id string) Item {
	(&worker{manager: mgr}).process(context.Background(), Job{ID: "job-1", MediaProvider: "youtube"}, store.items[id])
	return store.items[id]
}

func TestExtractionFailureClass(t *testing.T) {
	cases := []struct {
		name string
		err  error
		want bool
	}{
		{"no usable format", classifiedStderr(incidentStderr), true},
		{"tool said it failed", classifiedStderr(challengeStderr), true},
		{"no usable format summarised over candidates", apperr.Wrap(apperr.CodeTrackNotFound, "Keine der 2 passenden Quellen bot eine nutzbare Tonspur.", classifiedStderr(incidentStderr)), true},
		{"no candidates at all", apperr.New(apperr.CodeTrackNotFound, `No media candidates were found for "x".`), false},
		{"video unavailable", classifiedStderr("ERROR: [youtube] x: Video unavailable"), false},
		{"zero score match", apperr.New(apperr.CodeMatchFailed, `No sufficiently accurate media match found for "x" (best score 0.0, required 70.0).`), false},
		{"bot challenge", classifiedStderr("ERROR: [youtube] x: Sign in to confirm you're not a bot"), false},
	}
	for _, tc := range cases {
		if got := extractionFailure(tc.err); got != tc.want {
			t.Errorf("%s: extractionFailure = %v, want %v", tc.name, got, tc.want)
		}
	}
}

// The incident: every item ends with "Requested format is not available".
// Instead of failing item after item, the first two are held without an
// attempt, the third trips the breaker and the family pauses.
func TestNoAudioForEveryTrackPausesInsteadOfDraining(t *testing.T) {
	mgr, store, clock := breakerEnv(t, classifiedStderr(incidentStderr), 5)

	for i := 1; i < breakerThreshold; i++ {
		got := processItem(mgr, store, itemName(i))
		if got.Status != ItemRetryWait || got.Attempts != 0 {
			t.Fatalf("%s: status=%s attempts=%d, want held without an attempt", got.ID, got.Status, got.Attempts)
		}
		if got.ErrorCode != string(apperr.CodeTrackNotFound) {
			t.Fatalf("%s: error code = %s", got.ID, got.ErrorCode)
		}
		if wait := got.NextRetryAt.Sub(clock.Now()); wait < suspectHold || wait > suspectHold+31*time.Second {
			t.Fatalf("%s waits %v, want the suspect hold", got.ID, wait)
		}
		if phase := mgr.providerPauses().Phase("youtube"); phase != PausePhaseOpen {
			t.Fatalf("paused after %d items, want %d", i, breakerThreshold)
		}
	}

	tripping := processItem(mgr, store, itemName(breakerThreshold))
	if tripping.Status != ItemRetryWait || tripping.Attempts != 0 || tripping.ErrorCode != string(apperr.CodeExtractionFailing) {
		t.Fatalf("tripping item = %+v", tripping)
	}
	if phase := mgr.providerPauses().Phase("youtube"); phase != PausePhasePaused {
		t.Fatalf("phase = %q, want paused", phase)
	}
	snap := mgr.providerPauses().Snapshot()
	if len(snap) != 1 || snap[0].code != apperr.CodeExtractionFailing || snap[0].level != 1 {
		t.Fatalf("pause = %+v, want EXTRACTION_FAILING at level 1", snap)
	}
	// The tripping item waits past the pause, so another item probes.
	if !tripping.NextRetryAt.After(snap[0].until.Add(time.Minute - time.Second)) {
		t.Fatalf("tripping item retries at %v, pause ends %v", tripping.NextRetryAt, snap[0].until)
	}
	for _, it := range store.items {
		if it.Status == ItemFailed {
			t.Fatalf("%s failed for good", it.ID)
		}
	}

	// The probe meets the same failure: it pauses again, escalated, and
	// does not hand the probe to the next item.
	clock.Advance(snap[0].until.Sub(clock.Now()))
	mgr.cooldown.Clear("youtube") // the cooldown runs on the wall clock
	if !mgr.providerPauses().Admit("youtube", itemName(4), false) {
		t.Fatal("probe not admitted")
	}
	probe := processItem(mgr, store, itemName(4))
	mgr.providerPauses().Finished("youtube", itemName(4)) // as startWorker does
	if probe.Status != ItemRetryWait || probe.Attempts != 0 || probe.ErrorCode != string(apperr.CodeExtractionFailing) {
		t.Fatalf("probe item = %+v", probe)
	}
	snap = mgr.providerPauses().Snapshot()
	if len(snap) != 1 || snap[0].phase != PausePhasePaused || snap[0].level != 2 {
		t.Fatalf("after the failed probe = %+v, want paused at level 2", snap)
	}
	if got := snap[0].until.Sub(clock.Now()); got != 15*time.Minute {
		t.Fatalf("second pause = %v, want 15 min", got)
	}
}

// yt-dlp said itself that the challenge was not solved: one item is enough.
func TestToolExtractionBrokenPausesAtOnce(t *testing.T) {
	mgr, store, _ := breakerEnv(t, classifiedStderr(challengeStderr), 2)

	got := processItem(mgr, store, itemName(1))
	if got.Status != ItemRetryWait || got.Attempts != 0 || got.ErrorCode != string(apperr.CodeExtractionFailing) {
		t.Fatalf("item = %+v", got)
	}
	if phase := mgr.providerPauses().Phase("youtube"); phase != PausePhasePaused {
		t.Fatalf("phase = %q, want paused", phase)
	}
}

// In a healthy queue a track without audio still fails: downloads succeed in
// between, so its second failure is its own.
func TestTrackWithoutAudioInAHealthyQueueStillFails(t *testing.T) {
	mgr, store, _ := breakerEnv(t, classifiedStderr(incidentStderr), 3)
	pauses := mgr.providerPauses()

	for i := 1; i <= 3; i++ {
		if got := processItem(mgr, store, itemName(i)); got.Status != ItemRetryWait {
			t.Fatalf("%s: status = %s, want held once", got.ID, got.Status)
		}
		pauses.Succeeded("youtube") // other tracks download in between
	}
	if phase := pauses.Phase("youtube"); phase != PausePhaseOpen {
		t.Fatalf("failures interleaved with downloads paused the family: %q", phase)
	}
	for i := 1; i <= 3; i++ {
		got := processItem(mgr, store, itemName(i))
		if got.Status != ItemFailed || got.ErrorCode != string(apperr.CodeTrackNotFound) {
			t.Fatalf("%s: %+v, want failed as a missing track", got.ID, got)
		}
	}
}

// A queue too small to show a broken tool does not hold its track forever.
func TestLoneTrackWithoutAudioFailsAfterOneHold(t *testing.T) {
	mgr, store, _ := breakerEnv(t, classifiedStderr(incidentStderr), 1)

	if got := processItem(mgr, store, itemName(1)); got.Status != ItemRetryWait {
		t.Fatalf("first failure: %s", got.Status)
	}
	if got := processItem(mgr, store, itemName(1)); got.Status != ItemFailed {
		t.Fatalf("second failure: %s, want failed", got.Status)
	}
	if phase := mgr.providerPauses().Phase("youtube"); phase != PausePhaseOpen {
		t.Fatalf("one track paused the family: %q", phase)
	}
}

// An item of the class that ends while a pause runs is part of that pause.
func TestNoAudioDuringARunningPauseWaitsForIt(t *testing.T) {
	mgr, store, _ := breakerEnv(t, classifiedStderr(incidentStderr), 1)
	until := mgr.providerPauses().Block("youtube", apperr.CodeSessionBotChallenge, "other")
	mgr.cooldown.Clear("youtube") // let the in-flight item reach the provider

	got := processItem(mgr, store, itemName(1))
	if got.Status != ItemRetryWait || got.ErrorCode != string(apperr.CodeExtractionFailing) || got.NextRetryAt.Before(until) {
		t.Fatalf("item = %+v, want held past %v", got, until)
	}
	if snap := mgr.providerPauses().Snapshot(); snap[0].level != 1 {
		t.Fatalf("an in-flight item escalated the pause: %+v", snap)
	}
}

// A probe that fails for a reason outside the class still hands the probe on.
func TestProbeWithAnOrdinaryFailureHandsTheProbeOn(t *testing.T) {
	mgr, store, clock := breakerEnv(t, apperr.New(apperr.CodeMediaUnavailable, "The media item is unavailable; it is skipped."), 1)
	until := mgr.providerPauses().Block("youtube", apperr.CodeSessionBotChallenge, "x")
	clock.Advance(until.Sub(clock.Now()))
	mgr.cooldown.Clear("youtube")
	mgr.providerPauses().Admit("youtube", itemName(1), false)

	got := processItem(mgr, store, itemName(1))
	mgr.providerPauses().Finished("youtube", itemName(1))
	if got.Status != ItemFailed {
		t.Fatalf("status = %s, want failed as before", got.Status)
	}
	if phase := mgr.providerPauses().Phase("youtube"); phase != PausePhaseProbeReady {
		t.Fatalf("phase = %q, want the next item to probe", phase)
	}
}

func TestQueueSummaryExplainsTheExtractionPause(t *testing.T) {
	clock := &testClock{now: time.Date(2026, 11, 27, 14, 27, 0, 0, time.UTC)}
	store := &countingStore{memorySchedulerStore: newMemorySchedulerStore(), counts: QueueCounts{RunnableItems: 61000}}
	mgr := NewManagerForTest(store, nil)
	mgr.nowFunc = clock.Now
	mgr.SetScheduleTimezone("UTC")

	mgr.providerPauses().Block("youtube", apperr.CodeExtractionFailing, "a")
	summary, err := mgr.GetQueueSummary(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	pause := summary.ProviderPauses[0]
	want := "YouTube liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen). Downloads pausieren bis 14:32, dann wird erneut geprüft. Hilft meist ein Update des Servers."
	if pause.ReasonCode != string(apperr.CodeExtractionFailing) || pause.Message != want {
		t.Fatalf("pause = %+v\nwant message %q", pause, want)
	}
	if summary.ETAText != "Keine Tonspuren, pausiert bis 14:32" {
		t.Fatalf("eta text = %q", summary.ETAText)
	}

	clock.Advance(5 * time.Minute)
	mgr.providerPauses().Admit("youtube", "probe", false)
	summary, _ = mgr.GetQueueSummary(context.Background())
	if summary.ETAText != "Tonspuren werden erneut geprüft" ||
		summary.ProviderPauses[0].Message != "YouTube liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen). Ein einzelner Download prüft gerade, ob wieder Tonspuren kommen." {
		t.Fatalf("probing: %q / %q", summary.ETAText, summary.ProviderPauses[0].Message)
	}
}

func TestRetryBlockedFailuresRecoversExtractionFailures(t *testing.T) {
	store := newMemorySchedulerStore()
	store.addJob(Job{ID: "a", Status: StatusCompleted}, []Item{
		{ID: "tool", JobID: "a", Status: ItemFailed, Attempts: 1, ErrorCode: string(apperr.CodeToolExtractionBroken),
			ErrorMessage: "yt-dlp could not get any audio format: the player's JavaScript challenge was not solved (ERROR: …)"},
		{ID: "lost-direct", JobID: "a", Status: ItemFailed, Attempts: 1, ErrorCode: string(apperr.CodeTrackNotFound),
			ErrorMessage: "No usable audio format for candidate: " + incidentStderr},
		{ID: "lost-fanout", JobID: "a", Status: ItemFailed, Attempts: 1, ErrorCode: string(apperr.CodeTrackNotFound),
			ErrorMessage: "Keine der 3 passenden Quellen konnte aufgelöst werden."},
		{ID: "no-audio", JobID: "a", Status: ItemFailed, Attempts: 1, ErrorCode: string(apperr.CodeTrackNotFound),
			ErrorMessage: "Keine der 2 passenden Quellen bot eine nutzbare Tonspur."},
		{ID: "no-candidates", JobID: "a", Status: ItemFailed, Attempts: 1, ErrorCode: string(apperr.CodeTrackNotFound),
			ErrorMessage: `No media candidates were found for "x".`},
	})
	mgr := NewManagerForTest(store, nil)
	ctx := context.Background()

	// The tool's own statement is in the default filter.
	result, err := mgr.RetryBlockedFailures(ctx, RetryBlockedOptions{})
	if err != nil || result.Items != 1 {
		t.Fatalf("default = %+v (%v), want the TOOL_EXTRACTION_BROKEN item", result, err)
	}
	if it, _ := store.GetItem(ctx, "tool"); it.Status != ItemPending {
		t.Fatalf("tool item not requeued: %+v", it)
	}
	if j, _ := store.Get(ctx, "a"); j.Status != StatusQueued {
		t.Fatalf("job status = %s, want queued", j.Status)
	}

	// The ambiguous ones only on request, and never "no candidates at all".
	result, err = mgr.RetryBlockedFailures(ctx, RetryBlockedOptions{NoAudioFormats: true})
	if err != nil || result.Items != 3 {
		t.Fatalf("no audio = %+v (%v), want 3 items", result, err)
	}
	if it, _ := store.GetItem(ctx, "no-candidates"); it.Status != ItemFailed {
		t.Fatalf("a track without any candidate was requeued: %+v", it)
	}
}
