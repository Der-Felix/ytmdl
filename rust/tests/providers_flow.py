"""Catalogue providers against loopback fixtures and a disposable PostgreSQL.

Usage: python3 tests/providers_flow.py [server binary]
No Go server, media, real credentials or external lookups are involved.
"""

from base64 import b64encode
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
from threading import Thread
import time
from urllib.parse import parse_qs, urlsplit

CLIENT, SECRET = "fixture-client", "fixture-secret"


def spotify_artist(key, name, **more):
    url = "https://open.spotify.com/artist/" + key
    return dict(id=key, name=name, external_urls=dict(spotify=url), **more)


ONE = spotify_artist(
    "One1",
    "One",
    genres=["fixture"],
    popularity=12,
    images=[dict(url="small", width=64), dict(url="large", width=640)],
)
TWO = spotify_artist("Two2", "Two")


def spotify_album(key, name, kind="album", total=3, **more):
    values = dict(
        id=key,
        name=name,
        album_type=kind,
        release_date="2021-04-05",
        total_tracks=total,
        images=[dict(url="cover", width=640)],
        artists=[ONE],
        external_urls=dict(spotify="https://open.spotify.com/album/" + key),
    )
    return dict(values, **more)


CATALOGUE = [spotify_album(f"Filler{i}", f"Filler {i}") for i in range(48)] + [
    spotify_album("Live1", "Example (Live)"),
    spotify_album("Remix1", "Example Remixes", "single", 1),
    # The second page repeats an entry and continues with the other types.
    spotify_album("Live1", "Example (Live)"),
    spotify_album("Ep1", "Example", "single", 4),
    spotify_album("Ep2", "Short EP"),
    spotify_album("Single1", "Example", "single", 1, release_date="bad"),
    spotify_album("Best1", "Best of (Live)", "compilation"),
]


def spotify_track(key, name, number, disc=1, artists=(ONE,), **more):
    return dict(
        id=key,
        name=name,
        track_number=number,
        disc_number=disc,
        duration_ms=1500,
        artists=artists,
        external_urls=dict(spotify="https://open.spotify.com/track/" + key),
        **more,
    )


ALBUMS = {
    "Album1": (
        spotify_album("Album1", "Example", artists=[ONE, TWO]),
        [
            spotify_track("T1", "First", 1, artists=[ONE, TWO]),
            spotify_track("Local", "Own file", 2, is_local=True),
            spotify_track("T2", "Second", 2, artists=[]),
            spotify_track("T3", "Third", 1, disc=2, artists=[TWO]),
        ],
    ),
    "Mixed1": (
        spotify_album("Mixed1", "Collection", "compilation"),
        [
            spotify_track("M1", "First", 1),
            spotify_track("M2", "Second", 2, artists=[TWO]),
        ],
    ),
}


def link(key, **more):
    return dict(browseEndpoint=dict(browseId=key, **more))


def run(text, key=None):
    return dict(text=text, **(dict(navigationEndpoint=link(key)) if key else {}))


def runs(*items):
    return dict(runs=[run(i) if isinstance(i, str) else run(*i) for i in items])


def picture(url, width=100):
    return dict(x=dict(thumbnails=[dict(url=url, width=width)]))


def columns(*texts):
    name = "musicResponsiveListItemFlexColumnRenderer"
    return [{name: dict(text=text)} for text in texts]


def row(*texts, **more):
    return dict(
        musicResponsiveListItemRenderer=dict(flexColumns=columns(*texts), **more)
    )


def card(key, title, subtitle):
    # The menu sorts before the item's own link and names the artist.
    return dict(
        musicTwoRowItemRenderer=dict(
            menu=dict(navigationEndpoint=link("UCone")),
            navigationEndpoint=link(key),
            title=runs(title),
            subtitle=subtitle,
            thumbnailRenderer=picture("cover"),
        )
    )


def shelf(params, *cards):
    title = dict(
        title=dict(
            runs=[dict(run("Albums"), navigationEndpoint=link("UCone", params=params))]
        )
    )
    return dict(
        header=dict(musicCarouselShelfBasicHeaderRenderer=title), contents=cards
    )


def song(key, title, length, number=None, artist=None):
    more = dict(index=runs(str(number))) if number else {}
    fixed = dict(musicResponsiveListItemFixedColumnRenderer=dict(text=runs(length)))
    return row(
        runs(title),
        runs(artist) if artist else {},
        playlistItemData=dict(videoId=key),
        fixedColumns=[fixed],
        **more,
    )


