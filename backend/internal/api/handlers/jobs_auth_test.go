package handlers_test

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"sort"
	"strings"
	"testing"
	"time"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/api"
	"ytdm/backend/internal/api/handlers"
	"ytdm/backend/internal/api/middleware"
	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/auth"
	"ytdm/backend/internal/auth/authtest"
	"ytdm/backend/internal/database/dbtest"
	"ytdm/backend/internal/database/repository"
	"ytdm/backend/internal/jobs"
	"ytdm/backend/internal/music"
	"ytdm/backend/internal/provider"
)

type jobAuthTestEnv struct {
	router     http.Handler
	adminToken string
	userToken  string
	otherToken string
	adminID    string
	userID     string
	otherID    string
	csrfToken  string
	jobID      string
	jobID2     string
	itemID     string
	jobsRepo   *repository.Jobs
	manager    *jobs.Manager
}

// jobAuthMetadata is the metadata provider the test enqueues against. The
// manager is never started, so it is never asked anything.
type jobAuthMetadata struct{}

func (jobAuthMetadata) Name() string { return "fake" }
func (jobAuthMetadata) SearchArtists(context.Context, string) ([]music.Artist, error) {
	return nil, nil
}
func (jobAuthMetadata) GetArtist(context.Context, string) (*music.Artist, error) { return nil, nil }
func (jobAuthMetadata) GetDiscography(context.Context, string) ([]music.Release, error) {
	return nil, nil
}
func (jobAuthMetadata) GetRelease(context.Context, string) (*music.Release, error) { return nil, nil }
func (jobAuthMetadata) GetReleaseTracks(context.Context, string) ([]music.Track, error) {
	return nil, nil
}

