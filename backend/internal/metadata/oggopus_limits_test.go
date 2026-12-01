package metadata

import (
	"bytes"
	"encoding/binary"
	"os"
	"path/filepath"
	"testing"

	"ytdm/backend/internal/apperr"
)

// writeOpusFixture writes a minimal Ogg Opus file whose comment packet is
// given as raw bytes, so a test can hand the reader a header no tagger would
// produce.
func writeOpusFixture(t *testing.T, tagsPacket []byte) string {
	t.Helper()
	const serial = 7

	head := append([]byte(opusHeadMagic), make([]byte, 11)...)
	headPage := oggPage{
		headerType: headerTypeBOS,
		serial:     serial,
		segments:   lacing(len(head)),
		payload:    head,
	}

	var out bytes.Buffer
	out.Write(headPage.encode(0))
	if _, err := writePacketPages(&out, serial, 1, 0, tagsPacket); err != nil {
		t.Fatalf("write comment packet: %v", err)
	}

	path := filepath.Join(t.TempDir(), "crafted.opus")
	if err := os.WriteFile(path, out.Bytes(), 0o600); err != nil {
		t.Fatalf("write fixture: %v", err)
	}
	return path
}

// TestReadOpusCommentsRejectsAnImpossibleCount covers a comment count that the
// packet cannot hold. Before the count was checked it sized an allocation of
// tens of gigabytes, which ends the whole process rather than failing a call.
func TestReadOpusCommentsRejectsAnImpossibleCount(t *testing.T) {
	packet := buildOpusTags("vendor", []string{"TITLE=Song"})
	countOffset := len(opusTagsMagic) + 4 + len("vendor")
	binary.LittleEndian.PutUint32(packet[countOffset:], 0xFFFFFFFF)

	_, err := ReadOpusCommentsList(writeOpusFixture(t, packet))
	if err == nil || apperr.CodeOf(err) != apperr.CodeInvalidAudio {
		t.Fatalf("got %v, want %s", err, apperr.CodeInvalidAudio)
	}
}

// TestReadOpusCommentsStillReadsAFullList guards the bound itself: a list in
// which every comment is empty is the tightest one that must still be read.
func TestReadOpusCommentsStillReadsAFullList(t *testing.T) {
	comments := []string{"", "", "TITLE=Song", ""}
	got, err := ReadOpusCommentsList(writeOpusFixture(t, buildOpusTags("vendor", comments)))
	if err != nil {
		t.Fatalf("read comments: %v", err)
	}
	if len(got) != len(comments) || got[2] != "TITLE=Song" {
		t.Fatalf("got %q, want %q", got, comments)
	}
}
