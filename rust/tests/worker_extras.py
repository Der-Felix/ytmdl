"""Cover and lyrics lookup of the worker against a synthetic loopback provider."""
import base64
import json
import os
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
)
LYRICS = {
    "synced": (200, {"id": 1, "plainLyrics": "synthetic", "syncedLyrics": " [00:01.00] synthetic "}),
    "plain": (200, {"id": 2, "plainLyrics": " synthetic ", "syncedLyrics": " "}),
    "instrumental": (200, {"id": 3, "instrumental": True, "plainLyrics": None}),
    "broken": (500, {}),
    "limited": (429, {}),
}
COVERS = {
    "/pixel.png": (200, PNG),
    "/webp": (200, b"RIFF\0\0\0\0WEBPVP8 "),
    "/html": (200, b"<html></html>"),
    "/cut.png": (200, PNG[:45]),
    "/large": (200, PNG + bytes(8 << 20)),
    "/redirect": (302, b""),
}
seen = []


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        music = {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_TRACK_LYRICS"}}
        data = json.dumps({
            "tabRenderer": {"endpoint": {"browseEndpoint": {
                "browseId": "MPLYsynthetic", "browseEndpointContextSupportedConfigs": music}}},
            "musicDescriptionShelfRenderer": {"description": {"runs": [{"text": "synthetic"}]}},
        }).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        url = urlsplit(self.path)
        if url.path == "/api/get":
            query = {k: v[0] for k, v in parse_qs(url.query).items()}
            seen.append(query)
            status, data = LYRICS.get(query["track_name"], (404, {}))
            data = json.dumps(data).encode()
        else:
            seen.append(url.path)
            status, data = COVERS.get(url.path, (404, b""))
        self.send_response(status)
        if status == 302:
            self.send_header("Location", "/followed")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        try:
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass  # The client stops reading an oversized cover.


def main():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Fixture)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = {k: v for k, v in os.environ.items() if not k.startswith(("YTMDL", "MUSICDL", "YTDM", "GENIUS"))}
    env["YTMDL_RUST_LRCLIB"] = f"http://127.0.0.1:{server.server_port}/"
    env["YTDM_YTMUSIC_BASE_URL"] = f"http://127.0.0.1:{server.server_port}"
    subprocess.run(
        ["cargo", "test", "--locked", "--bin", "ytmdl-server", "worker::extras", "--", "--include-ignored", *sys.argv[1:]],
        cwd=Path(__file__).resolve().parents[1], env=env, check=True,
    )
    server.shutdown()
    lookups = [s for s in seen if isinstance(s, dict)]
    covers = [s for s in seen if isinstance(s, str)]
    assert lookups, "the module is not part of the build"
    full = {"artist_name": "Artist", "album_name": "Album", "duration": "181"}
    assert lookups[0] == {"track_name": "synced", **full}
    missing = [s for s in lookups if s["track_name"] == "missing"]
    assert ["album_name" in s for s in missing] == [True, False] * 3
    assert sum(s["track_name"] == "limited" for s in lookups) == 1
    assert not any(s["track_name"] in ("", "off") for s in lookups)
    assert sorted(covers) == sorted([*COVERS, "/absent", "/pixel.png", "/api/search/song"])
    print("worker covers and lyrics passed")


if __name__ == "__main__":
    main()
