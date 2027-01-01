"""A single synthetic pixel exercises artwork decoding and HTTP caching."""

import base64
import hashlib
import http.client
from pathlib import Path


def check_artwork(port, admin, reader):
    png = base64.b64decode(
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
    )
    metadata = "library/tracks/metadata"
    changes = {
        "track_ids": ["c1", "c1", "c2"],
        "patch": {"year": 2024, "album": "  Album  ", "artists": [" A ", "B"]},
    }
    reader.send(port, metadata, 403, "PATCH", changes)
    admin.send(port, metadata, 404, "PATCH", dict(changes, track_ids=["c1", "missing"]))
    assert admin.send(port, "library/tracks/c1")["track"]["year"] == 0
    admin.send(port, metadata, 204, "PATCH", changes)
    admin.send(
        port, metadata, 204, "PATCH", dict(changes, patch={"album_artist": "Both"})
    )
    for key in ("c1", "c2"):
        t = admin.send(port, "library/tracks/" + key)["track"]
        assert (
            t["album"] == "Album"
            and t["album_artist"] == "Both"
            and t["year"] == 2024
            and t["artists"] == ["A", "B"]
        )
    path = "library/artists/sample/genres"
    reader.send(port, path, 403, "PUT", {"genres": []})
    assert admin.send(
        port, path, 200, "PUT", {"genres": [" Rock ", "rock", "Äther", ""]}
    ) == ["Rock", "Äther"]
    admin.send(port, path, 400, "PUT", {"genres": ["x"] * 21})

    def request(method, path, status, body=None, extra=None):
        headers = {
            "Cookie": "; ".join(k + "=" + v for k, v in admin.jar.items()),
            "X-CSRF-Token": admin.jar["ytmdl_csrf"],
            **(extra or {}),
        }
        if body is not None:
            headers["Content-Type"] = "multipart/form-data; boundary=example"
            body = (
                b'--example\r\nContent-Disposition: form-data; name="image"; filename="pixel.png"\r\nContent-Type: image/png\r\n\r\n'
                + body
                + b"\r\n--example--\r\n"
            )
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
        try:
            conn.request(method, "/api/v1/library/" + path, body, headers)
            res = conn.getresponse()
            data = res.read()
            assert res.status == status, (method, path, status, res.status)
            return res.headers, data
        finally:
            conn.close()

    original = "releases/release/artwork"
    thumb = "releases/release/cover/128"
    request("GET", original, 404)
    request("GET", thumb + "?v=bad", 400)
    request("PUT", original, 400, b"invalid")
    request("PUT", original, 204, png)
    headers, data = request("GET", original, 200)
    assert data.startswith(b"\xff\xd8") and headers["Content-Type"] == "image/jpeg"
    assert request("GET", "tracks/c1/artwork", 200)[1] == data
    version = hashlib.sha256(data).hexdigest()[:32]
    h, small = request("GET", thumb + "?v=" + version, 200)
    assert "immutable" in h["Cache-Control"] and small.startswith(b"\xff\xd8")
    request("GET", thumb, 304, extra={"If-None-Match": h["ETag"]})
    request("HEAD", thumb, 200)
    reader.send(port, "library/" + original, 403, "DELETE")
    request("DELETE", original, 204)
    request("GET", original, 404)
    cover = Path("library/cover.png")
    cover.write_bytes(png)
    assert request("GET", original, 200)[1] == png
    request("GET", thumb, 200)
    cover.unlink()
    print("artwork, thumbnail versions and genres passed")
