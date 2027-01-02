package downloader

import (
	"bytes"
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"ytdm/backend/internal/ffmpeg"
)

func TestRustConverter(t *testing.T) {
	helper := os.Getenv("YTMDL_TEST_CONVERTER")
	if helper == "" {
		t.Skip("requires staged converter")
	}
	t.Setenv("YTMDL_RUST_CONVERTER", helper)
	dir := t.TempDir()
	input := filepath.Join(dir, "source.webm")
	target := filepath.Join(dir, "audio.opus")
	run := func(args ...string) []byte {
		t.Helper()
		out, err := exec.Command("ffmpeg", append([]string{"-v", "error", "-nostdin"}, args...)...).Output()
		if err != nil {
			t.Fatal(err)
		}
		return out
	}
	packets := func(file string) []byte {
		return run("-i", file, "-map", "0:a:0", "-c:a", "copy", "-f", "hash", "-hash", "sha256", "-")
	}
	run("-f", "lavfi", "-i", "anullsrc", "-f", "lavfi", "-i", "color=black:s=16x16", "-t", "0.3", "-c:a", "libopus", "-c:v", "libvpx", input)
	ctx := context.Background()
	d := &YTDLPDownloader{ffmpeg: ffmpeg.New("ffmpeg", time.Minute)}
	if err := d.extractAudio(ctx, input, target); err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(packets(input), packets(target)) {
		t.Fatal("extraction changed packets")
	}
	if err := d.remux(ctx, input, target); err == nil {
		t.Fatal("existing file replaced")
	}
	if err := os.Remove(target); err != nil {
		t.Fatal(err)
	}
	if err := d.transcode(ctx, input, target, 96); err != nil {
		t.Fatal(err)
	}
	if len(packets(target)) == 0 {
		t.Fatal("missing audio")
	}
	if err := os.Remove(target); err != nil {
		t.Fatal(err)
	}
	if err := d.remux(ctx, input, target); err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(packets(input), packets(target)) {
		t.Fatal("remux changed packets")
	}
	if err := os.Remove(target); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(input, filepath.Join(dir, "source.test")); err != nil {
		t.Fatal(err)
	}
	if err := d.remux(ctx, filepath.Join(dir, "source.test"), target); err == nil {
		t.Fatal("symlink accepted")
	}
	cancelled, cancel := context.WithCancel(ctx)
	cancel()
	if err := d.transcode(cancelled, input, target, 320); err == nil {
		t.Fatal("cancelled conversion started")
	}
	if _, err := os.Stat(target); !os.IsNotExist(err) {
		t.Fatal("unexpected output")
	}
}
