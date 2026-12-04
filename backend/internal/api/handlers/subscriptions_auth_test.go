package handlers_test

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"

	"ytdm/backend/internal/api/middleware"
	"ytdm/backend/internal/apperr"
)

// Subscriptions decide what the server downloads for every account, so only
// administrators may change them. A user can still read the list and export it.
//
// The test environment has no subscription service: a request that passes the
// role check reaches the handler and fails there with INTERNAL. That is enough
// to tell "refused by the guard" from "let through".
func TestSubscriptionChangesNeedTheAdministratorRole(t *testing.T) {
	env := setupJobAuthTestEnv(t)

	send := func(token, method, path string, body []byte) (int, string) {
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
		return rec.Code, envelope.Error.Code
	}

	changes := []struct {
		method string
		path   string
		body   []byte
	}{
		{http.MethodPost, "/api/v1/subscriptions", []byte(`{"provider":"deezer","artist_source_id":"27","artist_name":"Daft Punk"}`)},
		{http.MethodPatch, "/api/v1/subscriptions/sub-1", []byte(`{"enabled":false}`)},
		{http.MethodDelete, "/api/v1/subscriptions/sub-1", nil},
		{http.MethodPost, "/api/v1/subscriptions/sub-1/sync", nil},
		{http.MethodPost, "/api/v1/subscriptions/import/preview", []byte(`{}`)},
		{http.MethodPost, "/api/v1/subscriptions/import/apply", []byte(`{}`)},
		{http.MethodPost, "/api/v1/subscriptions/match", []byte(`{"names":["Daft Punk"]}`)},
	}
	for _, c := range changes {
		t.Run(c.method+" "+c.path, func(t *testing.T) {
			status, code := send(env.userToken, c.method, c.path, c.body)
			if status != http.StatusForbidden || code != string(apperr.CodeForbidden) {
				t.Errorf("user: got %d %s, want 403 %s", status, code, apperr.CodeForbidden)
			}
			if _, code := send(env.adminToken, c.method, c.path, c.body); code == string(apperr.CodeForbidden) {
				t.Errorf("admin was refused by the role check")
			}
		})
	}

	reads := []string{"/api/v1/subscriptions", "/api/v1/subscriptions/export", "/api/v1/subscriptions/sub-1"}
	for _, path := range reads {
		t.Run("GET "+path, func(t *testing.T) {
			if _, code := send(env.userToken, http.MethodGet, path, nil); code == string(apperr.CodeForbidden) {
				t.Errorf("user was refused reading %s", path)
			}
		})
	}
}
