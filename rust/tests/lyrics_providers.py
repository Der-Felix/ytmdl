"""Genius and YouTube Music lyrics against synthetic loopback providers. All texts are invented."""
from concurrent.futures import ThreadPoolExecutor
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import subprocess as sp
import threading
import time
from urllib.parse import parse_qs, urlsplit

from media_flow import free_port, signed_in
from worker_flow import isolated

TOKEN = "synthetic-token"
WORDS = ("<title>Invented</title><div data-lyrics-container=\"true\">[Part 1]<br>Invented paper boats &amp; more"
         "<br><a href=\"/note\">sail over a made-up sea</a><script>no()</script></div>")
PAGES = {
    "/paper-boats": (200, WORDS),
    "/gone-page": (404, WORDS),
    "/moved-page": (302, ""),
    "/large-page": (200, WORDS + " " * (5 << 20)),
    "/wordless": (200, "<title>Invented</title><p>This page has text but no container for any words.</p>"),
    "/challenge": (200, "<title>Just a moment...</title>"),
}


def watch(target, kind="LYRICS"):
    music = {"browseEndpointContextMusicConfig": {"pageType": f"MUSIC_PAGE_TYPE_TRACK_{kind}"}}
    return {"tabRenderer": {"endpoint": {"browseEndpoint": {
        "browseId": target, "browseEndpointContextSupportedConfigs": music}}}}


def shelf(text, footer=None):
    return {"contents": [{"musicDescriptionShelfRenderer": {
        "description": {"runs": text}, "footer": {"runs": footer or []}}}]}


WATCH = {
    "invented-01": (200, {"tabs": [{"tabRenderer": {}}, watch("MPTRother", "RELATED"), watch("MPLYfull")]}),
    "invented-02": (200, {"tabs": [watch("MPTRother", "RELATED"), watch("UCother")]}),
    "invented-03": (200, {"tabs": [watch("MPLYempty")]}),
    "invented-04": (400, {}),
    "invented-05": (500, {}),
    "invented-06": (429, {}),
}
BROWSE = {
    "MPLYfull": shelf([{"text": "Invented words\n"}, {"text": "in two lines"}], [{"text": "Source: Nobody"}]),
    "MPLYempty": shelf([]),
}


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, data):
        data = (data if isinstance(data, str) else json.dumps(data)).encode()
        self.send_response(status)
        if status == 302:
            self.send_header("Location", "/followed")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        try:
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass  # The client stops reading an oversized page.

    def do_GET(self):
        url = urlsplit(self.path)
        query = {k: v[0] for k, v in parse_qs(url.query).items()}
        token = self.headers["Authorization"]
        assert self.headers["User-Agent"].startswith("ytmdl/")
        if url.path == "/api/get":
            self.server.seen.append(("lrclib", query["track_name"]))
            first = query["track_name"] == "First"
            return self.reply(200 if first else 404, {"plainLyrics": "invented first"} if first else {})
        if url.path in ("/search", "/api/search/song"):
            self.server.seen.append((url.path, query["q"]))
            assert token == (f"Bearer {TOKEN}" if url.path == "/search" else None)
            title = query["q"].removeprefix("Invented Band ")
            found = {"Foreign Page": "https://genius.com/foreign-page", "Paper Boats (Live)": "/paper-boats"}.get(
                title, "/" + title.lower().replace(" ", "-"))
            if found.startswith("/"):
                found = f"http://127.0.0.1:{self.server.server_port}{found}"
            song = {"title": title.removesuffix(" (Live)"), "url": found, "primary_artist": {"name": "Invented Band"}}
            hits = [{"type": "article", "result": {"id": 1}}]
            if title != "Absent":
                hits += [{"type": "song", "result": {**song, "title": "Something Else", "url": "/wrong"}},
                         {"type": "song", "result": song}]
            response = {"hits": hits} if url.path == "/search" else {
                "sections": [{"type": "album", "hits": [{"type": "album", "result": {}}]}, {"type": "song", "hits": hits}]}
            return self.reply(200, {"response": response})
        self.server.seen.append(("page", url.path))
        assert token is None, "the token left the API"
        self.reply(*PAGES.get(url.path, (500, "")))

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        action = urlsplit(self.path).path
        if action == "/youtubei/v1/next":
            self.server.seen.append(("next", payload["videoId"]))
            return self.reply(*WATCH[payload["videoId"]])
        assert action == "/youtubei/v1/browse", action
        self.server.seen.append(("browse", payload["browseId"]))
        self.reply(200, BROWSE[payload["browseId"]])