def album_page(title, subtitle, strapline, second, *songs):
    header = dict(
        title=runs(title),
        subtitle=runs(subtitle),
        straplineTextOne=strapline,
        straplineThumbnail=picture("avatar", 900),
        secondSubtitle=runs(second),
        thumbnail=picture("cover"),
    )
    return dict(header=dict(musicResponsiveHeaderRenderer=header), contents=list(songs))


PAGES = {
    ("UCone", None): dict(
        header=dict(
            musicImmersiveHeaderRenderer=dict(
                title=runs("One"), thumbnail=picture("avatar")
            )
        ),
        contents=[
            shelf("more", card("MPREa", "First", runs("Album", " • ", "2001"))),
            shelf("broken", card("MPREb", "Second (Remixes)", runs("Single • 2002"))),
        ],
    ),
    ("UCone", "more"): dict(
        contents=[
            row(runs("First"), runs("Album • 2001"), navigationEndpoint=link("MPREa")),
            row(
                runs("Third"),
                runs("EP", " • ", ("One", "UCone"), " & ", ("Two", "UCtwo"), " • 2003"),
                navigationEndpoint=link("OLAKc"),
            ),
        ]
    ),
    ("MPREa", None): album_page(
        "First",
        "Album • 2001",
        runs(("One", "UCone"), " & ", ("Two", "UCtwo")),
        "3 songs • 10 minutes",
        song("v1", "Opening", "1:05", 1, ("One", "UCone")),
        song("v1", "Opening", "1:05", 1),
        song("v2", "Closing", "1:00:02"),
    ),
    ("MPRElive", None): album_page(
        "Stadium",
        "Album • 2004",
        runs(("One", "UCone")),
        "",
        *[song(f"l{i}", f"Song {i} (Live)", "2:00") for i in range(3)],
        song("l3", "Intro", "0:10"),
    ),
    ("MPREempty", None): album_page("Empty", "Album", {}, ""),
}


class Providers(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, value, status=200, **headers):
        raw = json.dumps(value).encode()
        self.send_response(status)
        for name, text in headers.items():
            self.send_header(name.replace("_", "-"), text)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_POST(self):
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        target = urlsplit(self.path)
        self.server.calls.append(target.path)
        if target.path == "/token":
            expected = b64encode(f"{CLIENT}:{SECRET}".encode()).decode()
            assert self.headers["Authorization"] == "Basic " + expected
            assert raw == b"grant_type=client_credentials"
            self.server.issued += 1
            token = f"token-{self.server.issued}"
            return self.reply(dict(access_token=token, expires_in=3600))
        body = json.loads(raw)
        assert body["context"]["client"]["clientName"] == "WEB_REMIX"
        assert "Authorization" not in self.headers and "Cookie" not in self.headers
        if target.path == "/youtubei/v1/search":
            if body["query"] == "outage":
                return self.reply({}, 503)
            return self.reply(
                [
                    row(
                        runs("One"), navigationEndpoint=link("UCone"), t=picture("face")
                    ),
                    row(runs("One"), navigationEndpoint=link("UCone")),
                    row(runs("A song"), navigationEndpoint=link("MPREa")),
                ]
            )
        assert target.path == "/youtubei/v1/browse"
        if body.get("params") == "broken":
            return self.reply({}, 503)
        page = PAGES.get((body["browseId"], body.get("params")))
        self.reply(page or {}, 200 if page else 400)

    def do_GET(self):
        target = urlsplit(self.path)
        query = {k: v[0] for k, v in parse_qs(target.query).items()}
        path = target.path
        self.server.calls.append(path)
        if not path.startswith("/v1/"):
            return self.deezer(path, query)
        # The first token is rejected once, so the client has to renew it.
        token = self.headers["Authorization"].removeprefix("Bearer ")
        if token == "token-1" or token != f"token-{self.server.issued}":
            return self.reply({}, 401)
        parts = path.split("/")[2:]
        assert parts[0] == "artists" and len(parts) == 2 or query["market"] == "DE"
        if parts == ["search"]:
            assert query["type"] == "artist" and query["limit"] == "20"
            if query["q"] == "limited":
                return self.reply({}, 429)
            if query["q"] == "outage":
                return self.reply(dict(error=dict(message="do not leak")), 503)
            return self.reply(dict(artists=dict(items=[ONE, dict(name="no id"), TWO])))
        if parts == ["artists", "Busy1"]:
            return self.reply({}, 429, Retry_After="7")
        if parts == ["artists", "One1"]:
            return self.reply(ONE)
        if parts == ["artists", "One1", "albums"]:
            return self.page(CATALOGUE, query)
        if parts == ["tracks"]:
            found = [
                dict(id=k, external_ids=dict(isrc=" X" + k))
                for k in query["ids"].split(",")
            ]
            return self.reply(dict(tracks=[None, *found]))
        if parts[0] == "albums" and parts[1] in ALBUMS:
            album, tracks = ALBUMS[parts[1]]
            return self.reply(album) if len(parts) == 2 else self.page(tracks, query)
        self.reply({}, 404)

    def page(self, rows, query):
        start = int(query["offset"])
        assert query["limit"] == "50"
        more = start + 50 < len(rows)
        self.reply(dict(items=rows[start : start + 50], next="more" if more else None))

    def deezer(self, path, query):
        actor = dict(id=41, name="Deezer One", link="link")
        if query.get("q") == "outage":
            return self.reply({}, 503)
        if path == "/genre" and self.server.deezer_down:
            return self.reply(dict(error=dict(code=4)))
        found = {
            "/genre": dict(data=[]),
            "/artist/41": actor,
            "/artist/41/albums": dict(
                data=[dict(id=7, title="Example", record_type="album", artist=actor)]
            ),
            "/search/artist": dict(data=[actor] if query.get("q") != "nobody" else []),
        }.get(path, dict(error=dict(code=800)))
        self.reply(found)


