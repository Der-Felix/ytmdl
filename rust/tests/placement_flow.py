"""Check library placement in a disposable cluster and against the Go worker.

Needs `mod placement` in main.rs, PostgreSQL 18 tools, Go and FFmpeg. Uses
silent files only. Nothing is downloaded, played or sent to a configured
database.
"""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

rust = Path(__file__).resolve().parent.parent
backend = rust.parent / "backend"


def track(title, n, **extra):
    return dict(
        title=title,
        artists=["Test Artist"],
        album="Example: Album",
        album_artist="Test Artist",
        track_number=n,
        track_total=3,
        disc_number=1,
        disc_total=1,
        duration_ms=20000,
        year=2020,
        source_provider="deezer",
        source_id=f"t{n}",
        source_url=f"https://invalid/t{n}",
        release_id="r1",
        release_type="album",
        cover_url="https://invalid/c",
    ) | extra


def step(t, file="a.flac", ms=20000, media="m1", copy=False, **extra):
    audio = dict(
        codec="flac",
        container="flac",
        bitrate_kbps=12.5,
        sample_rate=48000,
        channels=2,
        duration_ms=ms,
    )
    source = dict(provider="youtube", id=media, url="https://invalid/" + media)
    return dict(track=t, file=file, audio=audio, source=source, copy=copy) | extra


first = track("First / Song", 1, isrc="DE-AAA-20-00001")
hits = first | dict(album="Hits", release_id="r2", release_type="compilation")
steps = [
    step(first),
    # The same recording again replaces its own file, then a new spelling
    # gives it a second one.
    step(first, "b.flac", 21000),
    step(track("First / Song?", 1, isrc="DEAAA2000001"), "a.flac"),
    # A different recording at the same path keeps both files.
    step(
        track("First / Song", 1, duration_ms=40000, source_id="x", artists=["Other"]),
        "c.flac",
        40000,
        "m2",
    ),
    step(track("Third (feat. Guest)", 3, disc_number=2, disc_total=2), media="m3"),
    # No album becomes a single, no release id leaves the release empty.
    step(
        track("Loose", 0, album="", album_artist="", release_id="", release_type=""),
        "b.flac",
        21000,
        "m4",
    ),
    step(
        track("First / Song", 2, release_id="live", release_type="live", album="Live"),
        "b.flac",
        21000,
        "m5",
    ),
    # Filed under a subscribed artist and an explicitly named one.
    step(
        track("Sub", 1, album="S", album_artist="subscribed", release_id="s"),
        media="m6",
    ),
    step(
        track("Named", 1, album="N", album_artist="Alias", release_id="n"),
        media="m7",
        artist_id="named",
    ),
    # Downloading it for a further release leaves the home release alone.
    step(first | dict(album="Reissue", release_id="r4"), media="m8"),
    step(hits, copy=True),
    step(hits, copy=True),
    step(first, copy=True),
    # An identical folder holds the recording without a matching release id.
    step(first | dict(release_id="r1-reissue"), copy=True),
    step(hits | dict(release_id="r3", year=2021, track_number=7), copy=True),
    step(track("Missing", 1, duration_ms=90000), copy=True),
]
expected = ["copied", "held", "held", "held", "copied", "missing"]
seed = """INSERT INTO artists(id,name,sort_key,provider,source_id,created_at,updated_at) VALUES
 ('sub','Subscribed','subscribed','deezer','77',now(),now()),('named','Named','named','deezer','78',now(),now());
INSERT INTO artist_sources(id,artist_id,provider,source_kind,source_id,is_primary,created_at,updated_at) VALUES
 ('s1','sub','deezer','external','77',true,now(),now());
INSERT INTO artist_subscriptions(id,provider,artist_source_id,artist_name,artist_image_url,next_sync_at,created_at,updated_at)
 VALUES('sub','deezer','77','Subscribed','https://invalid/image',now(),now(),now())"""
# Generated ids and timestamps are resolved or left out. Only Rust tags the
# copies here, so their size and checksum differ by design.
dump = """SELECT 'artist',to_jsonb(a)-'{id,created_at,updated_at}'::text[] FROM artists a UNION ALL
SELECT 'artist source',to_jsonb(s)-'{id,artist_id,created_at,updated_at}'::text[]||jsonb_build_object('a',a.name)
 FROM artist_sources s JOIN artists a ON a.id=s.artist_id UNION ALL
SELECT 'release',to_jsonb(r)-'{id,artist_id,created_at,updated_at}'::text[]||jsonb_build_object('a',a.name)
 FROM releases r LEFT JOIN artists a ON a.id=r.artist_id UNION ALL
SELECT 'track',to_jsonb(t)-'{id,artist_id,release_id,created_at,updated_at,lyrics_checked_at}'::text[]
 ||jsonb_build_object('a',a.name,'r',r.source_id) FROM tracks t LEFT JOIN artists a ON a.id=t.artist_id
 LEFT JOIN releases r ON r.id=t.release_id UNION ALL
SELECT 'track source',to_jsonb(s)-'{id,track_id,created_at}'::text[]||jsonb_build_object('t',t.identity_key,'d',t.duration_ms)
 FROM track_sources s JOIN tracks t ON t.id=s.track_id UNION ALL
SELECT 'file',to_jsonb(f)-'{id,track_id,created_at,updated_at}'::text[]||jsonb_build_object('t',t.identity_key,'d',t.duration_ms)
 FROM files f JOIN tracks t ON t.id=f.track_id UNION ALL
SELECT 'placement',to_jsonb(p)-'{id,track_id,release_id,source_file_id,size_bytes,sha256,created_at,updated_at}'::text[]
 ||jsonb_build_object('t',t.identity_key,'r',r.source_id,'f',f.path) FROM track_placements p JOIN tracks t ON t.id=p.track_id
 JOIN releases r ON r.id=p.release_id LEFT JOIN files f ON f.id=p.source_file_id ORDER BY 1,2"""

