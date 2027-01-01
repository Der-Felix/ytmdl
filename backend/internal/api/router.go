// Package api wires the HTTP routes to the handlers.
package api

import (
	"net/http"
	"time"

	"github.com/go-chi/chi/v5"

	"log/slog"
	"ytdm/backend/internal/api/handlers"
	"ytdm/backend/internal/api/middleware"
	"ytdm/backend/internal/api/response"
	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/auth"
)

// RouterOptions configures the router.
type RouterOptions struct {
	Handlers *handlers.Handlers
	Auth     *auth.Service
	Logger   *slog.Logger

	// MaxRequestBytes bounds the size of a request body.
	MaxRequestBytes int64
	// RequestTimeout bounds how long a normal request may run. The event
	// stream is exempt from it.
	RequestTimeout time.Duration
	// CookieSecure forces the Secure flag on cookies.
	CookieSecure bool
}

// eventsPath is excluded from the request timeout because the stream is long
// lived by design.
const eventsPath = "/events"

// loudnessPath is excluded as well: the loudness analysis runs ffmpeg over a
// whole track under its own, longer deadline, which the general request
// timeout would cut short.
const loudnessPath = "/loudness"

// NewRouter builds the HTTP router.
func NewRouter(opts RouterOptions) (http.Handler, error) {
	if opts.Handlers == nil {
		return nil, apperr.New(apperr.CodeInternal, "The router needs a handler set.")
	}
	if opts.Auth == nil {
		return nil, apperr.New(apperr.CodeInternal, "The router needs an auth service.")
	}
	logger := opts.Logger
	if logger == nil {
		logger = slog.Default()
	}
	maxBytes := opts.MaxRequestBytes
	if maxBytes <= 0 {
		maxBytes = 1 << 20
	}
	timeout := opts.RequestTimeout
	if timeout <= 0 {
		timeout = 60 * time.Second
	}

	router := chi.NewRouter()
	router.Use(middleware.RequestID)
	router.Use(middleware.Recoverer(logger))
	router.Use(middleware.Logger(logger))
	router.Use(requestBodyLimit(maxBytes))
	router.Use(middleware.Timeout(timeout, eventsPath, loudnessPath))

	router.NotFound(response.NotFound)
	router.MethodNotAllowed(response.MethodNotAllowed)

	h := opts.Handlers

	router.Route("/api/v1", func(v1 chi.Router) {
		v1.Use(middleware.Authenticate(opts.Auth))
		v1.Use(middleware.EnsureCSRF(opts.CookieSecure))

		// Public endpoints
		v1.Get("/health", h.Health)

		v1.Route("/auth", func(authRouter chi.Router) {
			// The only endpoint that issues a CSRF token to a signed-out client.
			authRouter.With(middleware.IssueCSRF(opts.CookieSecure)).Get("/status", h.Status)

			// Pre-auth mutating routes (must supply valid CSRF token)
			authRouter.Group(func(preAuth chi.Router) {
				preAuth.Use(middleware.CSRF)
				preAuth.Post("/setup", h.Setup)
				preAuth.Post("/login", h.Login)
				preAuth.Post("/device", h.StartDevice)
				preAuth.Post("/device/poll", h.PollDevice)
			})

			// Authenticated auth routes
			authRouter.Group(func(authed chi.Router) {
				authed.Use(middleware.RequireAuth)
				authed.Get("/me", h.Me)

				authed.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Post("/logout", h.Logout)
					mutating.Post("/device/preview", h.PreviewDevice)
					mutating.Post("/device/confirm", h.ConfirmDevice)
					mutating.Post("/device/deny", h.DenyDevice)
				})
			})
		})

		// Authenticated Application Endpoints
		v1.Group(func(authed chi.Router) {
			authed.Use(middleware.RequireAuth)

			authed.Route("/profile", func(profile chi.Router) {
				profile.Get("/", h.GetProfile)
				profile.Get("/sessions", h.ListSessions)

				profile.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Patch("/", h.UpdateProfile)
					mutating.Post("/password", h.ChangePassword)
					mutating.Delete("/sessions/{id}", h.RevokeSession)
					mutating.Post("/sessions/revoke-others", h.RevokeOtherSessions)
				})
			})

			authed.Get("/providers", h.Providers)
			authed.Get("/search/artists", h.SearchArtists)
			authed.Get("/resolve", h.Resolve)

			authed.Route("/artists", func(artists chi.Router) {
				artists.Get("/{id}", h.GetArtist)
				artists.Get("/{id}/discography", h.GetDiscography)
			})

			authed.Get("/releases/{id}", h.GetRelease)

			authed.Route("/downloads", func(downloads chi.Router) {
				downloads.Use(middleware.CSRF)
				downloads.Post("/artist", h.DownloadArtist)
				downloads.Post("/release", h.DownloadRelease)
				downloads.Post("/track", h.DownloadTrack)
			})

			authed.Route("/subscriptions", func(subs chi.Router) {
				subs.Get("/", h.ListSubscriptions)
				subs.Get("/export", h.ExportSubscriptions)
				subs.Get("/runtime/snapshot", h.SubscriptionRuntime)
				subs.Get("/{id}", h.GetSubscription)

				// Subscriptions are shared by every account and decide what the
				// server downloads, so only administrators change them. Users
				// can read the list and export it.
				subs.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Use(middleware.RequireAdmin)
					mutating.Post("/", h.Subscribe)
					mutating.Post("/import/preview", h.PreviewImportSubscriptions)
					mutating.Post("/import/apply", h.ApplyImportSubscriptions)
					mutating.Post("/match", h.MatchSubscriptionNames)
					mutating.Patch("/{id}", h.UpdateSubscription)
					mutating.Delete("/{id}", h.DeleteSubscription)
					mutating.Post("/{id}/sync", h.SyncSubscription)
				})
			})

			authed.Route("/jobs", func(jobs chi.Router) {
				jobs.Get("/", h.ListJobs)
				jobs.Get("/summary", h.JobQueueSummary)
				jobs.Get("/runtime/snapshot", h.JobRuntime)
				jobs.Get("/runtime/admission", h.JobAdmission)
				jobs.Get("/{id}", h.GetJob)

				// Every job is readable by every account. Changes pass
				// RequireJobManager: a route with a job id ({id}) is for the
				// job's creator and administrators, a route without one acts
				// on the whole queue and is for administrators. A job id must
				// therefore always be named {id}.
				jobs.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Use(h.RequireJobManager)
					mutating.Patch("/{id}", h.UpdateJob)
					mutating.Post("/{id}/pause", h.PauseJob)
					mutating.Post("/{id}/resume", h.ResumeJob)
					mutating.Post("/{id}/retry-failed", h.RetryFailedJob)
					mutating.Post("/{id}/items/{item_id}/retry", h.RetryJobItem)
					mutating.Delete("/{id}", h.CancelJob)

					mutating.Group(func(admin chi.Router) {
						admin.Use(middleware.RequireAdmin)
						admin.Delete("/history", h.DeleteJobHistory)
						// Queue-wide actions after a provider block.
						admin.Post("/retry-blocked", h.RetryBlockedFailures)
						admin.Post("/provider-pause/probe", h.ProbeProvider)
					})
				})
			})

			authed.Route("/playlists", func(playlists chi.Router) {
				playlists.Get("/", h.ListPlaylists)
				playlists.Get("/{id}", h.GetPlaylist)

				playlists.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Post("/", h.CreatePlaylist)
					mutating.Patch("/{id}", h.UpdatePlaylist)
					mutating.Delete("/{id}", h.DeletePlaylist)
					mutating.Post("/{id}/tracks", h.AddPlaylistTrack)
					mutating.Post("/{id}/tracks/bulk", h.AddPlaylistTracks)
					mutating.Put("/{id}/rules", h.SetPlaylistRules)
					mutating.Delete("/{id}/tracks/{track_id}", h.RemovePlaylistTrack)
					mutating.Put("/{id}/tracks/reorder", h.ReorderPlaylistTracks)
				})
			})

			authed.Get("/history", h.ListeningHistory)
			authed.Get("/history/stats", h.ListeningStats)
			authed.Get("/playback/handoff", h.GetPlaybackHandoff)
			authed.Route("/listening-preferences", func(prefs chi.Router) {
				prefs.Get("/", h.ListeningPreferences)

				prefs.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Put("/", h.AddListeningPreference)
					mutating.Delete("/", h.RemoveListeningPreferenceByTarget)
					mutating.Delete("/{id}", h.RemoveListeningPreference)
				})
			})
			authed.Group(func(m chi.Router) {
				m.Use(middleware.CSRF)
				m.Post("/history", h.RecordPlayback)
				m.Post("/history/skips", h.RecordSkip)
				m.Post("/playback/handoff", h.SavePlaybackHandoff)
				m.Delete("/playback/handoff", h.DeletePlaybackHandoff)
				m.Delete("/history", h.ClearListeningHistory)
			})
			authed.Route("/favorites", func(favorites chi.Router) {
				favorites.Get("/", h.ListFavorites)
				favorites.Get("/ids", h.ListFavoriteIDs)
				favorites.Get("/{track_id}", h.IsFavoriteTrack)

				favorites.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Put("/{track_id}", h.FavoriteTrack)
					mutating.Delete("/{track_id}", h.UnfavoriteTrack)
				})
			})

			authed.Route("/library", func(library chi.Router) {
				library.Get("/stats", h.LibraryStats)
				library.Get("/runtime/scan-health", h.LibraryScanHealth)
				library.Get("/genres", h.LibraryGenres)
				library.Get("/duplicates", h.DuplicateGroups)
				library.Get("/radio", h.LocalRadio)
				library.Get("/radio/station", h.RadioStation)
				library.Get("/mixes", h.PersonalMixes)
				library.Get("/mixes/{id}", h.PersonalMix)
				library.With(middleware.RequireAdmin).Get("/audio-analysis", h.AudioAnalysisStatus)
				library.With(middleware.RequireAdmin).Get("/trash", h.LibraryTrash)
				for _, kind := range []string{"artists", "releases", "tracks"} {
					library.Get("/"+kind+"/{id}/artwork", h.LibraryArtwork(kind))
					library.Head("/"+kind+"/{id}/artwork", h.LibraryArtwork(kind))
				}
				for _, kind := range []string{"artists", "releases"} {
					library.Get("/"+kind+"/{id}/cover/{size}", h.LibraryCover(kind))
					library.Head("/"+kind+"/{id}/cover/{size}", h.LibraryCover(kind))
				}
				library.Get("/search", h.LibrarySearch)
				for _, kind := range []string{"artists", "releases", "tracks"} {
					library.Get("/index/"+kind, h.LibraryListIndex(kind))
				}
				library.Get("/changes", h.LibraryChanges)
				library.Get("/artists", h.LibraryArtists)
				library.Get("/artists/{id}", h.LibraryArtistDetail)
				library.Get("/artists/{id}/top-tracks", h.LibraryArtistTopTracks)
				library.Get("/releases", h.LibraryReleases)
				library.Get("/releases/{id}", h.LibraryReleaseDetail)
				library.Get("/tracks", h.LibraryTracks)
				library.Get("/tracks/{id}", h.LibraryTrackDetail)
				library.Get("/tracks/{id}/stream", h.StreamTrack)
				library.Head("/tracks/{id}/stream", h.StreamTrack)
				library.Get("/files/{id}/stream", h.StreamFile)
				library.Head("/files/{id}/stream", h.StreamFile)
				library.Get("/tracks/{id}/lyrics", h.TrackLyrics)
				library.Get("/lyrics/backfill", h.BackfillLyricsStatus)
				library.Get("/lyrics/backfill/preview", h.PreviewBackfillLyrics)
				library.Get("/compatibility", h.CompatibilityReport)
				library.Get("/scan", h.GetLibraryScan)
				library.Get("/audits", h.ListLibraryAudits)
				library.Get("/audits/current", h.GetCurrentLibraryAudit)
				library.Get("/audits/{id}", h.GetLibraryAudit)
				library.Get("/audits/{id}/findings", h.ListLibraryAuditFindings)
				library.Get("/naming-migration", h.GetNamingMigration)
				library.Get("/complete-releases", h.GetCompleteReleases)
				library.Get("/identity-migration", h.GetIdentityMigration)

				library.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Post("/duplicates/review", h.SaveDuplicateReview)
					mutating.Delete("/duplicates/review/{key}", h.ResetDuplicateReview)
					mutating.Post("/tracks/{id}/redownload", h.RedownloadLibraryTrack)
					mutating.Post("/tracks/{id}/retag", h.RetagLibraryTrack)
					mutating.Post("/tracks/{id}/loudness", h.AnalyzeTrackLoudness)
					mutating.Post("/tracks/{id}/lyrics/refresh", h.RefreshTrackLyrics)
					mutating.Delete("/tracks/{id}/lyrics", h.DeleteTrackLyrics)
					mutating.Post("/lyrics/backfill", h.BackfillLyrics)
					mutating.Post("/scan", h.StartLibraryScan)

					// Destructive library mutations & repairs require Administrator privileges
					mutating.Group(func(admin chi.Router) {
						admin.Use(middleware.RequireAdmin)
						// Reorganize moves files of the shared library on disk.
						admin.Post("/reorganize", h.Reorganize)
						admin.Post("/duplicates/remove", h.RemoveDuplicateVersions)
						admin.Post("/audio-analysis/{id}", h.AnalyzeAudioFingerprint)
						admin.Delete("/audio-analysis", h.ResetAudioAnalysis)
						admin.Post("/trash/{id}/restore", h.RestoreLibraryTrash)
						admin.Post("/trash/{id}/purge", h.PurgeLibraryTrash)
						admin.Post("/trash/recover", h.RecoverLibraryTrash)
						admin.Put("/artists/{id}/genres", h.UpdateArtistGenres)
						admin.Patch("/tracks/metadata", h.UpdateSelectedMetadata)
						for _, kind := range []string{"artists", "releases"} {
							admin.Put("/"+kind+"/{id}/artwork", h.UploadLibraryArtwork(kind))
							admin.Delete("/"+kind+"/{id}/artwork", h.DeleteLibraryArtwork(kind))
						}
						admin.Post("/audits", h.StartLibraryAudit)
						admin.Post("/audits/{id}/cancel", h.CancelLibraryAudit)
						// Completing releases writes copies into the shared library.
						admin.Post("/complete-releases/scan", h.StartCompleteReleasesScan)
						admin.Delete("/complete-releases/scan", h.CancelCompleteReleasesScan)
						admin.Post("/complete-releases/apply", h.ApplyCompleteReleases)
						admin.Post("/repairs/preview", h.PreviewLibraryRepairs)
						admin.Post("/repairs/apply", h.ApplyLibraryRepairs)
						admin.Post("/releases/{id}/artwork/preview", h.PreviewReleaseArtwork)
						admin.Post("/releases/{id}/artwork/refresh", h.RefreshReleaseArtwork)
						admin.Post("/artwork/preview", h.PreviewBulkArtwork)
						admin.Post("/artwork/refresh", h.RefreshBulkArtwork)
						admin.Delete("/releases/{id}", h.DeleteLibraryRelease)
						admin.Delete("/tracks/{id}", h.DeleteLibraryTrack)
						admin.Delete("/scan/issues/{id}", h.DeleteLibraryOrphanIssue)
					})
				})
			})

			authed.Get("/events", h.Events)
			authed.Get("/settings", h.GetSettings)

			// Administrator-Only Endpoints
			authed.Group(func(admin chi.Router) {
				admin.Use(middleware.RequireAdmin)

				admin.Route("/users", func(users chi.Router) {
					users.Get("/", h.ListUsers)
					users.Get("/{id}", h.GetUser)

					users.Group(func(mutating chi.Router) {
						mutating.Use(middleware.CSRF)
						mutating.Post("/", h.CreateUser)
						mutating.Patch("/{id}", h.UpdateUser)
						mutating.Post("/{id}/reset-password", h.ResetPassword)
						mutating.Delete("/{id}", h.DeleteUser)
					})
				})

				admin.Route("/storage", func(storageRouter chi.Router) {
					storageRouter.Get("/status", h.StorageStatus)
					storageRouter.Group(func(mutating chi.Router) {
						mutating.Use(middleware.CSRF)
						mutating.Post("/probe", h.StorageProbe)
						mutating.Post("/queue/pause", h.StorageQueuePause)
						mutating.Post("/queue/resume", h.StorageQueueResume)
					})
				})

				admin.Route("/system", func(systemRouter chi.Router) {
					systemRouter.Get("/update", h.GetUpdateStatus)
					systemRouter.Group(func(mutating chi.Router) {
						mutating.Use(middleware.CSRF)
						mutating.Post("/update/check", h.CheckUpdate)
						mutating.Put("/update/channel", h.SetUpdateChannel)
					})
				})

				registerMediaSessions := func(mediaSessions chi.Router) {
					mediaSessions.Get("/", h.ListMediaSessions)
					mediaSessions.Get("/{id}", h.GetMediaSession)

					mediaSessions.Group(func(mutating chi.Router) {
						mutating.Use(middleware.CSRF)
						mutating.Post("/", h.CreateMediaSession)
						mutating.Post("/{id}/cookies", h.UploadMediaSessionCookies)
						mutating.Post("/{id}/probe", h.ProbeMediaSession)
						mutating.Patch("/{id}", h.UpdateMediaSession)
						mutating.Delete("/{id}", h.DeleteMediaSession)
					})
				}
				admin.Route("/media-sessions", registerMediaSessions)
				admin.Route("/admin/media-sessions", registerMediaSessions)

				admin.Group(func(mutating chi.Router) {
					mutating.Use(middleware.CSRF)
					mutating.Put("/settings", h.UpdateSettings)
				})
			})
		})
	})

	return router, nil
}
