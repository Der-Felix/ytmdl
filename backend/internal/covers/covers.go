// Package covers serves small versions of the album and artist covers.
//
// Covers are stored as the providers deliver them, often 1400 pixels wide and
// several hundred kilobytes. A list shows two dozen of them at once. This
// package makes a smaller JPEG the first time one is asked for and keeps it on
// the local disk. Its address carries a hash of the original image, so a
// client may keep the answer for ever: a changed cover has another address.
package covers

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"image"
	"image/color"
	"image/jpeg"
	_ "image/png" // covers are JPEG, PNG or WebP
	"io"
	"io/fs"
	"log/slog"
	"math"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strconv"
	"sync"
	"syscall"
	"time"

	"golang.org/x/image/draw"
	_ "golang.org/x/image/webp"
	"golang.org/x/sync/semaphore"

	"ytdm/backend/internal/apperr"
	"ytdm/backend/internal/logging"
)

// Sizes are the longest sides, in pixels, a cover is offered in: list rows,
// grids, and the pages of one album, each with room for dense displays.
var Sizes = []int{128, 384, 800}

const (
	// MaxFileBytes bounds an original image file.
	MaxFileBytes = 8 << 20
	// maxPixels bounds the memory one conversion may need: a JPEG of this many
	// pixels takes about 40 MB while it is decoded, a PNG about 100 MB.
	maxPixels = 25_000_000

	// maxReads bounds the original files read at a time.
	maxReads = 16

	jpegQuality = 82
	hashLength  = 32

	// keepUnused protects files a request is just writing from the sweep.
	keepUnused = time.Hour
)

var hashPattern = regexp.MustCompile(`^[0-9a-f]{32}$`)

// Known is what has been recorded about a cover.
type Known struct {
	Hash string
	// Path is the image file relative to the library root, empty for an
	// uploaded image. Size and ModTimeNS tell whether the file changed.
	Path      string
	Size      int64
	ModTimeNS int64
}

// Source is everything needed to find the cover of one entity.
type Source struct {
	Known      Known
	Uploaded   []byte
	UploadedAt time.Time
	// AudioPaths holds one audio file of each folder to look in.
	AudioPaths []string
}

// Store keeps what is known about covers.
type Store interface {
	CoverSource(ctx context.Context, kind, id string) (Source, error)
	RecordCover(ctx context.Context, kind, id string, known Known, uploadedAt time.Time) error
	ForgetCover(ctx context.Context, kind, id string) ([]string, error)
	ForgetCoverFile(ctx context.Context, path string) ([]string, error)
	CoverHashesInUse(ctx context.Context, hashes []string) (map[string]bool, error)
	CoverFiles(ctx context.Context, after string, limit int) ([]Known, error)
}

// Options configures a Service.
type Options struct {
	Store Store
	// LibraryRoot is the music library the originals live in.
	LibraryRoot string
	// CacheDir holds the small versions. Everything in it can be made again.
	CacheDir string
	// Concurrency is the number of conversions at a time; 0 picks half of the
	// processors, at most four.
	Concurrency int64
	Logger      *slog.Logger
}

// Service makes and keeps small covers.
type Service struct {
	store    Store
	root     string
	cacheDir string
	convert  *semaphore.Weighted
	read     *semaphore.Weighted
	logger   *slog.Logger

	stop context.CancelFunc
	done sync.WaitGroup
}

// New returns a service. A cache directory that cannot be written does not
// stop the server: covers are then converted for every request.
func New(opts Options) *Service {
	if opts.Logger == nil {
		opts.Logger = slog.Default()
	}
	if opts.Concurrency <= 0 {
		opts.Concurrency = int64(min(4, max(1, runtime.NumCPU()/2)))
	}
	s := &Service{store: opts.Store, root: opts.LibraryRoot, cacheDir: opts.CacheDir,
		convert: semaphore.NewWeighted(opts.Concurrency), read: semaphore.NewWeighted(maxReads), logger: opts.Logger}
	if s.cacheDir != "" {
		if err := os.MkdirAll(s.cacheDir, 0o755); err != nil {
			s.logger.Warn("the cover cache cannot be used, covers are converted for every request",
				logging.KeyOperation, "covers", logging.KeyError, err.Error())
			s.cacheDir = ""
		}
	}
	return s
}

// Image is a converted cover.
type Image struct {
	Data []byte
	Hash string
	// Current is false when the request named another hash than the cover has.
	// Such an answer must not be kept under the requested address.
	Current bool
}

// ValidHash reports whether a request parameter has the form of a cover hash.
func ValidHash(hash string) bool { return hashPattern.MatchString(hash) }

