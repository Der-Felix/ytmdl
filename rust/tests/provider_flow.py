"""Provider comparisons on loopback only. No media or external lookups."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from urllib.parse import urlsplit, parse_qs
from threading import Thread
import os
import subprocess

actor = dict(
    id=41,
    name=" Example ",
    picture_medium="small",
    picture_xl="https://invalid/image",
    nb_fan=25,
)
other = dict(id=42, name="Other", role="Main")
album = dict(
    id=7,
    title=" Example album ",
    record_type="album",
    nb_tracks=3,
    artist=actor,
    contributors=[actor, other],
    release_date="2022-01-03",
    cover_big="mock",
)
tracks = [
    dict(
        id=11,
        title="First",
        artist=actor,
        duration=15,
        track_position=1,
        disk_number=1,
        isrc="ab-1",
    ),
    dict(
        id=12,
        title="Second",
        artist=other,
        duration=20,
        track_position=2,
        disk_number=1,
    ),
    dict(
        id=13, title="Third", artist=actor, duration=25, track_position=1, disk_number=2
    ),
]


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        target = urlsplit(self.path)
        query = parse_qs(target.query)
        path = target.path
        response = {"error": {"code": 800}}
        if path == "/api/get":
            title = query.get("track_name", [""])[0]
            if query.get("duration") != ["12"] or query.get("artist_name") != [
                "Test & Test"
            ]:
                self.send_error(400)
                return
            if title == "missing" or (title == "retry" and "album_name" in query):
                self.send_error(404)
                return
            if title == "limited":
                self.send_response(429)
                self.send_header("Retry-After", "1")
                self.end_headers()
                return
            if title == "error":
                self.send_error(503)
                return
            response = {
                "timed": dict(
                    syncedLyrics="[00:01.00] Fixture", plainLyrics="secondary"
                ),
                "retry": dict(plainLyrics=" Plain fixture "),
                "instrumental": dict(instrumental=True),
            }[title]
        elif path == "/search/artist" and query.get("q") == ["Test & Test"]:
            response = dict(data=[actor, other])
        elif path == "/search/artist" and query.get("q") == ["Example"]:
            response = dict(data=[other, actor, actor])
        elif path == "/search/artist" and query.get("q") == ["Nobody"]:
            response = dict(data=[])
        elif path == "/artist/940/albums":
            if "index" in query:
                response = dict(
                    data=[dict(genre_id=5), dict(genre_id=3)], next=path + "?index=3"
                )
            else:
                response = dict(
                    data=[dict(genre_id=5), dict(genre_id=9), dict(genre_id=-1)],
                    next=path + "?index=2",
                )
        elif path == "/genre":
            response = dict(
                data=[dict(id=5, name="Genre Five"), dict(id=3, name="Genre Three")]
            )
        elif path == "/genre/9":
            response = dict(id=9, name="Genre Nine")
        elif path == "/repos/Der-Felix/ytmdl/releases/latest":
            response = dict(
                tag_name="v1.2.3+build",
                html_url="https://invalid.test/",
                name="Fixture",
            )
            self.server.update_calls = getattr(self.server, "update_calls", 0) + 1
            if self.server.update_calls == 2:
                response = dict(tag_name="v1.2.4", draft=True)
        elif path == "/repos/Der-Felix/ytmdl/releases":
            response = [
                dict(
                    tag_name="v1.3.0-rc.2",
                    prerelease=True,
                    assets=[
                        dict(name=n)
                        for n in [
                            "release-manifest.json",
                            "SHA256SUMS",
                            "ytmdlctl-linux-amd64",
                            "ytmdlctl-linux-arm64",
                            "ytmdlctl-darwin-amd64",
                            "ytmdlctl-darwin-arm64",
                        ]
                    ],
                ),
                dict(tag_name="v1.3.0"),
            ]
        elif path == "/artist/41":
            response = actor
        elif path == "/artist/41/albums":
            if "index" in query:
                response = dict(
                    data=[
                        album,
                        dict(album, id=9, title="Live at Test"),
                        dict(album, id=10, record_type="single", nb_tracks=4),
                    ]
                )
            else:
                response = dict(
                    data=[album, dict(album, id=8, title="Demo Remix")],
                    next="http://" + self.headers["Host"] + path + "?index=2",
                )
        elif path == "/album/77":
            response = dict(
                album, id=77, cover_big="http://" + self.headers["Host"] + "/test.jpg"
            )
        elif path == "/test.jpg":
            import base64

            raw = base64.b64decode(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
            )
            self.send_response(200)
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)
            return
        elif path == "/album/7":
            response = album
        elif path == "/album/7/tracks":
            response = dict(data=tracks)
        elif path == "/artist/46/albums":
            response = dict(data=[album], next="http://127.0.0.1:1/other")
        elif path == "/artist/45":
            response = dict(actor, id=45)
            if not getattr(self.server, "retried", False):
                self.server.retried = True
                response = {"error": {"code": 4}}
        raw = json.dumps(response).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)


def start():
    server = ThreadingHTTPServer(("127.0.0.1", int(os.environ["MOCK_PORT"])), Provider)
    Thread(target=server.serve_forever, daemon=True).start()
    return server


def check(port, go, reader, admin):
    def request(server, path, status=200):
        path += ("&" if "?" in path else "?") + "provider=deezer"
        result = reader.send(server, path, status)
        return result, reader.meta if status == 200 else None

    routes = [
        "search/artists?q=Test+%26+Test",
        "artists/41",
        "artists/41/discography",
        "artists/41/discography?live=1&remixes=true",
        "artists/41/discography?albums=false",
        "releases/7",
        "artists/bad",
        "search/artists",
        "artists/41/discography?live=unknown",
        "artists/44",
        "releases/44",
    ]
    paths = [
        item + ("&" if "?" in item else "?") + "provider=deezer" for item in routes
    ]
    run = subprocess.run(
        ["./catalogue", "-test.run=^TestCatalogueReplay$", "-test.v"],
        env=dict(os.environ, YTMDL_CATALOGUE_FIXTURE_PORT=os.environ["MOCK_PORT"]),
        input=json.dumps(paths),
        text=True,
        capture_output=True,
        timeout=12,
        check=True,
    )
    reference = json.loads(
        next(
            line.split("catalogue=", 1)[1]
            for line in run.stdout.splitlines()
            if "catalogue=" in line
        )
    )
    for index, (route, path) in enumerate(zip(routes, paths)):
        status, envelope = reference[path]
        assert status == (200 if index < 6 else 400 if index < 9 else 404)
        if port == go:
            continue
        expected = (
            (envelope["data"], envelope.get("meta"))
            if status == 200
            else (envelope["error"]["code"], None)
        )
        assert expected == request(port, route, status), route
    if port != go:
        assert request(port, "artists/45")[0]["id"] == "45"
        request(port, "artists/46/discography", 502)
        route = "subscriptions/match"
        body = dict(
            provider="deezer",
            names=["Example", "The Éxample", "Nobody", "Test & Test", "missing"],
        )
        reader.send(port, route, 403, "POST", body)
        admin.send(port, route, 403, "POST", body, csrf=False)
        admin.send(port, route, 400, "POST", dict(body, names=["Example"] * 51))
        admin.send(port, route, 404, "POST", dict(body, provider="unknown"))
        result = admin.send(port, route, 200, "POST", body)
        assert result["duplicates"] == 1
        assert [x["status"] for x in result["matches"]] == [
            "matched",
            "not_found",
            "ambiguous",
            "failed",
        ]
        assert [x["source_id"] for x in result["matches"][0]["candidates"]] == [
            "41",
            "42",
        ]
        payload = dict(
            format="ytmdl-subscriptions",
            version=1,
            subscriptions=[
                dict(provider="deezer", artist_source_id="41", enabled=False)
            ],
        )
        admin.send(port, "subscriptions/import/apply", 200, "POST", payload)
        match = admin.send(port, route, 200, "POST", dict(body, names=["Example"]))[
            "matches"
        ][0]
        assert match["status"] == "subscribed"
        admin.send(
            port,
            "subscriptions/" + match["candidates"][0]["subscription_id"],
            204,
            "DELETE",
        )
    print("loopback artist, search, releases and paged metadata passed")
