"""Covers and release completion for Spotify, YouTube Music and Deezer without Go.

Usage: python3 tests/cover_providers.py [server binary]
Uses the loopback catalogues of providers_flow.py and a disposable PostgreSQL.
Audio is silent and never played. A trigger cancels every job on insert.
"""

import base64
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import sys
import tempfile
from threading import Thread
import time
from urllib.parse import urlsplit

import providers_flow as fixture
from subscriptions_providers import Go, running

PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
)
ONE = dict(id=41, name="One")
SPOTIFY, DEEZER = "T1232400001", "XD1232400001"


def prepare(server, foreign):
    """Adds images to the shared catalogue fixture."""
    base = f"http://127.0.0.1:{server.server_port}/art/"
    original = fixture.Providers.do_GET

    def get(self):
        path = urlsplit(self.path).path
        if path.startswith("/album/77"):
            self.server.calls.append(path)
            album = dict(id=77, title="Deezer Album", artist=ONE, cover_xl=base + "dz")
            song = dict(id=771, title="Third", artist=ONE, duration=3, isrc=DEEZER)
            return self.reply(
                dict(data=[song]) if path.endswith("/tracks") else album
            )
        if not path.startswith("/art/"):
            return original(self)
        self.server.calls.append(path)
        status = 302 if path == "/art/redirect" else 200
        self.send_response(status)
        if status == 302:
            self.send_header("Location", "/art/followed")
        data = b"<html></html>" if path == "/art/html" else PNG
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    fixture.Providers.do_GET = get

    def album(key, url, returned=None):
        images = [dict(url=url, width=640)] if url else []
        tracks = [
            fixture.spotify_track(SPOTIFY, "First", 1),
            fixture.spotify_track("T1232400002", "Missing", 2),
        ]
        entry = fixture.spotify_album(returned or key, "Spotify Album", images=images)
        fixture.ALBUMS[key] = (entry, tracks)

    album("Good1", base + "sp")
    album("Redirect1", base + "redirect")
    album("Html1", base + "html")
    album("Foreign1", f"http://127.0.0.1:{foreign}/art/sp")
    album("Blank1", "")
    album("Swap1", base + "sp", "Other1")
    page = fixture.PAGES["MPREa", None]["header"]["musicResponsiveHeaderRenderer"]
    page["thumbnail"] = fixture.picture(base + "yt")


def release(key, provider, source, title):
    return (
        "INSERT INTO releases(id,title,album_artist,provider,source_id,created_at,updated_at)"
        f" VALUES ('{key}','{title}','Artist','{provider}','{source}',now(),now());"
    )


def check_completion(client, sql, library):
    (library / "home").mkdir()
    for name in ("first", "second", "third"):
        (library / f"home/{name}.flac").write_bytes(b"fixture")
    sql(
        release("home", "", "", "Home")
        + release("c-sp", "spotify", "Good1", "S")
        + release("c-yt", "ytmusic", "MPREa", "Y")
        + release("c-dz", "deezer", "77", "D")
        + release("c-swap", "spotify", "Swap1", "W")
        + release("c-none", "soundcloud", "1", "N")
        + f"""
        INSERT INTO tracks(id,title,release_id,artists_json,isrc,identity_key,duration_ms,created_at,updated_at) VALUES
         ('c-1','First','home','["One"]','X{SPOTIFY}','c-1',1500,now(),now()),
         ('c-2','Opening','home','["One"]','','one'||chr(31)||'opening'||chr(31),65000,now(),now()),
         ('c-3','Third','home','["One"]','{DEEZER}','c-3',3000,now(),now());
        INSERT INTO files(id,track_id,path,size_bytes,duration_ms,created_at,updated_at) VALUES
         ('c-1','c-1','home/first.flac',7,1500,now(),now()),
         ('c-2','c-2','home/second.flac',7,65000,now(),now()),
         ('c-3','c-3','home/third.flac',7,3000,now(),now());
        CREATE FUNCTION cancel_copies() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN UPDATE jobs SET status='cancelled' WHERE id=NEW.id; RETURN NEW; END $$;
        CREATE TRIGGER cancel_copies AFTER INSERT ON jobs FOR EACH ROW EXECUTE FUNCTION cancel_copies();"""
    )
    result = scan(client)
    assert result["failed_by_code"] == dict(
        PROVIDER_NOT_FOUND=1, PROVIDER_UNAVAILABLE=1
    ), result
    fields = "releases_examined releases_incomplete releases_without_source copies bytes unknown_tracks"
    assert [result[k] for k in fields.split()] == [3, 3, 1, 3, 21, 2], result
    status, body = client.send("library/complete-releases/apply", "POST")
    assert (status, body["data"]) == (
        200,
        dict(queued_jobs=3, already_queued=0, failed_jobs=0, copies=3, bytes=21),
    ), body
    jobs = sql(
        "SELECT string_agg(metadata_provider||':'||target_id||':'||status,',' ORDER BY metadata_provider)"
        " FROM jobs WHERE type='release' AND options_json->>'copies_only'='true'"
    )
    assert (
        jobs == "deezer:77:cancelled,spotify:Good1:cancelled,ytmusic:MPREa:cancelled"
    ), jobs
    sql("DELETE FROM files; DELETE FROM tracks; DELETE FROM releases")
    print("standalone completion for Spotify, YouTube Music and Deezer passed")