// ValidSize reports whether covers are offered in this size.
func ValidSize(size int) bool { return slices.Contains(Sizes, size) }

var errNoCover = apperr.New(apperr.CodeFileNotFound, "Kein lokales Cover vorhanden.")

// Get returns the cover of an artist or release in one of Sizes. hash is the
// one the client knows, or empty. A cover that has been converted before is
// answered from the cache without asking the database: the hash names the image.
func (s *Service) Get(ctx context.Context, kind, id string, size int, hash string) (Image, error) {
	if hash != "" {
		if data := s.cached(hash, size); data != nil {
			return Image{Data: data, Hash: hash, Current: true}, nil
		}
	}

	src, err := s.store.CoverSource(ctx, kind, id)
	if err != nil {
		return Image{}, err
	}
	if len(src.Uploaded) == 0 {
		// A share that does not answer must not hold up conversions and
		// uploaded images, so reading files has places of its own.
		if err := s.read.Acquire(ctx, 1); err != nil {
			return Image{}, err
		}
		defer s.read.Release(1)
	}
	// The cover can be replaced between reading and recording it. Then the
	// second attempt sees the new one.
	for attempt := 0; ; attempt++ {
		original, known, err := s.original(src, size)
		if err != nil {
			// The share may be away: what was made from it still serves.
			if data := s.cached(src.Known.Hash, size); data != nil {
				return Image{Data: data, Hash: src.Known.Hash, Current: src.Known.Hash == hash}, nil
			}
			return Image{}, err
		}
		if known != src.Known {
			if err := s.store.RecordCover(ctx, kind, id, known, src.UploadedAt); err != nil {
				return Image{}, err
			}
			if attempt == 0 && known.Path != "" && !s.unchanged(known) {
				continue
			}
		}
		result := Image{Hash: known.Hash, Current: known.Hash == hash}
		if original == nil {
			if result.Data = s.cached(known.Hash, size); result.Data != nil {
				return result, nil
			}
			return Image{}, errNoCover
		}
		if result.Data = s.cached(known.Hash, size); result.Data != nil {
			return result, nil
		}
		// A list scrolled past quickly asks for many covers and gives up on
		// most; those leave the queue here.
		if err := s.convert.Acquire(ctx, 1); err != nil {
			return Image{}, err
		}
		result.Data, err = func() ([]byte, error) {
			defer s.convert.Release(1)
			return shrink(original, size)
		}()
		if err != nil {
			s.logger.Debug("cover could not be converted", logging.KeyOperation, "covers", logging.KeyError, err.Error())
			return Image{}, errNoCover
		}
		s.keep(known.Hash, size, result.Data)
		return result, nil
	}
}

// original reads the image a cover is made from. The data is nil when the file
// is the recorded one and the small version exists already.
func (s *Service) original(src Source, size int) ([]byte, Known, error) {
	if len(src.Uploaded) > 0 {
		return src.Uploaded, Known{Hash: Hash(src.Uploaded)}, nil
	}
	root, err := os.OpenRoot(s.root)
	if err != nil {
		return nil, Known{}, errNoCover
	}
	defer root.Close()

	file := openRecorded(root, src.Known.Path)
	if file == nil {
		if file = Open(root, s.root, src.AudioPaths); file == nil {
			return nil, Known{}, errNoCover
		}
	}
	defer file.Close()

	known := Known{Path: file.Path, Size: file.Info.Size(), ModTimeNS: file.Info.ModTime().UnixNano()}
	if known.Path == src.Known.Path && known.Size == src.Known.Size && known.ModTimeNS == src.Known.ModTimeNS &&
		s.cached(src.Known.Hash, size) != nil {
		return nil, src.Known, nil
	}
	data, err := io.ReadAll(io.LimitReader(file, MaxFileBytes+1))
	if err != nil || len(data) == 0 || len(data) > MaxFileBytes {
		return nil, Known{}, errNoCover
	}
	known.Hash = Hash(data)
	return data, known, nil
}

func openRecorded(root *os.Root, path string) *File {
	if path == "" {
		return nil
	}
	return openImage(root, path)
}

func (s *Service) unchanged(known Known) bool {
	root, err := os.OpenRoot(s.root)
	if err != nil {
		return true
	}
	defer root.Close()
	info, err := root.Stat(known.Path)
	return err != nil || (info.Size() == known.Size && info.ModTime().UnixNano() == known.ModTimeNS)
}

// Hash is the name of an image in cover addresses.
func Hash(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])[:hashLength]
}

// File is an image file beside the music.
type File struct {
	*os.File
	// Path is relative to the library root, with forward slashes.
	Path string
	Info fs.FileInfo
	MIME string
}

