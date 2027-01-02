package handlers

import (
	"context"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/api/middleware"
	"ytdm/backend/internal/api/response"
	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/database/repository"
	"ytdm/backend/internal/library"
)

// LibraryArtists answers GET /library/artists.
func (h *Handlers) LibraryArtists(w http.ResponseWriter, r *http.Request) {
	list(w, r, 24, 120, artistFilter, h.deps.Catalog.ListArtistsFiltered, h.deps.Catalog.ArtistWindow)
}

// list answers a library list: by offset with the total, or, when the request
// has the parameter after, the rows behind that position without counting.
func list[F, T any](w http.ResponseWriter, r *http.Request, defaultLimit, maxLimit int,
	parse func(r *http.Request, limit, offset int) (F, error),
	byOffset func(context.Context, F) ([]T, int, error),
	byPosition func(context.Context, F) ([]T, repository.Window, error),
) {
	limit, offset, err := pagination(r, defaultLimit, maxLimit)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	filter, err := parse(r, limit, offset)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	if !r.URL.Query().Has("after") {
		items, total, err := byOffset(r.Context(), filter)
		if err != nil {
			response.Error(w, r, err)
			return
		}
		response.List(w, items, response.Meta{Count: len(items), Total: total, Limit: limit, Offset: offset})
		return
	}
	if offset > repository.MaxSkip {
		response.Error(w, r, apperr.Newf(apperr.CodeInvalidRequest, "offset must be at most %d together with after.", repository.MaxSkip))
		return
	}
	items, window, err := byPosition(r.Context(), filter)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Window(w, items, response.WindowMeta{Count: len(items), Limit: limit, HasMore: window.More, Next: window.Next})
}

// LibraryListIndex answers GET /library/index/{artists|releases|tracks}.
func (h *Handlers) LibraryListIndex(kind string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		var index *repository.ListIndex
		var err error
		switch kind {
		case "artists":
			index, err = indexOf(r, artistFilter, h.deps.Catalog.ArtistListIndex)
		case "releases":
			index, err = indexOf(r, releaseFilter, h.deps.Catalog.ReleaseListIndex)
		default:
			index, err = indexOf(r, trackFilter, h.deps.Catalog.TrackListIndex)
		}
		if err != nil {
			response.Error(w, r, err)
			return
		}
		response.Data(w, http.StatusOK, index)
	}
}

func indexOf[F any](r *http.Request, parse func(r *http.Request, limit, offset int) (F, error), read func(context.Context, F) (*repository.ListIndex, error)) (*repository.ListIndex, error) {
	filter, err := parse(r, 0, 0)
	if err != nil {
		return nil, err
	}
	return read(r.Context(), filter)
}

func artistFilter(r *http.Request, limit, offset int) (repository.ArtistListFilter, error) {
	return repository.ArtistListFilter{
		Genre:        queryString(r, "genre"),
		GenreMissing: queryString(r, "genre_missing") == "true",
		Query:        queryString(r, "q"),
		Sort:         queryString(r, "sort"),
		Order:        queryString(r, "order"),
		Limit:        limit,
		Offset:       offset,
		After:        queryString(r, "after"),
	}, nil
}

func yearOf(r *http.Request) (int, error) {
	raw := queryString(r, "year")
	if raw == "" {
		return 0, nil
	}
	year, err := strconv.Atoi(raw)
	if err != nil || year < 0 || year > 9999 {
		return 0, apperr.Newf(apperr.CodeInvalidRequest, "Ungültiges Jahr: %q.", raw)
	}
	return year, nil
}

func releaseFilter(r *http.Request, limit, offset int) (repository.ReleaseListFilter, error) {
	year, err := yearOf(r)
	return repository.ReleaseListFilter{
		Genre:        queryString(r, "genre"),
		GenreMissing: queryString(r, "genre_missing") == "true",
		Query:        queryString(r, "q"),
		ArtistID:     queryString(r, "artist_id"),
		ReleaseType:  queryString(r, "release_type"),
		Year:         year,
		InLibrary:    queryString(r, "in_library") == "true",
		Sort:         queryString(r, "sort"),
		Order:        queryString(r, "order"),
		Limit:        limit,
		Offset:       offset,
		After:        queryString(r, "after"),
	}, err
}

func trackFilter(r *http.Request, limit, offset int) (repository.TrackListFilter, error) {
	year, err := yearOf(r)
	if err != nil {
		return repository.TrackListFilter{}, err
	}
	filter := repository.TrackListFilter{
		Genre:        queryString(r, "genre"),
		GenreMissing: queryString(r, "genre_missing") == "true",
		Query:        queryString(r, "q"),
		ArtistID:     queryString(r, "artist_id"),
		ReleaseID:    queryString(r, "release_id"),
		LyricsState:  queryString(r, "lyrics_state"),
		Year:         year,
		Sort:         queryString(r, "sort"),
		Order:        queryString(r, "order"),
		Limit:        limit,
		Offset:       offset,
		After:        queryString(r, "after"),
	}
	if fav := strings.ToLower(queryString(r, "favorite")); fav == "true" || fav == "1" {
		user := middleware.UserFromContext(r.Context())
		if user == nil {
			return filter, apperr.New(apperr.CodeUnauthenticated, "Authentifizierung erforderlich für Favoriten-Filter.")
		}
		filter.FavoriteOnly, filter.UserID = true, user.ID
	}
	return filter, nil
}