func setupJobAuthTestEnv(t *testing.T) *jobAuthTestEnv {
	t.Helper()
	db := dbtest.Open(t)
	usersRepo := repository.NewUsers(db)
	sessionsRepo := repository.NewSessions(db)
	limiter := auth.NewLimiter(20, 5*time.Minute)
	t.Cleanup(limiter.Close)
	authService := auth.NewService(usersRepo, sessionsRepo, limiter, nil)
	jobsRepo := repository.NewJobs(db)
	registry := provider.NewRegistry()
	registry.RegisterMetadata(jobAuthMetadata{})
	mgr := jobs.NewManagerForTestWithRegistry(jobsRepo, nil, registry)

	h := handlers.NewForTest(handlers.Deps{
		Auth: authService,
		Jobs: mgr,
	})

	router, err := api.NewRouter(api.RouterOptions{
		Handlers: h,
		Auth:     authService,
	})
	if err != nil {
		t.Fatalf("NewRouter: %v", err)
	}

	ctx := context.Background()

	// 1. Create Admin
	setupRes, err := authtest.Setup(ctx, authService, auth.SetupRequest{
		Username:    "admin_user",
		DisplayName: "Admin",
		Password:    "password123!",
	}, "127.0.0.1", "test")
	if err != nil {
		t.Fatalf("setup admin: %v", err)
	}

	// 2. Create two standard users: the owner of the test jobs and somebody else.
	signIn := func(username, display string) (string, string) {
		user, err := authService.CreateUser(ctx, auth.CreateUserRequest{
			Username:    username,
			DisplayName: display,
			Password:    "password123!",
			Role:        auth.RoleUser,
		})
		if err != nil {
			t.Fatalf("create user %s: %v", username, err)
		}
		res, err := authService.Login(ctx, auth.LoginRequest{
			Username: username,
			Password: "password123!",
		}, "127.0.0.1", "test")
		if err != nil {
			t.Fatalf("login %s: %v", username, err)
		}
		return user.ID, res.SessionToken
	}
	userID, userToken := signIn("standard_user", "Standard User")
	otherID, otherToken := signIn("other_user", "Other Person")

	// 3. Create a test job and item
	testJob := &jobs.Job{
		Type:             jobs.TypeTrack,
		Status:           jobs.StatusFailed,
		Priority:         jobs.PriorityNormal,
		Label:            "Auth Test Job",
		MetadataProvider: "spotify",
		MediaProvider:    "youtube",
		TargetID:         "target_1",
		Options:          jobs.DefaultOptions(),
		Total:            1,
		Failed:           1,
	}
	if err := jobsRepo.Create(ctx, testJob); err != nil {
		t.Fatalf("create job: %v", err)
	}
	testItemID := music.NewID()
	testItem2ID := music.NewID()
	items := []jobs.Item{
		{
			ID:          testItemID,
			JobID:       testJob.ID,
			Position:    1,
			Status:      jobs.ItemFailed,
			Label:       "Test Item 1",
			Attempts:    3,
			MaxAttempts: 3,
			ErrorCode:   "DOWNLOAD_FAILED",
		},
	}
	if err := jobsRepo.AddItems(ctx, testJob.ID, items); err != nil {
		t.Fatalf("add items: %v", err)
	}

	// Job 2 for single item retry
	testJob2 := &jobs.Job{
		Type:             jobs.TypeTrack,
		Status:           jobs.StatusFailed,
		Priority:         jobs.PriorityNormal,
		Label:            "Auth Test Job 2",
		MetadataProvider: "spotify",
		MediaProvider:    "youtube",
		TargetID:         "target_2",
		Options:          jobs.DefaultOptions(),
		Total:            1,
		Failed:           1,
	}
	if err := jobsRepo.Create(ctx, testJob2); err != nil {
		t.Fatalf("create job 2: %v", err)
	}
	items2 := []jobs.Item{

		{
			ID:          testItem2ID,
			JobID:       testJob2.ID,
			Position:    1,
			Status:      jobs.ItemFailed,
			Label:       "Test Item 2",
			Attempts:    3,
			MaxAttempts: 3,
			ErrorCode:   "DOWNLOAD_FAILED",
		},
	}
	if err := jobsRepo.AddItems(ctx, testJob2.ID, items2); err != nil {
		t.Fatalf("add items 2: %v", err)
	}

	csrfToken, err := auth.GenerateCSRFToken()
	if err != nil {
		t.Fatalf("generate CSRF: %v", err)
	}

	return &jobAuthTestEnv{
		router:     router,
		adminToken: setupRes.SessionToken,
		userToken:  userToken,
		otherToken: otherToken,
		adminID:    setupRes.User.ID,
		userID:     userID,
		otherID:    otherID,
		csrfToken:  csrfToken,
		jobID:      testJob.ID,
		jobID2:     testJob2.ID,
		itemID:     testItem2ID,
		jobsRepo:   jobsRepo,
		manager:    mgr,
	}
}

// newJob stores a job of owner ("" for none) in the given state with one
// failed item, so that every job route has something to act on.
func (env *jobAuthTestEnv) newJob(t *testing.T, owner string, status jobs.Status) (string, string) {
	t.Helper()
	ctx := context.Background()
	job := &jobs.Job{
		Type: jobs.TypeTrack, Status: status, Priority: jobs.PriorityNormal, Label: "Test job",
		MetadataProvider: "spotify", MediaProvider: "youtube", TargetID: music.NewID(),
		Options: jobs.DefaultOptions(), Total: 1, Failed: 1, CreatedBy: owner,
	}
	if err := env.jobsRepo.Create(ctx, job); err != nil {
		t.Fatalf("create job: %v", err)
	}
	itemID := music.NewID()
	if err := env.jobsRepo.AddItems(ctx, job.ID, []jobs.Item{{
		ID: itemID, JobID: job.ID, Position: 1, Status: jobs.ItemFailed, Label: "Item",
		Attempts: 3, MaxAttempts: 3, ErrorCode: "DOWNLOAD_FAILED",
	}}); err != nil {
		t.Fatalf("add item: %v", err)
	}
	return job.ID, itemID
}

