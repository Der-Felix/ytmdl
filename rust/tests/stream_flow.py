"""Check HTTP file semantics on inert binary data. No player or decoder."""

import http.client
from pathlib import Path


def check_stream(port, go, sql, admin):
    def request(server, path, method="GET", headers=None):
        c = http.client.HTTPConnection("127.0.0.1", server, timeout=5)
        cookie = "; ".join(k + "=" + v for k, v in admin.jar.items())
        try:
            c.request(
                method,
                "/api/v1/library/" + path + "/stream",
                headers={"Cookie": cookie, **(headers or {})},
            )
            response = c.getresponse()
            body = response.read()
            return (
                response.status,
                {
                    k: response.getheader(k)
                    for k in (
                        "Content-Range",
                        "Content-Type",
                        "Content-Length",
                        "Accept-Ranges",
                        "Last-Modified",
                    )
                },
                body,
            )
        finally:
            c.close()

    root = Path("library")
    payload = bytes(range(256)) * 1025
    (root / "inert.mp3").write_bytes(payload)
    sql(
        "INSERT INTO files(id,track_id,path,duration_ms,created_at,updated_at) VALUES ('fcheck','c3','inert.mp3',62000,now(),now())"
    )
    path = "files/fcheck"
    status, headers, body = request(port, path)
    assert status == 200 and body == payload
    assert request(port, "tracks/c3")[2] == payload
    assert request(port, "tracks/fcheck")[2] == payload
    assert request(port, path, "HEAD") == request(go, path, "HEAD")
    for value in ("bytes=4-10", "bytes=-5", "bytes=250000-", "bytes=10-999999"):
        assert request(port, path, headers={"Range": value}) == request(
            go, path, headers={"Range": value}
        )
    from email.parser import BytesParser
    from email.policy import default

    status, multipart, data = request(port, path, headers={"Range": "bytes=1-3,40-50"})
    assert status == 206 and len(data) == int(multipart["Content-Length"])
    prefix = ("Content-Type: " + multipart["Content-Type"] + "\r\n\r\n").encode()
    message = BytesParser(policy=default).parsebytes(prefix + data)
    assert [part.get_payload(decode=True) for part in message.iter_parts()] == [
        payload[1:4],
        payload[40:51],
    ]
    assert request(port, path, headers={"Range": "bytes=999999-"})[0] == 416
    assert (
        request(port, path, headers={"If-Modified-Since": headers["Last-Modified"]})[0]
        == 304
    )
    assert (
        request(port, path, headers={"Range": "bytes=1-2", "If-Range": "invalid"})[2]
        == payload
    )
    assert request(port, "files/missing")[0] == 404
    assert request(port, "files/cf1")[0] == 415
    route = "library/tracks/c3/lyrics"
    assert admin.send(port, route) == admin.send(go, route)
    for ext in ("txt", "lrc"):
        (root / ("inert." + ext)).write_text("Synthetic sidecar check 123")
        result = admin.send(port, route)
        assert result == admin.send(go, route)
        assert result["synced"] == (ext == "lrc")
    sql("""UPDATE tracks SET lyrics_state='available_synced',lyrics_provider='test',lyrics_checked_at=now() WHERE id='c3';
        INSERT INTO track_lyrics_search(track_id,body,document) VALUES ('c3','test',to_tsvector('simple','test'))
        ON CONFLICT(track_id) DO NOTHING""")
    admin.send(port, route, 403, "DELETE", csrf=False)
    assert (root / "inert.lrc").exists()
    assert admin.send(port, route, 200, "DELETE") == {"ok": True}
    assert not (root / "inert.lrc").exists() and not (root / "inert.txt").exists()
    assert sql("SELECT count(*) FROM track_lyrics_search WHERE track_id='c3'") == b"0"
    assert admin.send(go, route)["state"] == "unknown"
    assert admin.send(port, route, 200, "DELETE") == {"ok": True}
    admin.send(port, "library/tracks/absent/lyrics", 404, "DELETE")
    sql("UPDATE tracks SET lyrics_state='available_plain' WHERE id='c3'")
    assert admin.send(port, route)["drifted"]
    sql("UPDATE tracks SET lyrics_state='unknown' WHERE id='c3'")
    (root / "inert.mp3").unlink()
    assert request(port, path)[0] == 404
    sql("DELETE FROM files WHERE id='fcheck'")
    print("streaming and byte ranges passed")