def start():
    server = ThreadingHTTPServer(("127.0.0.1", 0), Providers)
    server.calls, server.issued, server.deezer_down = [], 0, False
    Thread(target=server.serve_forever, daemon=True).start()
    return server


def environment(server):
    base = f"http://127.0.0.1:{server.server_port}"
    return dict(
        YTMDL_RUST_PROVIDERS="1",
        YTMDL_RUST_DEEZER=base,
        YTDM_SPOTIFY_API_BASE_URL=base + "/v1",
        YTDM_SPOTIFY_AUTH_URL=base + "/token",
        YTDM_SPOTIFY_CLIENT_ID=CLIENT,
        YTDM_SPOTIFY_CLIENT_SECRET=SECRET,
        YTDM_YTMUSIC_BASE_URL=base,
        YTDM_YTMUSIC_REQUESTS_PER_SECOND="200",
    )


def check(get, server):
    """get(path) returns status, headers and the decoded body."""

    def ok(path):
        status, _, body = get(path)
        assert status == 200, (path, status, body)
        if isinstance(body["data"], list):
            assert body["meta"] == dict(count=len(body["data"]), total=0)
        return body["data"]

    def fails(path, status, code):
        got, headers, body = get(path)
        assert (got, body["error"]["code"]) == (status, code), (path, got, body)
        for private in ("leak", SECRET, "token-", "127.0.0.1"):
            assert private not in json.dumps(body)
        return headers

    def names(path):
        return [(a["provider"], a["name"]) for a in ok(path)]

    # Provider list: kinds, defaults and availability.
    listed = ok("providers")
    assert [(p["kind"], p["name"], p["default"]) for p in listed] == [
        ("media", "soundcloud", False),
        ("media", "youtube", False),
        ("media", "ytmusic", True),
        ("metadata", "deezer", True),
        ("metadata", "spotify", False),
        ("metadata", "ytmusic", False),
    ]
    assert all(p["available"] and "detail" not in p for p in listed)
    server.deezer_down = True
    down = [p for p in ok("providers") if not p["available"]]
    assert [p["name"] for p in down] == ["deezer"] and down[0]["detail"]
    server.deezer_down = False

    # Search: default provider, explicit provider and fallback on outages only.
    assert names("search/artists?q=x") == [("deezer", "Deezer One")]
    assert names("search/artists?q=x&provider=unknown") == [("deezer", "Deezer One")]
    assert names("search/artists?q=nobody") == []
    assert names("search/artists?q=x&provider=spotify") == [
        ("spotify", "One"),
        ("spotify", "Two"),
    ]
    assert server.issued == 2, "one renewal after the rejected token"
    assert names("search/artists?q=limited&provider=spotify") == [
        ("deezer", "Deezer One")
    ]
    server.calls.clear()
    fails("search/artists?q=outage", 502, "PROVIDER_UNAVAILABLE")
    order = [c for c in server.calls if "search" in c]
    assert order == ["/search/artist"] * 4 + ["/v1/search", "/youtubei/v1/search"]
    fails("search/artists", 400, "INVALID_REQUEST")
    assert ok("search/artists?q=x&provider=ytmusic") == [
        dict(
            id="UCone",
            source_id="UCone",
            name="One",
            provider="ytmusic",
            source_url="https://music.youtube.com/channel/UCone",
            image_url="face",
        )
    ]

    # The default provider serves ids without a provider name.
    assert ok("artists/41")["name"] == "Deezer One"
    assert [r["id"] for r in ok("artists/41/discography")] == ["7"]

    assert ok("artists/One1?provider=spotify") == dict(
        id="One1",
        source_id="One1",
        name="One",
        provider="spotify",
        source_url="https://open.spotify.com/artist/One1",
        image_url="large",
        genres=["fixture"],
        popularity=12,
    )
    route = "artists/One1/discography?provider=spotify"
    found = ok(route)
    assert len(found) == 51 and [(r["id"], r["release_type"]) for r in found[-3:]] == [
        ("Ep1", "ep"),
        ("Ep2", "ep"),
        ("Single1", "single"),
    ]
    assert found[-1]["year"] == 0 and found[0]["year"] == 2021
    picked = ok(route + "&live=1&remixes=true&compilations=T")
    assert [r["id"] for r in picked] == ["Live1", "Remix1", "Best1"]
    assert len(ok(route + "&albums=false")) == 54
    fails(route + "&live=maybe", 400, "INVALID_REQUEST")

    album = ok("releases/Album1?provider=spotify")
    assert album["release"] == dict(
        id="Album1",
        source_id="Album1",
        source_url="https://open.spotify.com/album/Album1",
        title="Example",
        artists=["One", "Two"],
        artist_ids=["One1", "Two2"],
        album_artist="One",
        release_type="album",
        release_date="2021-04-05",
        year=2021,
        track_count=3,
        cover_url="cover",
        provider="spotify",
    )
    assert [
        [t[k] for k in ("id", "artists", "isrc", "track_total", "disc_total")]
        for t in album["tracks"]
    ] == [
        ["T1", ["One", "Two"], "XT1", 2, 2],
        ["T2", ["One", "Two"], "XT2", 2, 2],
        ["T3", ["Two"], "XT3", 1, 2],
    ]
    mixed = ok("releases/Mixed1?provider=spotify")
    assert mixed["release"]["compilation"] and all(
        t["album_artist"] == "Various Artists" and t["compilation"]
        for t in mixed["tracks"]
    )

    assert ok("artists/UCone?provider=ytmusic")["image_url"] == "avatar"
    found = ok("artists/UCone/discography?provider=ytmusic&albums=0")
    assert [(r["id"], r["release_type"], r["year"], r["artists"]) for r in found] == [
        ("MPREa", "album", 2001, ["One"]),
        ("MPREb", "remix", 2002, ["One"]),
        ("OLAKc", "ep", 2003, ["One", "Two"]),
    ]
    album = ok("releases/MPREa?provider=ytmusic")
    assert album["release"]["cover_url"] == "cover"
    assert album["release"]["track_count"] == 3
    assert [
        [t[k] for k in ("id", "track_number", "track_total", "duration_ms", "artists")]
        for t in album["tracks"]
    ] == [
        ["v1", 1, 3, 65000, ["One"]],
        ["v2", 2, 3, 3602000, ["One", "Two"]],
    ]
    album = ok("releases/MPRElive?provider=ytmusic")
    assert album["release"]["release_type"] == "live"
    assert {t["release_type"] for t in album["tracks"]} == {"live"}
    assert {t["track_total"] for t in album["tracks"]} == {4}

    path = "artists/Busy1?provider=spotify"
    assert fails(path, 429, "PROVIDER_RATE_LIMITED")["Retry-After"] == "7"
    for path, status, code in [
        ("artists/none?provider=spotify", 404, "ARTIST_NOT_FOUND"),
        ("artists/none/discography?provider=spotify", 404, "ARTIST_NOT_FOUND"),
        ("releases/none?provider=spotify", 404, "RELEASE_NOT_FOUND"),
        ("artists/a-b?provider=spotify", 400, "INVALID_REQUEST"),
        ("artists/..%2Fme?provider=spotify", 400, "INVALID_REQUEST"),
        ("artists/UCnone?provider=ytmusic", 404, "ARTIST_NOT_FOUND"),
        ("artists/MPREa?provider=ytmusic", 400, "INVALID_REQUEST"),
        ("releases/MPREnone?provider=ytmusic", 404, "RELEASE_NOT_FOUND"),
        ("releases/MPREempty?provider=ytmusic", 502, "PROVIDER_UNAVAILABLE"),
        ("artists/1?provider=soundcloud", 404, "PROVIDER_NOT_FOUND"),
        ("releases/1?provider=youtube", 404, "PROVIDER_NOT_FOUND"),
    ]:
        fails(path, status, code)
    print("provider list, search fallback, Spotify and YouTube Music passed")


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def main(binary):
    bindir = subprocess.check_output(["pg_config", "--bindir"], text=True).strip()
    server = start()
    with tempfile.TemporaryDirectory(prefix="ytmdl-prov-", dir="/tmp") as folder:
        root = Path(folder).resolve()
        quiet = dict(check=True, stdout=subprocess.DEVNULL)
        initdb = [bindir + "/initdb", "-D", root / "db", "--auth-local=trust"]
        subprocess.run([*initdb, "--no-locale", "-E", "UTF8"], **quiet)
        control = [bindir + "/pg_ctl", "-D", root / "db", "-w"]
        options = f"-c listen_addresses='' -k {root}"
        subprocess.run([*control, "-l", root / "log", "-o", options, "start"], **quiet)
        process = None
        try:
            (root / "setup").touch(mode=0o600)
            token = secrets.token_hex(20)
            (root / "setup").write_text(token)
            tool = root / "yt-dlp"
            tool.write_text('#!/bin/sh\n[ "$*" = "--ignore-config --version" ]\n')
            tool.chmod(0o700)
            port = free_port()
            database = f"postgresql://localhost/postgres?host={root}&sslmode=disable"
            env = dict(
                environment(server),
                PATH=os.environ["PATH"],
                HOME=str(root),
                MUSICDL_YTDLP=str(tool),
                YTMDL_DB_SOCKET=str(root),
                YTMDL_DB_NAME="postgres",
                YTMDL_RUST_LISTEN=f"127.0.0.1:{port}",
                # Nothing listens there: an unported route would fail the test.
                YTMDL_GO_UPSTREAM=f"127.0.0.1:{free_port()}",
                YTMDL_PROBE_DATABASE_URL=database,
                YTMDL_AUTH_DATABASE_URL=database,
                YTMDL_SETUP_TOKEN_FILE=str(root / "setup"),
            )
            subprocess.run([binary, "migrate-local"], env=env, **quiet)
            process = subprocess.Popen([binary], env=env)
            jar = {}

            def send(path, method="GET", body=None):
                headers = {"X-CSRF-Token": jar.get("ytmdl_csrf", "")}
                headers["Cookie"] = "; ".join(f"{k}={v}" for k, v in jar.items())
                if body is not None:
                    body = json.dumps(body)
                    headers["Content-Type"] = "application/json"
                conn = http.client.HTTPConnection("127.0.0.1", port, timeout=20)
                conn.request(method, "/api/v1/" + path, body, headers)
                res = conn.getresponse()
                data = json.loads(res.read())
                for cookie in res.headers.get_all("Set-Cookie", []):
                    name, value = cookie.split(";")[0].split("=", 1)
                    jar[name] = value
                conn.close()
                return res.status, res.headers, data

            for _ in range(100):
                try:
                    send("auth/status")
                    break
                except ConnectionRefusedError:
                    assert process.poll() is None, "server stopped"
                    time.sleep(0.05)
            assert send("providers")[0] == 401 and not server.calls
            account = dict(username="tester", password=secrets.token_urlsafe(24))
            created = send("auth/setup", "POST", dict(account, setup_token=token))
            assert created[0] == 201, created[2]
            check(send, server)
        finally:
            if process:
                process.terminate()
                process.wait(10)
            subprocess.run([*control, "-m", "fast", "stop"], **quiet)


if __name__ == "__main__":
    here = Path(__file__).resolve().parent.parent
    main(sys.argv[1] if sys.argv[1:] else str(here / "target/debug/ytmdl-server"))