# Only visible to this one `go test` run. The repository stays untouched.
export = """package jobs
import ("context";"log/slog";"path/filepath"
 "ytdm/backend/internal/downloader";"ytdm/backend/internal/metadata";"ytdm/backend/internal/music"
 "ytdm/backend/internal/provider";"ytdm/backend/internal/storage")
type Oracle struct{ m *Manager }
func NewOracle(c Catalog, f FileStore, p PlacementStore, l *storage.Library) *Oracle {
 m := &Manager{catalog: c, files: f, placements: p, library: l, logger: slog.New(slog.DiscardHandler), toleranceMS: 4000}
 m.writeCoverFile.Store(true)
 return &Oracle{m}
}
func (o *Oracle) Download(ctx context.Context, t music.Track, s provider.MediaSource, i downloader.AudioInfo, path, artist string) error {
 sha, size, err := storage.ComputeChecksum(path)
 if err != nil { return err }
 r := releaseOf(t)
 art := &metadata.Artwork{Data: []byte("\\xff\\xd8\\xffcover"), MIME: "image/jpeg"}
 f, err := o.m.placeSafe(ctx, r, t, &downloader.Result{Path: path, Info: i}, art, s, sha, size)
 if err != nil { return err }
 audio := filepath.Join(o.m.library.Root(), f.Path)
 t = o.m.applyLyrics(t, lyricsOutcome{Checked: true, Lyrics: &music.Lyrics{Provider: "test", PlainText: "text " + s.ID}}, audio, o.m.logger)
 _, err = o.m.persist(ctx, t, r, s, f, artist)
 return err
}
func (o *Oracle) Copy(ctx context.Context, t music.Track) (string, error) {
 e, err := o.m.findExisting(ctx, t)
 if err != nil { return "", err }
 if e == nil { return "missing", nil }
 r := releaseOf(t)
 if needed, err := o.m.needsCopy(ctx, e, r); err != nil { return "", err } else if !needed { return "held", nil }
 from := filepath.Join(o.m.library.Root(), e.file.Path)
 sha, size, err := storage.ComputeChecksum(from)
 if err != nil { return "", err }
 target, err := o.m.library.TrackPath(r, t, filepath.Ext(from))
 if err != nil { return "", err }
 s := provider.MediaSource{Provider: e.file.SourceProvider, ID: e.file.SourceID}
 if _, err = o.m.commitRecording(from, &target, s, sha, size); err != nil { return "", err }
 o.m.copyLyrics(from, target, o.m.logger)
 _, err = o.m.placements.Persist(ctx, music.PlacementEntry{Artist: releaseArtist(r, ""), Release: r, Placement: music.Placement{
  TrackID: e.track.ID, Path: o.m.library.RelPath(target), SizeBytes: size, SHA256: sha, DiscNumber: t.DiscNumber,
  TrackNumber: t.TrackNumber, Title: t.DisplayTitle(), SourceFileID: e.file.ID}})
 return "copied", err
}
"""
oracle = """package jobs_test
import ("context";"encoding/json";"io";"os";"path/filepath";"testing"
 "ytdm/backend/internal/database";"ytdm/backend/internal/database/repository";"ytdm/backend/internal/downloader"
 "ytdm/backend/internal/jobs";"ytdm/backend/internal/music";"ytdm/backend/internal/provider";"ytdm/backend/internal/storage")
func TestPlacementOracle(t *testing.T) {
 root := os.Getenv("YTMDL_PLACEMENT_TEST")
 db, err := database.Open(t.Context(), database.Options{URL: "postgresql://localhost/go_side?sslmode=disable&host=" + root})
 if err != nil { t.Fatal(err) }
 defer db.Close()
 lib, err := storage.NewLibrary(filepath.Join(root, "go_side"))
 if err != nil { t.Fatal(err) }
 o := jobs.NewOracle(repository.NewCatalog(db), repository.NewFiles(db), repository.NewPlacements(db), lib)
 var steps []struct{ Track music.Track; File string; Audio downloader.AudioInfo; Source provider.MediaSource; Copy bool; ArtistID string `json:"artist_id"` }
 raw, err := os.ReadFile(filepath.Join(root, "steps.json"))
 if err != nil { t.Fatal(err) }
 if err = json.Unmarshal(raw, &steps); err != nil { t.Fatal(err) }
 var results []string
 for i, s := range steps {
  if s.Copy {
   r, err := o.Copy(context.Background(), s.Track)
   if err != nil { t.Fatal(i, err) }
   results = append(results, r)
   continue
  }
  staged := filepath.Join(t.TempDir(), "x.flac")
  in, _ := os.Open(filepath.Join(root, s.File)); out, _ := os.Create(staged)
  if _, err = io.Copy(out, in); err != nil { t.Fatal(err) }
  in.Close(); out.Close()
  if err = o.Download(context.Background(), s.Track, s.Source, s.Audio, staged, s.ArtistID); err != nil { t.Fatal(i, err) }
 }
 raw, _ = json.Marshal(results)
 if err = os.WriteFile(filepath.Join(root, "go_side.json"), raw, 0o600); err != nil { t.Fatal(err) }
}
"""


