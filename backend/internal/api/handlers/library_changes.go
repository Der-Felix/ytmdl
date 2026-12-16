package handlers

import (
	"compress/gzip"
	"net/http"
	"strconv"
	"strings"

	"ytdm/backend/internal/api/response"
)

// changesMeta tells a client how to go on.
type changesMeta struct {
	Cursor  string `json:"cursor"`
	HasMore bool   `json:"has_more"`
	Full    bool   `json:"full"`
}

// LibraryChanges answers GET /library/changes: what changed in the library since
// a cursor, or without one the beginning of all of it.
func (h *Handlers) LibraryChanges(w http.ResponseWriter, r *http.Request) {
	limit, _, err := pagination(r, 2000, 5000)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	changes, err := h.deps.Catalog.Changes(r.Context(), queryString(r, "cursor"), limit)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	// A whole library is tens of megabytes of text that compresses well.
	w.Header().Set("Cache-Control", "no-store")
	w.Header().Add("Vary", "Accept-Encoding")
	if acceptsGzip(r) {
		w.Header().Set("Content-Encoding", "gzip")
		zipped, _ := gzip.NewWriterLevel(w, gzip.BestSpeed)
		defer func() { _ = zipped.Close() }()
		w = gzipWriter{ResponseWriter: w, zipped: zipped}
	}
	response.DataWithMeta(w, changes, changesMeta{Cursor: changes.Cursor, HasMore: changes.HasMore, Full: changes.Full})
}

type gzipWriter struct {
	http.ResponseWriter
	zipped *gzip.Writer
}

func (w gzipWriter) Write(p []byte) (int, error) { return w.zipped.Write(p) }

func acceptsGzip(r *http.Request) bool {
	for encoding := range strings.SplitSeq(r.Header.Get("Accept-Encoding"), ",") {
		name, quality, _ := strings.Cut(strings.TrimSpace(encoding), ";")
		if strings.EqualFold(strings.TrimSpace(name), "gzip") {
			quality, weighted := strings.CutPrefix(strings.ToLower(strings.ReplaceAll(quality, " ", "")), "q=")
			weight, err := strconv.ParseFloat(quality, 64)
			return !weighted || err != nil || weight > 0
		}
	}
	return false
}