// LibraryArtistDetail answers GET /library/artists/{id}.
func (h *Handlers) LibraryArtistDetail(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if id == "" {
		response.Error(w, r, apperr.New(apperr.CodeInvalidRequest, "Artist ID is required."))
		return
	}

	detail, err := h.deps.Catalog.GetLibraryArtistDetail(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, detail)
}

// LibraryReleases answers GET /library/releases.
func (h *Handlers) LibraryReleases(w http.ResponseWriter, r *http.Request) {
	list(w, r, 24, 120, releaseFilter, h.deps.Catalog.ListReleasesFiltered, h.deps.Catalog.ReleaseWindow)
}

// LibraryReleaseDetail answers GET /library/releases/{id}.
func (h *Handlers) LibraryReleaseDetail(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if id == "" {
		response.Error(w, r, apperr.New(apperr.CodeInvalidRequest, "Release ID is required."))
		return
	}

	detail, err := h.deps.Catalog.GetLibraryReleaseDetail(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, detail)
}

// LibraryTracks answers GET /library/tracks.
func (h *Handlers) LibraryTracks(w http.ResponseWriter, r *http.Request) {
	list(w, r, 50, 100, trackFilter, h.deps.Catalog.ListTracksFiltered, h.deps.Catalog.TrackWindow)
}

// LibraryTrackDetail answers GET /library/tracks/{id}.
func (h *Handlers) LibraryTrackDetail(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if id == "" {
		response.Error(w, r, apperr.New(apperr.CodeInvalidRequest, "Track ID is required."))
		return
	}

	detail, err := h.deps.Catalog.GetLibraryTrackDetail(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, detail)
}

// LibrarySearch answers GET /library/search.
func (h *Handlers) LibrarySearch(w http.ResponseWriter, r *http.Request) {
	q := queryString(r, "q")
	if len(q) > 200 {
		response.Error(w, r, apperr.New(apperr.CodeInvalidRequest, "Suchbegriff darf maximal 200 Zeichen lang sein."))
		return
	}

	limit := 5
	if rawLimit := queryString(r, "limit"); rawLimit != "" {
		if l, err := strconv.Atoi(rawLimit); err == nil && l > 0 {
			limit = min(l, 50)
		}
	}

	// lyrics=false leaves out the lyric hits.
	withLyrics := !strings.EqualFold(queryString(r, "lyrics"), "false") && queryString(r, "lyrics") != "0"
	results, err := h.deps.Catalog.SearchLibraryWithLyrics(r.Context(), q, limit, withLyrics)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, results)
}

// LibraryStats answers GET /library/stats.
func (h *Handlers) LibraryStats(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Data(w, http.StatusOK, map[string]any{"total_files": 0, "total_bytes": 0})
		return
	}
	stats, err := h.deps.LibraryService.Stats(r.Context())
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, stats)
}

// StartLibraryScan answers POST /library/scan.
func (h *Handlers) StartLibraryScan(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Data(w, http.StatusOK, map[string]any{"status": "completed"})
		return
	}
	scan, err := h.deps.LibraryService.Reconcile(r.Context())
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, scan)
}

// GetLibraryScan answers GET /library/scan.
func (h *Handlers) GetLibraryScan(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Data(w, http.StatusOK, map[string]any{"status": "completed", "issues": []any{}})
		return
	}
	limit, offset, err := pagination(r, 100, 500)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	statusFilter := queryString(r, "status")
	scan, err := h.deps.LibraryService.GetScan(r.Context(), statusFilter, limit, offset)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, scan)
}

// RedownloadLibraryTrack answers POST /library/tracks/{id}/redownload.
func (h *Handlers) RedownloadLibraryTrack(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	job, err := h.deps.LibraryService.RedownloadTrack(r.Context(), id, requestCreator(r))
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, h.jobViewOf(r.Context(), job))
}

// RetagLibraryTrack answers POST /library/tracks/{id}/retag.
func (h *Handlers) RetagLibraryTrack(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	if err := h.deps.LibraryService.RetagTrack(r.Context(), id); err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, map[string]any{"ok": true})
}

// DeleteLibraryTrack answers DELETE /library/tracks/{id}.
func (h *Handlers) DeleteLibraryTrack(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	if err := h.deps.LibraryService.DeleteTrack(r.Context(), id); err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, map[string]any{"ok": true})
}

// DeleteLibraryRelease answers DELETE /library/releases/{id}.
func (h *Handlers) DeleteLibraryRelease(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	if err := h.deps.LibraryService.DeleteRelease(r.Context(), id); err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, map[string]any{"ok": true})
}