// send makes an authenticated request with a valid CSRF token and returns the
// status, the error code and the raw body.
func (env *jobAuthTestEnv) send(t *testing.T, token, method, path string, body []byte) (int, string, string) {
	t.Helper()
	req := httptest.NewRequest(method, path, bytes.NewReader(body))
	req.AddCookie(&http.Cookie{Name: middleware.SessionCookieName, Value: token})
	req.AddCookie(&http.Cookie{Name: middleware.CSRFCookieName, Value: env.csrfToken})
	req.Header.Set(middleware.CSRFHeaderName, env.csrfToken)
	if len(body) > 0 {
		req.Header.Set("Content-Type", "application/json")
	}
	rec := httptest.NewRecorder()
	env.router.ServeHTTP(rec, req)
	var envelope struct {
		Error struct {
			Code string `json:"code"`
		} `json:"error"`
	}
	_ = json.Unmarshal(rec.Body.Bytes(), &envelope)
	return rec.Code, envelope.Error.Code, rec.Body.String()
}

// jobRoute is one mutating route on a single job.
type jobRoute struct {
	name    string
	method  string
	pattern string // as registered, for the route walk
	path    func(jobID, itemID string) string
	body    []byte
	// status is the job state the route can act on.
	status jobs.Status
}

var jobRoutes = []jobRoute{
	{"PATCH priority", http.MethodPatch, "/api/v1/jobs/{id}",
		func(j, _ string) string { return "/api/v1/jobs/" + j }, []byte(`{"priority":"high"}`), jobs.StatusFailed},
	{"PATCH paused", http.MethodPatch, "/api/v1/jobs/{id}",
		func(j, _ string) string { return "/api/v1/jobs/" + j }, []byte(`{"paused":true}`), jobs.StatusQueued},
	{"POST pause", http.MethodPost, "/api/v1/jobs/{id}/pause",
		func(j, _ string) string { return "/api/v1/jobs/" + j + "/pause" }, nil, jobs.StatusQueued},
	{"POST resume", http.MethodPost, "/api/v1/jobs/{id}/resume",
		func(j, _ string) string { return "/api/v1/jobs/" + j + "/resume" }, nil, jobs.StatusQueued},
	{"POST retry-failed", http.MethodPost, "/api/v1/jobs/{id}/retry-failed",
		func(j, _ string) string { return "/api/v1/jobs/" + j + "/retry-failed" }, nil, jobs.StatusFailed},
	{"POST item retry", http.MethodPost, "/api/v1/jobs/{id}/items/{item_id}/retry",
		func(j, i string) string { return "/api/v1/jobs/" + j + "/items/" + i + "/retry" }, nil, jobs.StatusFailed},
	{"DELETE cancel", http.MethodDelete, "/api/v1/jobs/{id}",
		func(j, _ string) string { return "/api/v1/jobs/" + j }, nil, jobs.StatusQueued},
}

// adminRoutes act on the whole queue and stay administrator-only.
var adminRoutes = []struct {
	name, method, path string
	body               []byte
}{
	{"DELETE history", http.MethodDelete, "/api/v1/jobs/history?older_than_days=30", nil},
	{"POST retry-blocked", http.MethodPost, "/api/v1/jobs/retry-blocked", nil},
	{"POST provider probe", http.MethodPost, "/api/v1/jobs/provider-pause/probe", nil},
	{"POST global pause", http.MethodPost, "/api/v1/storage/queue/pause", nil},
	{"POST global resume", http.MethodPost, "/api/v1/storage/queue/resume", nil},
}