def serve():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
    server.seen = []
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, f"http://127.0.0.1:{server.server_port}"


def rust(name, **env):
    """Runs one ignored test of the binary that main() built."""
    clean = {k: v for k, v in os.environ.items() if not k.startswith(("YTMDL", "MUSICDL", "YTDM", "GENIUS"))}
    sp.run([TESTS, f"auth::lyrics::tests::{name}", "--exact", "--ignored"],
           env={**clean, "YTDM_YTMUSIC_REQUESTS_PER_SECOND": "50", **env}, check=True)


def chain():
    server, base = serve()
    rust("providers", YTMDL_RUST_LRCLIB=base + "/", YTDM_YTMUSIC_BASE_URL=base, GENIUS_ACCESS_TOKEN=TOKEN)
    seen = server.seen
    assert seen, "the module is not part of the build"
    assert seen[0] == ("lrclib", "First") and seen[1][0] == "lrclib"
    count = lambda *what: sum(s[:len(what)] == what for s in seen)
    assert count("next") == 7 and count("next", "invented-06") == 1
    assert count("browse") == 2
    assert not count("/api/search/song")
    assert not count("page", "/followed") and not count("page", "/foreign-page") and not count("page", "/wrong")
    assert count("page", "/paper-boats") == 2 and count("page", "/moved-page") == 3
    assert seen[-1] == ("lrclib", "Paper Boats"), "a refused provider was asked again"


def partly():
    server, base = serve()
    rust("partly_mocked", YTMDL_RUST_LRCLIB="https://lrclib.net/", YTDM_YTMUSIC_BASE_URL=base)
    assert server.seen == [("next", "invented-02")]
    server.seen.clear()
    rust("partly_mocked", YTMDL_RUST_LRCLIB=base + "/")
    assert [s[0] for s in server.seen] == ["lrclib", "/api/search/song"]
    server.seen.clear()
    rust("partly_mocked", YTMDL_RUST_LRCLIB="https://lrclib.net/", YTMDL_RUST_DEEZER=base)
    assert not server.seen