// DeleteLibraryOrphanIssue answers DELETE /library/scan/issues/{id}.
func (h *Handlers) DeleteLibraryOrphanIssue(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	if err := h.deps.LibraryService.DeleteOrphanIssue(r.Context(), id); err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, map[string]any{"ok": true})
}

// TrackLyrics answers GET /library/tracks/{id}/lyrics.
func (h *Handlers) TrackLyrics(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	lyrics, err := h.deps.LibraryService.TrackLyrics(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, lyrics)
}

// RefreshTrackLyrics answers POST /library/tracks/{id}/lyrics/refresh.
func (h *Handlers) RefreshTrackLyrics(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	lyrics, err := h.deps.LibraryService.RefreshTrackLyrics(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, lyrics)
}

// DeleteTrackLyrics answers DELETE /library/tracks/{id}/lyrics.
func (h *Handlers) DeleteTrackLyrics(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	if err := h.deps.LibraryService.DeleteTrackLyrics(r.Context(), id); err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, map[string]any{"ok": true})
}

// BackfillLyrics answers POST /library/lyrics/backfill.
func (h *Handlers) BackfillLyrics(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	result, err := h.deps.LibraryService.StartBackfillLyrics()
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusAccepted, result)
}

// BackfillLyricsStatus answers GET /library/lyrics/backfill.
func (h *Handlers) BackfillLyricsStatus(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	status := h.deps.LibraryService.BackfillStatusOf()
	if status == nil {
		response.Data(w, http.StatusOK, map[string]any{"status": "idle"})
		return
	}
	response.Data(w, http.StatusOK, status)
}

// PreviewBackfillLyrics answers GET /library/lyrics/backfill/preview.
func (h *Handlers) PreviewBackfillLyrics(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	stats, err := h.deps.LibraryService.PreviewBackfillLyrics(r.Context())
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, stats)
}

// CompatibilityReport answers GET /library/compatibility.
func (h *Handlers) CompatibilityReport(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	report, err := h.deps.LibraryService.CompatibilityReport(r.Context())
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, report)
}

// Reorganize answers POST /library/reorganize.
func (h *Handlers) Reorganize(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	var req library.ReorganizeRequest
	if err := decodeJSON(r, &req); err != nil {
		response.Error(w, r, err)
		return
	}
	result, err := h.deps.LibraryService.Reorganize(r.Context(), req)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, result)
}

// AudioMIMEType returns the verified content-type for standard audio extensions.
func AudioMIMEType(ext string) string {
	switch strings.ToLower(strings.TrimSpace(ext)) {
	case ".opus", ".ogg":
		return "audio/ogg"
	case ".m4a":
		return "audio/mp4"
	case ".mp3":
		return "audio/mpeg"
	case ".flac":
		return "audio/flac"
	case ".wav":
		return "audio/wav"
	default:
		return "application/octet-stream"
	}
}

// StreamFile answers GET /library/files/{id}/stream.
func (h *Handlers) StreamFile(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	absPath, file, err := h.deps.LibraryService.StreamFile(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	serveAudioFile(w, r, absPath, file.Path)
}

// StreamTrack answers GET /library/tracks/{id}/stream.
func (h *Handlers) StreamTrack(w http.ResponseWriter, r *http.Request) {
	id := chi.URLParam(r, "id")
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	absPath, file, err := h.deps.LibraryService.StreamTrack(r.Context(), id)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	serveAudioFile(w, r, absPath, file.Path)
}

func serveAudioFile(w http.ResponseWriter, r *http.Request, absPath, relPath string) {
	f, err := os.Open(absPath)
	if err != nil {
		if os.IsNotExist(err) {
			response.Fail(w, r, apperr.CodeFileNotFound, "Audio file is missing from storage.")
			return
		}
		response.Fail(w, r, apperr.CodeInternal, "Failed to open audio file.")
		return
	}
	defer f.Close()

	stat, err := f.Stat()
	if err != nil || stat.IsDir() {
		response.Fail(w, r, apperr.CodeFileNotFound, "Audio file is inaccessible.")
		return
	}

	ext := filepath.Ext(relPath)
	mimeType := AudioMIMEType(ext)

	w.Header().Set("Content-Type", mimeType)
	w.Header().Set("Accept-Ranges", "bytes")
	http.ServeContent(w, r, filepath.Base(relPath), stat.ModTime(), f)
}

// LibraryScanHealth supplies the transient scan counts for the Rust catalogue.
func (h *Handlers) LibraryScanHealth(w http.ResponseWriter, r *http.Request) {
	if h.deps.LibraryService == nil {
		response.Fail(w, r, apperr.CodeInternal, "Library service is unavailable.")
		return
	}
	w.Header().Set("Cache-Control", "no-store")
	healthy, issues, scanned := h.deps.LibraryService.ScanHealth()
	response.OK(w, r, map[string]any{"healthy": healthy, "issues": issues, "scanned": scanned})
}