def tree(root):
    """Contents by path. The tagged copies are compared by name only."""
    found = {}
    for path in root.rglob("*"):
        if path.is_file():
            copied = "Hits" in path.parent.name and path.suffix == ".flac"
            found[str(path.relative_to(root))] = None if copied else path.read_bytes()
    return found


def main():
    ffmpeg = os.environ.get("YTMDL_TEST_FFMPEG") or shutil.which("ffmpeg")
    assert ffmpeg, "FFmpeg is required for the silent fixtures"
    bindir = Path(subprocess.check_output(["pg_config", "--bindir"], text=True).strip())
    root = Path(tempfile.mkdtemp(prefix="ytmdl-place-", dir="/tmp"))
    env = os.environ | dict(
        YTMDL_PLACEMENT_TEST=str(root), YTMDL_DB_SOCKET=str(root), YTMDL_DB_NAME="base"
    )
    quiet = dict(stdout=subprocess.DEVNULL)
    sides = ("go_side", "rust_side")

    def run(*args, **kwargs):
        subprocess.run([str(a) for a in args], check=True, env=env, **kwargs)

    def sql(db, text):
        args = ["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root), "-d", db]
        return subprocess.check_output([*args, "-c", text], text=True)

    try:
        for name, seconds in (("a.flac", 20), ("b.flac", 21), ("c.flac", 40), ("o.opus", 20)):
            silence = ["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-t", seconds]
            run(ffmpeg, "-v", "error", *silence, root / name)
        (root / "steps.json").write_text(json.dumps(steps))
        auth = ["--auth-local=trust", "--auth-host=reject", "--no-locale", "-E", "UTF8"]
        run(bindir / "initdb", "-D", root / "db", *auth, **quiet)
        options = f"-c listen_addresses='' -c fsync=off -k {root}"
        run(bindir / "pg_ctl", "-D", root / "db", "-l", root / "log", "-w", "-o", options, "start", **quiet)
        sql("postgres", "CREATE DATABASE base")
        run("cargo", "build", "--locked", cwd=rust)
        target = Path(env.get("CARGO_TARGET_DIR", rust / "target"))
        run(target / "debug/ytmdl-server", "migrate-local", **quiet)
        for side in sides:
            (root / side).mkdir()
            sql("postgres", f"CREATE DATABASE {side} TEMPLATE base")
            sql(side, seed)
        replace = {}
        for name, body in (("zz_export_test.go", export), ("zz_oracle_test.go", oracle)):
            (root / name).write_text(body)
            replace[str(backend / "internal/jobs" / name)] = str(root / name)
        (root / "overlay.json").write_text(json.dumps({"Replace": replace}))
        go = subprocess.Popen(
            ["go", "test", "-count=1", "-overlay", str(root / "overlay.json")]
            + ["-run", "^TestPlacementOracle$", "./internal/jobs"],
            cwd=backend,
            env=env,
        )
        try:
            args = ["--locked", "--bin", "ytmdl-server", "placement::", "--", "--include-ignored"]
            run("cargo", "test", *args, cwd=rust)
        finally:
            status = go.wait()
        assert status == 0, "Go reference failed"
        results = [json.loads((root / f"{s}.json").read_text()) for s in sides]
        assert results == [expected, expected], results
        rows = [sql(s, dump).splitlines() for s in sides]
        for a, b in zip(*rows):
            assert a == b, f"\n{a}\n{b}"
        assert len(rows[0]) == len(rows[1]) > 30
        trees = [tree(root / s) for s in sides]
        assert trees[0].keys() == trees[1].keys(), trees[0].keys() ^ trees[1].keys()
        different = [k for k in trees[0] if trees[0][k] != trees[1][k]]
        assert not different, different
        print(f"placement matches Go: {len(steps)} steps, {len(rows[0])} rows, {len(trees[0])} files")
    finally:
        if (root / "db/postmaster.pid").exists():
            subprocess.run([bindir / "pg_ctl", "-D", root / "db", "-m", "fast", "stop"], **quiet)
        shutil.rmtree(root)


if __name__ == "__main__":
    main()
