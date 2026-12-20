package handlers

import (
	"bytes"
	"crypto/sha256"
	"fmt"
	"io"
	"net/http"
	"os"
	"strconv"
	"time"

	"github.com/go-chi/chi/v5"

	"ytdm/backend/internal/api/response"
	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/covers"
)

func (h *Handlers) LibraryGenres(w http.ResponseWriter, r *http.Request) {
	genres, err := h.deps.Catalog.ListGenres(r.Context())
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, genres)
}

func (h *Handlers) UpdateArtistGenres(w http.ResponseWriter, r *http.Request) {
	var body struct {
		Genres *[]string `json:"genres"`
	}
	if err := decodeJSON(r, &body); err != nil {
		response.Error(w, r, err)
		return
	}
	if body.Genres == nil {
		response.Error(w, r, apperr.New(apperr.CodeInvalidRequest, "Genres müssen als Liste angegeben werden."))
		return
	}
	genres, err := h.deps.Catalog.SetArtistGenres(r.Context(), chi.URLParam(r, "id"), *body.Genres)
	if err != nil {
		response.Error(w, r, err)
		return
	}
	response.Data(w, http.StatusOK, genres)
}

// LibraryArtwork answers GET /library/{kind}/{id}/artwork with the original
// image. The small versions are at LibraryCover.
func (h *Handlers) LibraryArtwork(kind string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		src, err := h.deps.Catalog.CoverSource(r.Context(), kind, chi.URLParam(r, "id"))
		if err != nil {
			response.Error(w, r, err)
			return
		}
		if len(src.Uploaded) > 0 {
			w.Header().Set("ETag", fmt.Sprintf(`"%x"`, sha256.Sum256(src.Uploaded)))
			w.Header().Set("Content-Type", "image/jpeg")
			w.Header().Set("X-Content-Type-Options", "nosniff")
			w.Header().Set("Cache-Control", "private, no-cache")
			http.ServeContent(w, r, "cover.jpg", src.UploadedAt, bytes.NewReader(src.Uploaded))
			return
		}
		if h.deps.Library != nil && serveLocalArtwork(w, r, h.deps.Library.Root(), src.AudioPaths) {
			return
		}
		response.Error(w, r, apperr.New(apperr.CodeFileNotFound, "Kein lokales Cover vorhanden."))
	}
}

// serveLocalArtwork sends the first cover found beside the given audio files.
func serveLocalArtwork(w http.ResponseWriter, r *http.Request, rootPath string, audioPaths []string) bool {
	root, err := os.OpenRoot(rootPath)
	if err != nil {
		return false
	}
	defer root.Close()
	f := covers.Open(root, rootPath, audioPaths)
	if f == nil {
		return false
	}
	defer f.Close()
	w.Header().Set("Content-Type", f.MIME)
	w.Header().Set("X-Content-Type-Options", "nosniff")
	w.Header().Set("Cache-Control", "private, no-cache")
	http.ServeContent(w, r, f.Info.Name(), f.Info.ModTime(), io.NewSectionReader(f, 0, f.Info.Size()))
	return true
}

// LibraryCover answers GET /library/{kind}/{id}/cover/{size} with a small
// JPEG. With the parameter v, the cover_hash from a list, the answer never
// changes and may be kept for good; without it, or when the cover has changed
// since, the answer is the current cover and has to be asked for again.
func (h *Handlers) LibraryCover(kind string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		size, err := strconv.Atoi(chi.URLParam(r, "size"))
		if err != nil || !covers.ValidSize(size) {
			response.Error(w, r, apperr.Newf(apperr.CodeInvalidRequest, "Invalid cover size: must be one of %v.", covers.Sizes))
			return
		}
		hash := queryString(r, "v")
		if hash != "" && !covers.ValidHash(hash) {
			response.Error(w, r, apperr.New(apperr.CodeInvalidRequest, "Invalid cover version."))
			return
		}
		if h.deps.Covers == nil {
			response.Error(w, r, apperr.New(apperr.CodeFileNotFound, "Kein lokales Cover vorhanden."))
			return
		}
		cover, err := h.deps.Covers.Get(r.Context(), kind, chi.URLParam(r, "id"), size, hash)
		if err != nil {
			response.Error(w, r, err)
			return
		}
		w.Header().Set("ETag", fmt.Sprintf(`"%s-%d"`, cover.Hash, size))
		w.Header().Set("Content-Type", "image/jpeg")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		if cover.Current {
			w.Header().Set("Cache-Control", "private, max-age=31536000, immutable")
		} else {
			w.Header().Set("Cache-Control", "private, no-cache")
		}
		http.ServeContent(w, r, "cover.jpg", time.Time{}, bytes.NewReader(cover.Data))
	}
}
