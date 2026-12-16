package covers

import (
	"bytes"
	"context"
	"errors"
	"hash/crc32"
	"image"
	"image/color"
	"image/jpeg"
	"image/png"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"
)

// memoryStore is a Store without a database; reads counts CoverSource calls.
type memoryStore struct {
	mu       sync.Mutex
	known    map[string]Known
	audio    []string
	uploaded []byte
	reads    int
	onRecord func()
}

func (m *memoryStore) CoverSource(_ context.Context, kind, id string) (Source, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.reads++
	return Source{Known: m.known[kind+id], Uploaded: m.uploaded, AudioPaths: m.audio}, nil
}

func (m *memoryStore) RecordCover(_ context.Context, kind, id string, known Known, _ time.Time) error {
	m.mu.Lock()
	m.known[kind+id] = known
	hook := m.onRecord
	m.onRecord = nil
	m.mu.Unlock()
	if hook != nil {
		hook()
	}
	return nil
}

func (m *memoryStore) ForgetCover(ctx context.Context, kind, id string) ([]string, error) {
	if ctx.Err() != nil {
		return nil, ctx.Err()
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	known, ok := m.known[kind+id]
	delete(m.known, kind+id)
	if !ok {
		return nil, nil
	}
	return []string{known.Hash}, nil
}

func (m *memoryStore) ForgetCoverFile(_ context.Context, path string) ([]string, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	for key, known := range m.known {
		if known.Path == path {
			delete(m.known, key)
		}
	}
	return nil, nil
}

func (m *memoryStore) CoverHashesInUse(_ context.Context, hashes []string) (map[string]bool, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	used := map[string]bool{}
	for _, known := range m.known {
		used[known.Hash] = true
	}
	return used, nil
}

func (m *memoryStore) CoverFiles(_ context.Context, after string, _ int) ([]Known, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	var out []Known
	for _, known := range m.known {
		if known.Path > after {
			out = append(out, known)
		}
	}
	return out, nil
}

func picture(width, height int, shade uint8) image.Image {
	img := image.NewRGBA(image.Rect(0, 0, width, height))
	for y := range height {
		for x := range width {
			img.Set(x, y, color.RGBA{shade, uint8(x), uint8(y), 255})
		}
	}
	return img
}

func jpegOf(t *testing.T, img image.Image) []byte {
	t.Helper()
	var out bytes.Buffer
	if err := jpeg.Encode(&out, img, nil); err != nil {
		t.Fatal(err)
	}
	return out.Bytes()
}

// setup returns a service whose library holds one album with the given cover.
func setup(t *testing.T, cover []byte) (*Service, *memoryStore, string) {
	t.Helper()
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "Artist", "Album"), 0o755); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(root, "Artist", "Album", "cover.jpg")
	if cover != nil {
		if err := os.WriteFile(path, cover, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	store := &memoryStore{known: map[string]Known{}, audio: []string{"Artist/Album/01 - Song.opus"}}
	return New(Options{Store: store, LibraryRoot: root, CacheDir: filepath.Join(t.TempDir(), "covers"), Concurrency: 2}), store, path
}

func replaced(t *testing.T, s *Service, id string) {
	t.Helper()
	if err := s.Replace(context.Background(), "releases", id, func() error { return nil }); err != nil {
		t.Fatal(err)
	}
}

// TestReplaceCleansUpForAClientThatIsGone: the request ends right after the
// cover was replaced.
func TestReplaceCleansUpForAClientThatIsGone(t *testing.T) {
	s, store, _ := setup(t, jpegOf(t, picture(600, 600, 10)))
	if _, err := s.Get(context.Background(), "releases", "r1", 128, ""); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	if err := s.Replace(ctx, "releases", "r1", func() error {
		// Another request still records the old cover.
		_, err := s.Get(context.Background(), "releases", "r1", 128, "")
		cancel()
		return err
	}); err != nil {
		t.Fatal(err)
	}
	if files := cacheFiles(t, s); len(files) != 0 || len(store.known) != 0 {
		t.Fatalf("left behind: %v, %d records", files, len(store.known))
	}
}

// TestCoversOutliveTheShare: with the files away, what was made from them is
// still shown, and nothing waits for the share that does not need it.
func TestCoversOutliveTheShare(t *testing.T) {
	s, store, path := setup(t, jpegOf(t, picture(600, 600, 10)))
	ctx := context.Background()
	first, err := s.Get(ctx, "releases", "r1", 128, "")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if got, err := s.Get(ctx, "releases", "r1", 128, ""); err != nil || got.Hash != first.Hash || got.Current {
		t.Fatalf("without the file: %+v %v", got.Hash, err)
	}
	if err := s.read.Acquire(ctx, maxReads); err != nil {
		t.Fatal(err)
	}
	store.uploaded = jpegOf(t, picture(200, 200, 90))
	if _, err := s.Get(ctx, "artists", "a1", 128, ""); err != nil {
		t.Fatalf("an uploaded image waited for the share: %v", err)
	}
}

func cacheFiles(t *testing.T, s *Service) []string {
	t.Helper()
	files, err := filepath.Glob(filepath.Join(s.cacheDir, "*", "*"))
	if err != nil {
		t.Fatal(err)
	}
	return files
}

func TestCoverIsMadeOnceAndThenServedWithoutTheDatabase(t *testing.T) {
	s, store, path := setup(t, jpegOf(t, picture(1000, 500, 10)))
	ctx := context.Background()

	first, err := s.Get(ctx, "releases", "r1", 384, "")
	if err != nil {
		t.Fatal(err)
	}
	if first.Current {
		t.Error("an answer to a request without a hash must not be kept for good")
	}
	config, format, err := image.DecodeConfig(bytes.NewReader(first.Data))
	if err != nil || format != "jpeg" || config.Width != 384 || config.Height != 192 {
		t.Fatalf("got %v %dx%d (%v), want a JPEG of 384x192", format, config.Width, config.Height, err)
	}
	if store.reads != 1 {
		t.Errorf("the first request read the database %d times, want once", store.reads)
	}

	// Not even the original is needed any more.
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	again, err := s.Get(ctx, "releases", "r1", 384, first.Hash)
	if err != nil || !again.Current || !bytes.Equal(again.Data, first.Data) {
		t.Fatalf("second answer differs: current=%v err=%v", again.Current, err)
	}
	if store.reads != 1 {
		t.Errorf("a known cover read the database: %d reads", store.reads)
	}
}

func TestReplacedCoverIsNeverKeptUnderTheOldAddress(t *testing.T) {
	s, _, path := setup(t, jpegOf(t, picture(600, 600, 10)))
	ctx := context.Background()
	old, err := s.Get(ctx, "releases", "r1", 384, "")
	if err != nil {
		t.Fatal(err)
	}

	if err := os.WriteFile(path, jpegOf(t, picture(700, 700, 200)), 0o644); err != nil {
		t.Fatal(err)
	}
	replaced(t, s, "r1")
	if files := cacheFiles(t, s); len(files) != 0 {
		t.Fatalf("small versions of the replaced cover are left: %v", files)
	}
	got, err := s.Get(ctx, "releases", "r1", 384, old.Hash)
	if err != nil {
		t.Fatal(err)
	}
	if got.Current || got.Hash == old.Hash {
		t.Fatalf("the new cover was declared permanent under the old hash: %+v", got.Hash)
	}
	if next, err := s.Get(ctx, "releases", "r1", 384, got.Hash); err != nil || !next.Current {
		t.Fatalf("the new address does not work: %v", err)
	}
}

func TestCoverReplacedWhileItIsReadIsNoticed(t *testing.T) {
	s, store, path := setup(t, jpegOf(t, picture(600, 600, 10)))
	replacement := jpegOf(t, picture(500, 500, 200))
	store.onRecord = func() {
		if err := os.WriteFile(path, replacement, 0o644); err != nil {
			t.Error(err)
		}
	}
	got, err := s.Get(context.Background(), "releases", "r1", 128, "")
	if err != nil {
		t.Fatal(err)
	}
	if want := Hash(replacement); got.Hash != want || store.known["releasesr1"].Hash != want {
		t.Fatalf("served %s and recorded %s, want %s", got.Hash, store.known["releasesr1"].Hash, want)
	}
}

func TestSharedCoverSurvivesTheDeletionOfOneAlbum(t *testing.T) {
	s, _, _ := setup(t, jpegOf(t, picture(600, 600, 10)))
	ctx := context.Background()
	for _, id := range []string{"r1", "r2"} {
		if _, err := s.Get(ctx, "releases", id, 128, ""); err != nil {
			t.Fatal(err)
		}
	}
	replaced(t, s, "r1")
	if files := cacheFiles(t, s); len(files) != 1 {
		t.Fatalf("%d small versions, want the one the other album shows", len(files))
	}
	replaced(t, s, "r2")
	if files := cacheFiles(t, s); len(files) != 0 {
		t.Fatalf("unused small versions are left: %v", files)
	}
}

func TestUploadedImageWinsAndSmallImagesAreNotEnlarged(t *testing.T) {
	s, store, _ := setup(t, jpegOf(t, picture(600, 600, 10)))
	store.uploaded = jpegOf(t, picture(200, 100, 90))
	got, err := s.Get(context.Background(), "artists", "a1", 800, "")
	if err != nil {
		t.Fatal(err)
	}
	config, _, err := image.DecodeConfig(bytes.NewReader(got.Data))
	if err != nil || config.Width != 200 || config.Height != 100 {
		t.Fatalf("got %dx%d (%v), want the uploaded 200x100", config.Width, config.Height, err)
	}
}

func TestTransparentPNGGetsADarkBackground(t *testing.T) {
	var transparent bytes.Buffer
	if err := png.Encode(&transparent, image.NewNRGBA(image.Rect(0, 0, 300, 300))); err != nil {
		t.Fatal(err)
	}
	data, err := shrink(transparent.Bytes(), 128)
	if err != nil {
		t.Fatal(err)
	}
	img, err := jpeg.Decode(bytes.NewReader(data))
	if err != nil {
		t.Fatal(err)
	}
	if r, g, b, _ := img.At(64, 64).RGBA(); r>>8 > 30 || g>>8 > 30 || b>>8 > 30 {
		t.Fatalf("transparent pixels became %d,%d,%d", r>>8, g>>8, b>>8)
	}
}

func TestUnusableImagesAreRefused(t *testing.T) {
	for name, data := range map[string][]byte{
		"no image":  []byte("<svg onload=alert(1)>"),
		"truncated": jpegOf(t, picture(600, 600, 10))[:400],
		// Claims 60000 by 60000 pixels: decoding it would need 14 GB.
		"too many pixels": bigPNG(t),
	} {
		s, _, _ := setup(t, data)
		if _, err := s.Get(context.Background(), "releases", "r1", 384, ""); !errors.Is(err, errNoCover) {
			t.Errorf("%s: %v, want no cover", name, err)
		}
		if files := cacheFiles(t, s); len(files) != 0 {
			t.Errorf("%s: kept %v", name, files)
		}
	}
}

// bigPNG is a valid PNG header for a huge image.
func bigPNG(t *testing.T) []byte {
	t.Helper()
	var out bytes.Buffer
	if err := png.Encode(&out, image.NewGray(image.Rect(0, 0, 1, 1))); err != nil {
		t.Fatal(err)
	}
	data := out.Bytes()
	copy(data[16:24], []byte{0, 0, 0xea, 0x60, 0, 0, 0xea, 0x60})
	sum := crc32.ChecksumIEEE(data[12:29])
	copy(data[29:33], []byte{byte(sum >> 24), byte(sum >> 16), byte(sum >> 8), byte(sum)})
	if config, err := png.DecodeConfig(bytes.NewReader(data)); err != nil || config.Width != 60000 {
		t.Fatalf("the test image is wrong: %v %v", config, err)
	}
	return data
}

func TestAnAbandonedRequestLeavesTheQueue(t *testing.T) {
	s, _, _ := setup(t, jpegOf(t, picture(600, 600, 10)))
	ctx := context.Background()
	if err := s.convert.Acquire(ctx, 2); err != nil {
		t.Fatal(err)
	}
	waiting, cancel := context.WithCancel(ctx)
	result := make(chan error, 1)
	go func() {
		_, err := s.Get(waiting, "releases", "r1", 384, "")
		result <- err
	}()
	cancel()
	if err := <-result; !errors.Is(err, context.Canceled) {
		t.Fatalf("got %v", err)
	}
	if files := cacheFiles(t, s); len(files) != 0 {
		t.Fatal("the abandoned request was worked on")
	}
}

func TestSweepFindsForeignChangesAndUnusedFiles(t *testing.T) {
	s, store, path := setup(t, jpegOf(t, picture(600, 600, 10)))
	ctx := context.Background()
	if _, err := s.Get(ctx, "releases", "r1", 384, ""); err != nil {
		t.Fatal(err)
	}
	if changed, removed, err := s.Sweep(ctx); err != nil || changed != 0 || removed != 0 {
		t.Fatalf("an untouched library: changed=%d removed=%d err=%v", changed, removed, err)
	}

	// Another program replaces the file.
	if err := os.WriteFile(path, jpegOf(t, picture(300, 300, 99)), 0o644); err != nil {
		t.Fatal(err)
	}
	if changed, removed, err := s.Sweep(ctx); err != nil || changed != 1 || removed != 0 {
		t.Fatalf("a new small version is protected for an hour: changed=%d removed=%d err=%v", changed, removed, err)
	}
	old := time.Now().Add(-2 * keepUnused)
	for _, file := range cacheFiles(t, s) {
		if err := os.Chtimes(file, old, old); err != nil {
			t.Fatal(err)
		}
	}
	if _, removed, err := s.Sweep(ctx); err != nil || removed != 1 {
		t.Fatalf("removed=%d err=%v, want the unused version gone", removed, err)
	}

	// A share that is away must not empty the records.
	if _, err := s.Get(ctx, "releases", "r1", 384, ""); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if changed, _, err := s.Sweep(ctx); err != nil || changed != 0 || len(store.known) != 1 {
		t.Fatalf("a missing file was treated as a change: changed=%d err=%v", changed, err)
	}
}

func TestCoversWorkWithoutACacheDirectory(t *testing.T) {
	root := t.TempDir()
	blocker := filepath.Join(root, "file")
	if err := os.WriteFile(blocker, []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	s, store, _ := setup(t, jpegOf(t, picture(600, 600, 10)))
	s = New(Options{Store: store, LibraryRoot: s.root, CacheDir: filepath.Join(blocker, "covers")})
	first, err := s.Get(context.Background(), "releases", "r1", 128, "")
	if err != nil {
		t.Fatal(err)
	}
	if got, err := s.Get(context.Background(), "releases", "r1", 128, first.Hash); err != nil || !got.Current {
		t.Fatalf("second request: %v", err)
	}
	if _, _, err := s.Sweep(context.Background()); err != nil {
		t.Fatal(err)
	}
}