// TestJobControlAuthMatrix: plain users change only their own jobs. Other
// people's jobs and jobs without an owner are for administrators, and so is
// the queue as a whole. Every request acts on a fresh job.
func TestJobControlAuthMatrix(t *testing.T) {
	env := setupJobAuthTestEnv(t)

	for _, route := range jobRoutes {
		t.Run(route.name, func(t *testing.T) {
			// Unauthenticated -> 401, without CSRF -> 403 before anything else.
			jobID, itemID := env.newJob(t, env.userID, route.status)
			req := httptest.NewRequest(route.method, route.path(jobID, itemID), bytes.NewReader(route.body))
			rec := httptest.NewRecorder()
			env.router.ServeHTTP(rec, req)
			if rec.Code != http.StatusUnauthorized {
				t.Errorf("unauthenticated: got %d, want 401", rec.Code)
			}
			req = httptest.NewRequest(route.method, route.path(jobID, itemID), bytes.NewReader(route.body))
			req.AddCookie(&http.Cookie{Name: middleware.SessionCookieName, Value: env.userToken})
			rec = httptest.NewRecorder()
			env.router.ServeHTTP(rec, req)
			if rec.Code != http.StatusForbidden {
				t.Errorf("without CSRF: got %d, want 403", rec.Code)
			}

			cases := []struct {
				actor, token, owner string
				want                int
			}{
				{"owner on own job", env.userToken, env.userID, http.StatusOK},
				{"other user on owner's job", env.otherToken, env.userID, http.StatusForbidden},
				{"administrator on owner's job", env.adminToken, env.userID, http.StatusOK},
				{"user on ownerless job", env.userToken, "", http.StatusForbidden},
				{"administrator on ownerless job", env.adminToken, "", http.StatusOK},
			}
			for _, c := range cases {
				jobID, itemID := env.newJob(t, c.owner, route.status)
				if route.name == "POST resume" {
					if err := env.jobsRepo.SetPaused(context.Background(), jobID, true); err != nil {
						t.Fatal(err)
					}
				}
				status, code, body := env.send(t, c.token, route.method, route.path(jobID, itemID), route.body)
				if status != c.want {
					t.Errorf("%s: got %d %s, want %d (%s)", c.actor, status, code, c.want, body)
				}
				if c.want == http.StatusForbidden && code != string(apperr.CodeForbidden) {
					t.Errorf("%s: code %q, want %s", c.actor, code, apperr.CodeForbidden)
				}
				if c.want == http.StatusForbidden {
					// A refused request changes nothing.
					job, err := env.jobsRepo.Get(context.Background(), jobID)
					if err != nil {
						t.Fatal(err)
					}
					if job.Status != route.status || job.Priority != jobs.PriorityNormal || (job.Paused != (route.name == "POST resume")) {
						t.Errorf("%s: refused request changed the job: %+v", c.actor, job)
					}
				}
			}

			status, code, _ := env.send(t, env.userToken, route.method, route.path("no-such-job", "no-such-item"), route.body)
			if status != http.StatusNotFound || code != string(apperr.CodeJobNotFound) {
				t.Errorf("unknown job: got %d %s, want 404 %s", status, code, apperr.CodeJobNotFound)
			}
		})
	}

	for _, route := range adminRoutes {
		t.Run(route.name, func(t *testing.T) {
			for _, token := range []string{env.userToken, env.otherToken} {
				status, code, _ := env.send(t, token, route.method, route.path, route.body)
				if status != http.StatusForbidden || code != string(apperr.CodeForbidden) {
					t.Errorf("user: got %d %s, want 403 %s", status, code, apperr.CodeForbidden)
				}
			}
			status, code, body := env.send(t, env.adminToken, route.method, route.path, route.body)
			if status != http.StatusOK {
				t.Errorf("administrator: got %d %s, want 200 (%s)", status, code, body)
			}
		})
	}
}