def scan(client):
    status, body = client.send("library/complete-releases/scan", "POST")
    assert status == 202, body
    for _ in range(200):
        data = client.send("library/complete-releases")[1]["data"]
        if data["state"] != "scanning":
            break
        time.sleep(0.05)
    assert data["state"] == "scanned", data
    return data["result"]


def packets(path):
    command = ["ffmpeg", "-v", "error", "-i", path, "-map", "0:a", "-c", "copy"]
    return subprocess.check_output([*command, "-f", "md5", "-"])


def check_covers(client, server, sql, library):
    good = [
        ("sp", "spotify", "Good1"),
        ("yt", "ytmusic", "MPREa"),
        ("dz", "deezer", "77"),
    ]
    bad = [
        ("redirect", "spotify", "Redirect1", "IMAGE_INVALID"),
        ("html", "spotify", "Html1", "IMAGE_INVALID"),
        ("foreign", "spotify", "Foreign1", "IMAGE_INVALID"),
        ("blank", "spotify", "Blank1", "PROVIDER_FAILED"),
        ("swap", "spotify", "Swap1", "PROVIDER_FAILED"),
        ("gone", "ytmusic", "MPREnone", "PROVIDER_FAILED"),
        ("nosource", "spotify", "", "PROVIDER_FAILED"),
        ("none", "soundcloud", "1", "PROVIDER_FAILED"),
    ]
    sql("".join(release(k, p, s, k) for k, p, s, *_ in good + bad))
    files = []
    for key, *_ in good:
        file = library / f"{key}.flac"
        source = ["-f", "lavfi", "-i", "anullsrc=r=44100:cl=mono", "-t", "1"]
        subprocess.run(["ffmpeg", "-v", "error", *source, file], check=True)
        files.append(file)
        sql(
            f"""INSERT INTO tracks(id,title,release_id,identity_key,created_at,updated_at)
             VALUES ('{key}','Silent','{key}','{key}',now(),now());
            INSERT INTO files(id,track_id,path,created_at,updated_at)
             VALUES ('{key}','{key}','{key}.flac',now(),now())"""
        )
    before = [packets(f) for f in files]
    everything = dict(release_ids=[r[0] for r in good + bad])

    status, body = client.send("library/artwork/preview", "POST", everything)
    assert status == 200, body
    found = {p["release_id"]: p for p in body["data"]}
    for key, provider, source in good:
        item = found[key]
        assert item["status"] == "NEEDS_REFRESH", item
        assert (item["provider"], item["source_id"]) == (provider, source)
        assert item["new_cover_url"].endswith("/art/" + key), item
        assert item["cover_path"] == f"Artist/{key}/cover.jpg", item
        assert item["audio_files"] == [f"{key}.flac"], item
    for key, _, _, outcome in bad:
        if outcome == "PROVIDER_FAILED":
            assert found[key]["status"] == outcome, found[key]
            assert "new_cover_url" not in found[key]
    assert not any(c.startswith("/art/") for c in server.calls), "preview loads no image"
    assert not (library / "Artist").exists()

    # An existing custom cover is never replaced.
    custom = library / "Artist/sp/cover.jpg"
    custom.parent.mkdir(parents=True)
    custom.write_bytes(b"custom")
    status, body = client.send("library/releases/sp/artwork/refresh", "POST")
    assert (status, body["data"]["status"]) == (200, "FAILED"), body
    assert custom.read_bytes() == b"custom"
    custom.unlink()

    status, body = client.send("library/artwork/refresh", "POST", everything)
    assert status == 200, body
    outcome = {r["release_id"]: r["status"] for r in body["data"]}
    assert outcome == {
        **{r[0]: "APPLIED" for r in good},
        **{r[0]: r[3] for r in bad},
    }, outcome
    assert "/art/redirect" in server.calls and "/art/followed" not in server.calls
    for key, *_ in good:
        cover = library / f"Artist/{key}/cover.jpg"
        assert cover.read_bytes().startswith(b"\xff\xd8\xff")
        stored = sql(
            f"SELECT r.cover_url=t.cover_url AND r.cover_url LIKE '%/art/{key}'"
            f" FROM releases r JOIN tracks t ON t.release_id=r.id WHERE r.id='{key}'"
        )
        assert stored == "t", key
        status, body = client.send(f"library/releases/{key}/artwork/refresh", "POST")
        assert body["data"]["status"] == "ALREADY_CORRECT", body
    assert [packets(f) for f in files] == before
    for key, *_ in bad:
        assert not (library / f"Artist/{key}").exists()
    assert client.send("library/releases/missing/artwork/preview", "POST")[0] == 404
    print("standalone covers for Spotify, YouTube Music and Deezer passed")