var fileNames = []string{"cover.jpg", "cover.jpeg", "cover.png", "cover.webp"}

// Open returns the first usable cover file in the folders of the given audio
// files, or nil. root confines symbolic links as well as ".." components, also
// while files are being renamed; only bounded raster images are opened.
func Open(root *os.Root, rootPath string, audioPaths []string) *File {
	seen := map[string]bool{}
	for _, audio := range audioPaths {
		if filepath.IsAbs(audio) {
			rel, err := filepath.Rel(rootPath, audio)
			if err != nil {
				continue
			}
			audio = rel
		}
		dir := filepath.Dir(audio)
		if seen[dir] {
			continue
		}
		seen[dir] = true
		for _, name := range fileNames {
			if file := openImage(root, filepath.Join(dir, name)); file != nil {
				return file
			}
		}
	}
	return nil
}

func openImage(root *os.Root, path string) *File {
	f, err := root.OpenFile(filepath.FromSlash(path), os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return nil
	}
	info, err := f.Stat()
	if err != nil || !info.Mode().IsRegular() || info.Size() <= 0 || info.Size() > MaxFileBytes {
		f.Close()
		return nil
	}
	header := make([]byte, 512)
	n, err := f.Read(header)
	if err != nil && !errors.Is(err, io.EOF) {
		f.Close()
		return nil
	}
	mime := http.DetectContentType(header[:n])
	if mime != "image/jpeg" && mime != "image/png" && mime != "image/webp" {
		f.Close()
		return nil
	}
	if _, err := f.Seek(0, io.SeekStart); err != nil {
		f.Close()
		return nil
	}
	return &File{File: f, Path: filepath.ToSlash(path), Info: info, MIME: mime}
}

// shrink makes a JPEG whose longest side is at most size. Transparent parts
// become the dark grey of uploaded covers. Small images keep their size.
func shrink(data []byte, size int) ([]byte, error) {
	config, _, err := image.DecodeConfig(bytes.NewReader(data))
	if err != nil {
		return nil, err
	}
	if config.Width < 1 || config.Height < 1 || config.Width > maxPixels/config.Height {
		return nil, errors.New("the image has an unusable size")
	}
	src, _, err := image.Decode(bytes.NewReader(data))
	if err != nil {
		return nil, err
	}
	ratio := math.Min(1, float64(size)/float64(max(config.Width, config.Height)))
	dst := image.NewRGBA(image.Rect(0, 0,
		max(1, int(math.Round(float64(config.Width)*ratio))),
		max(1, int(math.Round(float64(config.Height)*ratio)))))
	op := draw.Src
	if opaque, ok := src.(interface{ Opaque() bool }); !ok || !opaque.Opaque() {
		draw.Draw(dst, dst.Bounds(), image.NewUniform(color.RGBA{24, 24, 24, 255}), image.Point{}, draw.Src)
		op = draw.Over
	}
	draw.CatmullRom.Scale(dst, dst.Bounds(), src, src.Bounds(), op, nil)
	var out bytes.Buffer
	if err := jpeg.Encode(&out, dst, &jpeg.Options{Quality: jpegQuality}); err != nil {
		return nil, err
	}
	return out.Bytes(), nil
}

// --- the cache directory ----------------------------------------------------

func (s *Service) cachePath(hash string, size int) string {
	return filepath.Join(s.cacheDir, hash[:2], hash+"-"+strconv.Itoa(size)+".jpg")
}

func (s *Service) cached(hash string, size int) []byte {
	if s.cacheDir == "" || !ValidHash(hash) {
		return nil
	}
	data, err := os.ReadFile(s.cachePath(hash, size))
	if err != nil || len(data) == 0 {
		return nil
	}
	return data
}

func (s *Service) keep(hash string, size int, data []byte) {
	if s.cacheDir == "" {
		return
	}
	path := s.cachePath(hash, size)
	err := os.MkdirAll(filepath.Dir(path), 0o755)
	if err == nil {
		var tmp *os.File
		if tmp, err = os.CreateTemp(filepath.Dir(path), "new-*"); err == nil {
			_, err = tmp.Write(data)
			err = errors.Join(err, tmp.Close())
			if err == nil {
				err = os.Rename(tmp.Name(), path)
			}
			if err != nil {
				os.Remove(tmp.Name())
			}
		}
	}
	if err != nil {
		s.logger.Warn("a small cover could not be kept", logging.KeyOperation, "covers", logging.KeyError, err.Error())
	}
}

func (s *Service) remove(hash string) {
	for _, size := range Sizes {
		_ = os.Remove(s.cachePath(hash, size))
	}
}