def standalone(root, env):
    """Manual refresh and backfill of the standalone server."""
    server, base = serve()
    port = free_port()
    library = root / "library"
    for folder in (library / "set", root / "staging"):
        folder.mkdir(parents=True)
    config = dict(env, MUSICDL_YTDLP="/usr/bin/false", MUSICDL_LIBRARY=str(library),
                  MUSICDL_STAGING_DIR=str(root / "staging"), YTMDL_RUST_MIGRATE="1",
                  YTMDL_AUTH_DATABASE_URL=f"postgresql://localhost/postgres?host={root}&sslmode=disable",
                  YTMDL_RUST_LISTEN=f"127.0.0.1:{port}", MUSICDL_UPDATE_CHECKS_ENABLED="false",
                  MUSICDL_SUBSCRIPTIONS_ENABLED="false", YTDM_DEEZER_API_BASE_URL=base,
                  YTDM_YTMUSIC_BASE_URL=base, YTDM_YTMUSIC_REQUESTS_PER_SECOND="50",
                  YTDM_SPOTIFY_ENABLED="false", YTMDL_RUST_LRCLIB=base + "/")

    def sql(statement):
        return sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root),
                                "-d", "postgres", "-c", statement], env=env).decode().strip()

    proc = sp.Popen([Path("target/debug/ytmdl-server").resolve(strict=True), "serve"], env=config, cwd=root)
    try:
        for _ in range(300):
            assert proc.poll() is None, "server exited"
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                time.sleep(.05)
        jar = signed_in(sql)
        headers = {"Cookie": "; ".join(f"{k}={v}" for k, v in jar.items()),
                   "X-CSRF-Token": jar["ytmdl_csrf"], "Content-Type": "application/json"}

        def send(method, path, expected, body=None):
            connection = HTTPConnection("127.0.0.1", port, timeout=20)
            connection.request(method, "/api/v1/" + path, body and json.dumps(body), headers)
            response = connection.getresponse()
            data = json.loads(response.read())
            connection.close()
            assert response.status == expected, (path, response.status, data.get("error", {}).get("code"))
            return data.get("data")

        # A SoundCloud id of the right length must not be taken for a video.
        for key, title, provider, source in [
            ("video", "Absent", "youtube", "invented-01"), ("sound", "Paper Boats", "soundcloud", "invented-01"),
            ("broken", "Absent", "ytmusic", "invented-05"), ("batch", "Absent", "ytmusic", "invented-01"),
        ]:
            (library / "set" / f"{key}.opus").write_bytes(b"fixture")
            sql(f"""INSERT INTO tracks(id,title,identity_key,artists_json,created_at,updated_at)
                VALUES ('{key}','{title}','{key}','["Invented Band"]',now(),now());
                INSERT INTO files(id,track_id,path,created_at,updated_at)
                VALUES ('{key}','{key}','set/{key}.opus',now(),now());
                INSERT INTO track_sources(id,track_id,provider,kind,source_id,created_at)
                VALUES ('{key}','{key}','{provider}','media','{source}',now())""")
        state = lambda key: sql(f"SELECT lyrics_state,lyrics_provider,lyrics_checked_at IS NULL FROM tracks WHERE id='{key}'")
        refresh = lambda key, status=200: send("POST", f"library/tracks/{key}/lyrics/refresh", status)

        result = refresh("video")
        assert (result["state"], result["provider"], result["synced"]) == ("available_plain", "ytmusic", False)
        assert (library / "set" / "video.txt").read_text() == "Invented words\nin two lines\n\nSource: Nobody"
        assert "two lines" in sql("SELECT body FROM track_lyrics_search WHERE track_id='video'")
        assert refresh("sound")["state"] == "not_found"
        assert state("sound") == "not_found||f"
        assert not [s for s in server.seen if s[0].startswith("/api/search")], "Genius is off by default"
        refresh("broken", 502)
        assert state("broken") == "unknown||t"
        assert [s[1] for s in server.seen if s[0] == "next"] == ["invented-01", "invented-05"]

        assert send("PUT", "settings", 200, {"lyrics_genius_enabled": True})["lyrics_genius_enabled"]
        sql("UPDATE tracks SET lyrics_checked_at=NULL WHERE id='sound'")
        send("POST", "library/lyrics/backfill", 202)
        for _ in range(200):
            result = send("GET", "library/lyrics/backfill", 200)
            if result["status"] != "running":
                break
            time.sleep(.05)
        counts = {k: result[k] for k in ("status", "candidates", "processed", "written", "plain", "missing")}
        assert counts == dict(status="completed", candidates=3, processed=3, written=2, plain=2, missing=0), result
        assert len(result["warnings"]) == 1
        assert state("sound") == "available_plain|genius|f" and state("batch") == "available_plain|ytmusic|f"
        assert state("broken") == "unknown||t"
        assert (library / "set" / "sound.txt").read_text().startswith("[Part 1]\nInvented paper boats & more")
        assert not [s for s in server.seen if s[0] == "/search"], "no token is configured"
    finally:
        proc.terminate()
        proc.wait(timeout=15)
    assert proc.returncode == 0


if __name__ == "__main__":
    os.chdir(Path(__file__).resolve().parents[1])
    # Built once up front, so the parallel parts only run.
    built = sp.run(["cargo", "test", "--locked", "--bin", "ytmdl-server", "--no-run", "--message-format=json"],
                   check=True, stdout=sp.PIPE).stdout.splitlines()
    TESTS = next(path for path in (json.loads(line).get("executable") for line in built) if path)
    sp.run(["cargo", "build", "--locked", "--bin", "ytmdl-server"], check=True)
    with ThreadPoolExecutor() as pool:
        for part in [pool.submit(chain), pool.submit(partly), pool.submit(isolated, standalone)]:
            part.result()
    print("Genius and YouTube Music lyrics, refusals, mixed mocks, refresh and backfill passed")