def check_paired(client, go, server, sql):
    server.calls.clear()
    mixed = dict(release_ids=["dz", "sp"])
    for path, body in [
        ("library/releases/sp/artwork/preview", None),
        ("library/releases/yt/artwork/refresh", None),
        ("library/artwork/refresh", mixed),
    ]:
        status, reply = client.send(path, "POST", body)
        assert status == 202 and reply["data"]["id"] == "from-go", (status, reply)
        assert go.calls.pop() == "/api/v1/" + path
        assert go.bodies.pop() == (json.dumps(body).encode() if body else b"")
    status, body = client.send("library/releases/dz/artwork/preview", "POST")
    assert body["data"]["status"] == "ALREADY_CORRECT" and not go.calls, body
    sql("DELETE FROM releases WHERE id NOT IN ('sp','yt','dz')")
    result = scan(client)
    assert result["releases_examined"] == 1, result
    assert result["failed_by_code"] == dict(PROVIDER_NOT_FOUND=2), result
    assert not any(c.startswith(("/v1/", "/youtubei/")) for c in server.calls)
    print("paired mode still hands other catalogues to Go")


class Paired(Go):
    def do_POST(self):
        size = int(self.headers.get("Content-Length") or 0)
        self.server.bodies.append(self.rfile.read(size))
        super().do_POST()


def main(binary):
    binary = str(Path(binary).resolve())
    bindir = subprocess.check_output(["pg_config", "--bindir"], text=True).strip()
    assert shutil.which("ffmpeg"), "ffmpeg creates the silent files"
    server = fixture.start()
    go = ThreadingHTTPServer(("127.0.0.1", 0), Paired)
    go.calls, go.bodies = [], []
    Thread(target=go.serve_forever, daemon=True).start()
    # A server on another origin proves that its image is never requested.
    foreign = fixture.start()
    prepare(server, foreign.server_port)
    with tempfile.TemporaryDirectory(prefix="ytmdl-art-", dir="/tmp") as folder:
        root = Path(folder).resolve()
        library = root / "library"
        quiet = dict(check=True, stdout=subprocess.DEVNULL)
        initdb = [bindir + "/initdb", "-D", root / "db", "--auth-local=trust"]
        subprocess.run([*initdb, "--no-locale", "-E", "UTF8"], **quiet)
        control = [bindir + "/pg_ctl", "-D", root / "db", "-w"]
        options = f"-c listen_addresses='' -k {root}"
        subprocess.run([*control, "-l", root / "log", "-o", options, "start"], **quiet)

        def sql(text):
            command = [bindir + "/psql", "-XqAt", "-v", "ON_ERROR_STOP=1"]
            return subprocess.check_output(
                [*command, "-h", root, "-d", "postgres", "-c", text], text=True
            ).strip()

        try:
            token = secrets.token_hex(20)
            (root / "setup").touch(mode=0o600)
            (root / "setup").write_text(token)
            for path in (library, root / "staging"):
                path.mkdir(mode=0o700)
            database = f"postgresql://localhost/postgres?host={root}&sslmode=disable"
            env = dict(
                fixture.environment(server),
                PATH=os.environ["PATH"],
                HOME=str(root),
                YTMDL_DB_SOCKET=str(root),
                YTMDL_DB_NAME="postgres",
                YTMDL_PROBE_DATABASE_URL=database,
                YTMDL_AUTH_DATABASE_URL=database,
                YTMDL_SETUP_TOKEN_FILE=str(root / "setup"),
                YTMDL_LIBRARY_ROOT=str(library),
                YTMDL_STAGING_ROOT=str(root / "staging"),
                YTMDL_RUST_JOB_CONTROLS="1",
                YTMDL_RUST_COMPLETION="1",
                YTMDL_RUST_COVER="1",
            )
            subprocess.run([binary, "migrate-local"], env=env, **quiet)
            jar = {}
            # The worker requires an executable, but these fixtures must never download media.
            alone = dict(env, YTMDL_RUST_STANDALONE="1", YTMDL_RUST_WORKER="1", MUSICDL_YTDLP="/usr/bin/false")
            with running(binary, alone, jar) as client:
                account = dict(username="tester", password=secrets.token_urlsafe(24))
                status, body = client.send(
                    "auth/setup", "POST", dict(account, setup_token=token)
                )
                assert status == 201, body
                check_completion(client, sql, library)
                check_covers(client, server, sql, library)
            upstream = f"127.0.0.1:{go.server_port}"
            paired = dict(
                env, YTMDL_GO_UPSTREAM=upstream, YTMDL_SCHEDULER_UPSTREAM=upstream
            )
            with running(binary, paired, jar) as client:
                check_paired(client, go, server, sql)
            assert not foreign.calls, "an image came from a foreign origin"
        finally:
            subprocess.run([*control, "-m", "fast", "stop"], **quiet)


if __name__ == "__main__":
    here = Path(__file__).resolve().parent.parent
    main(sys.argv[1] if sys.argv[1:] else str(here / "target/debug/ytmdl-server"))