// TestEveryJobChangeIsInTheMatrix walks the router: a new mutating route under
// /jobs must be added to the matrix above, so that its guard is tested.
func TestEveryJobChangeIsInTheMatrix(t *testing.T) {
	env := setupJobAuthTestEnv(t)
	routes, ok := env.router.(chi.Routes)
	if !ok {
		t.Fatalf("router is %T, not a chi router", env.router)
	}
	known := map[string]bool{}
	for _, r := range jobRoutes {
		known[r.method+" "+r.pattern] = true
	}
	for _, r := range adminRoutes {
		known[r.method+" "+strings.SplitN(r.path, "?", 2)[0]] = true
	}
	var missing []string
	err := chi.Walk(routes, func(method, route string, _ http.Handler, _ ...func(http.Handler) http.Handler) error {
		if method == http.MethodGet || method == http.MethodHead || method == http.MethodOptions {
			return nil
		}
		if !strings.HasPrefix(route, "/api/v1/jobs") {
			return nil
		}
		if !known[method+" "+route] {
			missing = append(missing, method+" "+route)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	sort.Strings(missing)
	if len(missing) > 0 {
		t.Fatalf("job routes missing from the authorisation matrix: %v", missing)
	}
}

type jobViewJSON struct {
	ID            string  `json:"id"`
	CanManage     *bool   `json:"can_manage"`
	Own           *bool   `json:"own"`
	CreatedByName *string `json:"created_by_name"`
}

// TestJobVisibilityAndManageFlags: everybody reads every job; the payload says
// whether the caller may change it and whether it is theirs, and only an
// administrator learns who created it.
func TestJobVisibilityAndManageFlags(t *testing.T) {
	env := setupJobAuthTestEnv(t)
	own, _ := env.newJob(t, env.userID, jobs.StatusQueued)
	foreign, _ := env.newJob(t, env.otherID, jobs.StatusQueued)
	ownerless, _ := env.newJob(t, "", jobs.StatusQueued)

	list := func(token string) map[string]jobViewJSON {
		t.Helper()
		status, _, body := env.send(t, token, http.MethodGet, "/api/v1/jobs?limit=50", nil)
		if status != http.StatusOK {
			t.Fatalf("list: %d %s", status, body)
		}
		var resp struct {
			Data []jobViewJSON `json:"data"`
		}
		if err := json.Unmarshal([]byte(body), &resp); err != nil {
			t.Fatal(err)
		}
		out := map[string]jobViewJSON{}
		for _, j := range resp.Data {
			out[j.ID] = j
		}
		return out
	}

	userView := list(env.userToken)
	for id, want := range map[string][2]bool{own: {true, true}, foreign: {false, false}, ownerless: {false, false}} {
		got := userView[id]
		if got.CanManage == nil || got.Own == nil || *got.CanManage != want[0] || *got.Own != want[1] {
			t.Errorf("user view of %s: can_manage %v own %v, want %v", id, got.CanManage, got.Own, want)
		}
		if got.CreatedByName != nil {
			t.Errorf("user view of %s carries the creator's name %q", id, *got.CreatedByName)
		}
	}

	adminView := list(env.adminToken)
	for id, wantName := range map[string]string{own: "Standard User", foreign: "Other Person", ownerless: ""} {
		got := adminView[id]
		if got.CanManage == nil || !*got.CanManage || got.Own == nil || *got.Own {
			t.Errorf("admin view of %s: can_manage %v own %v", id, got.CanManage, got.Own)
		}
		name := ""
		if got.CreatedByName != nil {
			name = *got.CreatedByName
		}
		if name != wantName {
			t.Errorf("admin view of %s: creator %q, want %q", id, name, wantName)
		}
	}

	// No endpoint a plain user reads carries a creator's name or id.
	for _, path := range []string{
		"/api/v1/jobs?limit=50", "/api/v1/jobs/" + foreign, "/api/v1/jobs/summary",
	} {
		status, _, body := env.send(t, env.userToken, http.MethodGet, path, nil)
		if status != http.StatusOK {
			t.Fatalf("%s: %d %s", path, status, body)
		}
		for _, secret := range []string{"Other Person", env.otherID, "created_by"} {
			if strings.Contains(body, secret) {
				t.Errorf("%s leaks %q to a plain user: %s", path, secret, body)
			}
		}
	}

	// Detail and change answers carry the flags as well.
	status, _, body := env.send(t, env.userToken, http.MethodGet, "/api/v1/jobs/"+foreign, nil)
	if status != http.StatusOK || !strings.Contains(body, `"can_manage":false`) || !strings.Contains(body, `"own":false`) {
		t.Errorf("detail of a foreign job: %d %s", status, body)
	}
	status, _, body = env.send(t, env.userToken, http.MethodPost, "/api/v1/jobs/"+own+"/pause", nil)
	if status != http.StatusOK || !strings.Contains(body, `"can_manage":true`) || !strings.Contains(body, `"own":true`) {
		t.Errorf("pause answer of an own job: %d %s", status, body)
	}
}

// TestJobEventsCarryNoCreator: the live events everybody receives say nothing
// about who created a job.
func TestJobEventsCarryNoCreator(t *testing.T) {
	env := setupJobAuthTestEnv(t)
	events, unsubscribe := env.manager.Broker().Subscribe()
	defer unsubscribe()

	status, _, body := env.send(t, env.otherToken, http.MethodPost, "/api/v1/downloads/track",
		[]byte(`{"track_id":"t-events","provider":"fake"}`))
	if status != http.StatusAccepted {
		t.Fatalf("enqueue: %d %s", status, body)
	}
	jobID := gjsonID(t, body)
	if status, _, body := env.send(t, env.otherToken, http.MethodPost, "/api/v1/jobs/"+jobID+"/pause", nil); status != http.StatusOK {
		t.Fatalf("pause: %d %s", status, body)
	}

	deadline := time.After(2 * time.Second)
	seen := 0
	for seen < 2 {
		select {
		case ev := <-events:
			raw, err := json.Marshal(ev)
			if err != nil {
				t.Fatal(err)
			}
			for _, secret := range []string{"Other Person", "other_user", env.otherID, "created_by", "can_manage"} {
				if strings.Contains(string(raw), secret) {
					t.Errorf("event %s carries %q", raw, secret)
				}
			}
			seen++
		case <-deadline:
			t.Fatalf("saw %d events, want 2", seen)
		}
	}
}

func gjsonID(t *testing.T, body string) string {
	t.Helper()
	var resp struct {
		Data struct {
			ID string `json:"id"`
		} `json:"data"`
	}
	if err := json.Unmarshal([]byte(body), &resp); err != nil || resp.Data.ID == "" {
		t.Fatalf("no job id in %s: %v", body, err)
	}
	return resp.Data.ID
}

// TestEnqueueTakesTheCreatorFromTheSession: the job belongs to whoever is
// signed in. A body that tries to name a creator is refused like any unknown
// field.
func TestEnqueueTakesTheCreatorFromTheSession(t *testing.T) {
	env := setupJobAuthTestEnv(t)
	forged := []byte(`{"track_id":"t-1","provider":"fake","created_by":"` + env.otherID + `"}`)
	if status, code, resp := env.send(t, env.userToken, http.MethodPost, "/api/v1/downloads/track", forged); status != http.StatusBadRequest {
		t.Fatalf("body with created_by: %d %s (%s), want 400", status, code, resp)
	}

	status, _, resp := env.send(t, env.userToken, http.MethodPost, "/api/v1/downloads/track",
		[]byte(`{"track_id":"t-1","provider":"fake"}`))
	if status != http.StatusAccepted {
		t.Fatalf("enqueue: %d %s", status, resp)
	}
	if !strings.Contains(resp, `"own":true`) || !strings.Contains(resp, `"can_manage":true`) {
		t.Errorf("enqueue answer lacks the flags: %s", resp)
	}
	job, err := env.jobsRepo.Get(context.Background(), gjsonID(t, resp))
	if err != nil {
		t.Fatal(err)
	}
	if job.CreatedBy != env.userID {
		t.Fatalf("job belongs to %q, want the signed-in user %q", job.CreatedBy, env.userID)
	}
}

// TestEnqueueLimitPerUser: at the limit a plain user gets JOB_LIMIT_REACHED
// with 409 and a message naming the limit; administrators are exempt, and
// resuming or retrying existing jobs is never refused.
func TestEnqueueLimitPerUser(t *testing.T) {
	env := setupJobAuthTestEnv(t)
	env.manager.SetMaxWaitingJobsPerUser(2)

	enqueue := func(token, target string) (int, string, string) {
		return env.send(t, token, http.MethodPost, "/api/v1/downloads/artist",
			[]byte(`{"artist_id":"`+target+`","provider":"fake"}`))
	}
	for _, target := range []string{"a1", "a2"} {
		if status, _, body := enqueue(env.userToken, target); status != http.StatusAccepted {
			t.Fatalf("enqueue %s: %d %s", target, status, body)
		}
	}
	status, code, body := enqueue(env.userToken, "a3")
	if status != http.StatusConflict || code != string(apperr.CodeJobLimitReached) {
		t.Fatalf("third job: %d %s, want 409 %s (%s)", status, code, apperr.CodeJobLimitReached, body)
	}
	if !strings.Contains(body, "2 wartende Aufträge") {
		t.Errorf("message does not name the limit: %s", body)
	}

	// Another user and an administrator are not affected.
	if status, _, body := enqueue(env.otherToken, "b1"); status != http.StatusAccepted {
		t.Fatalf("other user: %d %s", status, body)
	}
	for _, target := range []string{"c1", "c2", "c3"} {
		if status, _, body := enqueue(env.adminToken, target); status != http.StatusAccepted {
			t.Fatalf("administrator %s: %d %s", target, status, body)
		}
	}

	// At the limit the user may still resume and retry what exists.
	paused, _ := env.newJob(t, env.userID, jobs.StatusQueued)
	if err := env.jobsRepo.SetPaused(context.Background(), paused, true); err != nil {
		t.Fatal(err)
	}
	if status, _, body := env.send(t, env.userToken, http.MethodPost, "/api/v1/jobs/"+paused+"/resume", nil); status != http.StatusOK {
		t.Errorf("resume at the limit: %d %s", status, body)
	}
	failed, itemID := env.newJob(t, env.userID, jobs.StatusFailed)
	if status, _, body := env.send(t, env.userToken, http.MethodPost, "/api/v1/jobs/"+failed+"/items/"+itemID+"/retry", nil); status != http.StatusOK {
		t.Errorf("item retry at the limit: %d %s", status, body)
	}

	// 0 turns the limit off.
	env.manager.SetMaxWaitingJobsPerUser(0)
	if status, _, body := enqueue(env.userToken, "a4"); status != http.StatusAccepted {
		t.Fatalf("no limit: %d %s", status, body)
	}
}

func TestJobsProgressAPI(t *testing.T) {
	env := setupJobAuthTestEnv(t)
	ctx := context.Background()

	// Create an artist batch job where parent row in DB has stale completed = 0
	parentJob := &jobs.Job{
		Type:             jobs.TypeArtist,
		Status:           jobs.StatusDownloading,
		Priority:         jobs.PriorityNormal,
		Label:            "Green Day Live Test",
		MetadataProvider: "ytmusic",
		MediaProvider:    "ytmusic",
		TargetID:         "target_greenday",
		Options:          jobs.DefaultOptions(),
		Total:            514,
		Completed:        0,
		Failed:           0,
		Skipped:          0,
	}
	if err := env.jobsRepo.Create(ctx, parentJob); err != nil {
		t.Fatalf("create parentJob: %v", err)
	}

	// Add 514 items: 166 completed, 4 matching, 344 pending
	items := make([]jobs.Item, 0, 514)
	for i := 0; i < 514; i++ {
		status := jobs.ItemPending
		if i < 166 {
			status = jobs.ItemCompleted
		} else if i < 170 {
			status = jobs.ItemMatching
		}
		items = append(items, jobs.Item{
			Position: i,
			Status:   status,
			Track:    music.Track{Title: "Song " + music.NewID()},
			Label:    "Song " + music.NewID(),
		})
	}
	if err := env.jobsRepo.AddItems(ctx, parentJob.ID, items); err != nil {
		t.Fatalf("add items: %v", err)
	}

	// 1. Test GET /api/v1/jobs (List Endpoint)
	reqList := httptest.NewRequest(http.MethodGet, "/api/v1/jobs?type=artist", nil)
	reqList.AddCookie(&http.Cookie{Name: middleware.SessionCookieName, Value: env.userToken})
	recList := httptest.NewRecorder()
	env.router.ServeHTTP(recList, reqList)

	if recList.Code != http.StatusOK {
		t.Fatalf("GET /api/v1/jobs: got %d, want 200 (%s)", recList.Code, recList.Body.String())
	}

	var listResp struct {
		Data []struct {
			ID        string `json:"id"`
			Total     int    `json:"total"`
			Completed int    `json:"completed"`
			Failed    int    `json:"failed"`
			Skipped   int    `json:"skipped"`
		} `json:"data"`
	}
	if err := json.Unmarshal(recList.Body.Bytes(), &listResp); err != nil {
		t.Fatalf("decode list response: %v", err)
	}
	if len(listResp.Data) != 1 {
		t.Fatalf("list returned %d items, want 1", len(listResp.Data))
	}
	jobInList := listResp.Data[0]
	if jobInList.ID != parentJob.ID {
		t.Fatalf("job ID = %s, want %s", jobInList.ID, parentJob.ID)
	}
	if jobInList.Total != 514 || jobInList.Completed != 166 {
		t.Errorf("List endpoint returned %d/%d, want 166/514", jobInList.Completed, jobInList.Total)
	}

	// 2. Test GET /api/v1/jobs/{id} (Detail Endpoint)
	reqDetail := httptest.NewRequest(http.MethodGet, "/api/v1/jobs/"+parentJob.ID, nil)
	reqDetail.AddCookie(&http.Cookie{Name: middleware.SessionCookieName, Value: env.userToken})
	recDetail := httptest.NewRecorder()
	env.router.ServeHTTP(recDetail, reqDetail)

	if recDetail.Code != http.StatusOK {
		t.Fatalf("GET /api/v1/jobs/{id}: got %d, want 200 (%s)", recDetail.Code, recDetail.Body.String())
	}

	var detailResp struct {
		Data struct {
			Job struct {
				ID        string `json:"id"`
				Total     int    `json:"total"`
				Completed int    `json:"completed"`
				Failed    int    `json:"failed"`
				Skipped   int    `json:"skipped"`
			} `json:"job"`
			Summary struct {
				Total     int `json:"total"`
				Completed int `json:"completed"`
				Failed    int `json:"failed"`
				Skipped   int `json:"skipped"`
			} `json:"summary"`
		} `json:"data"`
	}
	if err := json.Unmarshal(recDetail.Body.Bytes(), &detailResp); err != nil {
		t.Fatalf("decode detail response: %v", err)
	}
	if detailResp.Data.Job.Total != 514 || detailResp.Data.Job.Completed != 166 {
		t.Errorf("Detail job returned %d/%d, want 166/514",
			detailResp.Data.Job.Completed, detailResp.Data.Job.Total)
	}
	if detailResp.Data.Summary.Total != 514 || detailResp.Data.Summary.Completed != 166 {
		t.Errorf("Detail summary returned %d/%d, want 166/514",
			detailResp.Data.Summary.Completed, detailResp.Data.Summary.Total)
	}

	// 3. Consistency check between list and detail
	if jobInList.Completed != detailResp.Data.Job.Completed || jobInList.Total != detailResp.Data.Job.Total {
		t.Errorf("List (%d/%d) and Detail (%d/%d) inconsistent",
			jobInList.Completed, jobInList.Total,
			detailResp.Data.Job.Completed, detailResp.Data.Job.Total)
	}
}

func TestJobQueueSummaryEndpoint(t *testing.T) {
	env := setupJobAuthTestEnv(t)

	// 1. Unauthenticated request should fail with 401
	reqUnauth := httptest.NewRequest(http.MethodGet, "/api/v1/jobs/summary", nil)
	recUnauth := httptest.NewRecorder()
	env.router.ServeHTTP(recUnauth, reqUnauth)
	if recUnauth.Code != http.StatusUnauthorized {
		t.Fatalf("expected 401 for unauthenticated summary, got %d", recUnauth.Code)
	}

	// 2. Authenticated user request should succeed with 200
	reqAuth := httptest.NewRequest(http.MethodGet, "/api/v1/jobs/summary", nil)
	reqAuth.AddCookie(&http.Cookie{
		Name:  middleware.SessionCookieName,
		Value: env.userToken,
	})
	recAuth := httptest.NewRecorder()
	env.router.ServeHTTP(recAuth, reqAuth)
	if recAuth.Code != http.StatusOK {
		t.Fatalf("expected 200 for user summary, got %d: %s", recAuth.Code, recAuth.Body.String())
	}

	var summaryResp struct {
		Data jobs.QueueSummary `json:"data"`
	}
	if err := json.Unmarshal(recAuth.Body.Bytes(), &summaryResp); err != nil {
		t.Fatalf("decode summary response: %v", err)
	}

	if summaryResp.Data.ETAText == "" {
		t.Errorf("expected non-empty ETAText in summary")
	}
	if summaryResp.Data.ETAConfidence == "" {
		t.Errorf("expected non-empty ETAConfidence in summary")
	}
}
