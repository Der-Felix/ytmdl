"""Compare library offsets, keyset cursors and letter indexes."""

from urllib.parse import quote
from pathlib import Path
import hashlib
from datetime import datetime


def parse_time(value):
    return datetime.strptime(
        value, "%Y-%m-%dT%H:%M:%S.%f%z" if "." in value else "%Y-%m-%dT%H:%M:%S%z"
    )


def check_library(port, go, sql, admin):
    def compare(path):
        actual = admin.send(port, path)
        meta = admin.meta
        expected = admin.send(go, path)
        assert meta == admin.meta, (path.split("?")[0], "meta")
        if path.startswith("library/duplicates") and actual != expected:
            raise AssertionError(
                [[k for k in a if a[k] != b[k]] for a, b in zip(actual, expected)]
            )
        if path.startswith("library/trash"):
            for row in actual + expected:
                for field in ("created_at", "expires_at"):
                    row[field] = parse_time(row[field].replace("Z", "+00:00"))
        assert actual == expected, path.split("?")[0]
        return actual, meta

    check_changes(port, go, sql, admin)
    check_audits(port, go, sql, admin)
    check_radio(port, go, sql, admin)
    check_mixes(port, go, sql, admin)
    compare("library/audio-analysis")
    compare("library/stats")
    compare("library/lyrics/backfill/preview")
    compare("library/trash")
    sql("""INSERT INTO library_trash(id,track_id,title,state,payload,moves)
        SELECT 'trash'||i,'deleted'||i,'Temporary',case i when 1 then 'preparing' when 2 then 'restoring' else 'ready' end,
        '{"internal":"hidden"}','[]' FROM generate_series(1,21) i""")
    first, _ = compare("library/trash?offset=-1")
    last, _ = compare("library/trash?offset=20")
    assert (
        len(first) == 20
        and len(last) == 1
        and {s["state"] for s in first[:2]} == {"preparing", "restoring"}
    )
    assert all("payload" not in s and "moves" not in s for s in first + last)
    sql("DELETE FROM library_trash WHERE id LIKE 'trash%'")
    sql("""UPDATE tracks SET lyrics_state='available_plain' WHERE id='c1';
       INSERT INTO track_lyrics_search(track_id,body,document) VALUES
       ('c1',E'Protokoll № 42\\nÄnderung Straße Testlauf',to_tsvector('simple','protokoll 42 anderung strasse testlauf'))""")
    compare("library/lyrics/backfill/preview")
    for query in (
        "",
        "q=title&limit=1",
        "q=synthetic",
        "q=Test",
        "q=Stra%C3%9Fe",
        "q=anderung+stra",
        "q=stra&lyrics=0",
        "q=%25",
    ):
        compare("library/search?" + query)
    for route in ("artists/sample", "releases/release", "tracks/c1", "tracks/c3"):
        compare("library/" + route)
        admin.send(port, "library/" + route.split("/")[0] + "/missing", 404)
    sql("UPDATE tracks SET title='Title 1' WHERE id='c2'")
    base = "library/duplicates"
    group = compare(base)[0][0]
    review = {
        "group_key": group["key"],
        "fingerprint": group["fingerprint"],
        "outcome": "preferred",
        "preferred_track_id": "c1",
    }
    admin.send(
        port, base + "/review", 400, "POST", dict(review, preferred_track_id="c3")
    )
    admin.send(port, base + "/review", 204, "POST", review)
    assert compare(base + "?review=open")[0] == []
    assert compare(base)[0][0]["outcome"] == "preferred"
    sql("UPDATE files SET updated_at=now() WHERE id='cf1'")
    admin.send(port, base + "/review", 409, "POST", review)
    assert compare(base + "?review=open")[0][0]["outcome"] == ""
    admin.send(port, base + "/review/" + group["key"], 204, "DELETE")
    sql("UPDATE tracks SET title='Title 2' WHERE id='c2'")
    for kind, sorts in (
        (
            "tracks",
            [
                "recent",
                "artist",
                "title",
                "album",
                "year",
                "duration",
                "track_number",
                "relevance",
            ],
        ),
        ("artists", ["name", "recent", "release_count"]),
        ("releases", ["title", "recent", "year", "artist"]),
    ):
        path = "library/" + kind
        compare(path)
        for sort in sorts:
            query = "?sort=" + sort + ("&q=Title" if sort == "relevance" else "")
            compare("library/index/" + kind + query)
            first, meta = compare(path + query + "&limit=1&after=")
            if meta.get("next"):
                compare(path + query + "&limit=1&after=" + quote(meta["next"]))
        for query in (
            "?q=Test",
            "?genre=rock",
            "?genre_missing=true",
            "?order=asc&offset=2",
        ):
            compare(path + query)
        for query in (
            "?after=invalid",
            "?after=&offset=1000",
            "?limit=-1",
            "?order=bad",
            "?sort=bad",
        ):
            admin.send(port, path + query, 400)
    for query in (
        "?favorite=true",
        "?artist_id=sample",
        "?release_id=release",
        "?lyrics_state=unknown",
        "?q=%25",
    ):
        compare("library/tracks" + query)
    compare("library/releases?in_library=true&release_type=album")
    sql("""INSERT INTO tracks(id,title,identity_key,created_at,updated_at)
        SELECT 'lt'||i,'Sample '||i,'lk'||i,now(),now() FROM generate_series(1,1002) i""")
    index, _ = compare("library/index/tracks?sort=title")
    assert index["total"] >= 1000 and len(index["positions"]) == 1
    compare("library/tracks?sort=title&after=" + quote(index["positions"][0]))
    sql("DELETE FROM tracks WHERE id LIKE 'lt%'")
    print("library pages, cursors and indexes passed")


def check_changes(port, go, sql, admin):
    def page(server, cursor="", limit=1):
        data = admin.send(server, f"library/changes?limit={limit}&cursor={cursor}")
        return data, admin.meta

    def compare(cursor="", limit=1):
        data, meta = page(port, cursor, limit)
        orig, expected = page(go, cursor, limit)
        assert data == orig
        assert (
            meta["has_more"] == expected["has_more"]
            and meta["full"] == expected["full"]
        )
        return data, meta, expected

    admin.send(port, "library/changes?cursor=bad", 400)
    admin.send(port, "library/changes?limit=0", 400)
    cursor = ""
    seen = set()
    for i in range(30):
        data, meta, expected = compare(cursor)
        cursor = (meta if i % 2 else expected)["cursor"]
        seen.update(r["id"] for r in data["tracks"])
        if not meta["full"] and not meta["has_more"]:
            break
    assert {"c1", "c2", "c3"} <= seen and not meta["full"]
    sql("UPDATE tracks SET updated_at=now(),title=title||'x' WHERE id='c1'")
    data, meta, _ = compare(cursor, 5000)
    assert any(r["id"] == "c1" for r in data["tracks"])
    sql("UPDATE tracks SET updated_at=now(),title=left(title,-1) WHERE id='c1'")
    sql("""INSERT INTO tracks(id,title,identity_key,created_at,updated_at)
        VALUES ('short-lived','Temporary','short-lived',now(),now());
        DELETE FROM tracks WHERE id='short-lived'""")
    data, meta, _ = compare(meta["cursor"], 5000)
    assert data["deleted"]["tracks"] == ["short-lived"]
    import base64, json, gzip, http.client

    expired = (
        base64.urlsafe_b64encode(
            json.dumps({"s": "different-library", "x": 1}).encode()
        )
        .decode()
        .rstrip("=")
    )
    assert (
        admin.send(port, "library/changes?cursor=" + expired, 410)
        == "SYNC_CURSOR_EXPIRED"
    )
    for accept, compressed in (("gzip", True), ("gzip;q=0", False)):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
        try:
            c.request(
                "GET",
                "/api/v1/library/changes",
                headers={
                    "Cookie": "; ".join(k + "=" + v for k, v in admin.jar.items()),
                    "Accept-Encoding": accept,
                },
            )
            r = c.getresponse()
            assert (
                r.status == 200
                and (r.headers.get("Content-Encoding") == "gzip") == compressed
            )
            raw = r.read()
            assert json.loads(gzip.decompress(raw) if compressed else raw)["meta"][
                "full"
            ]
        finally:
            c.close()
    print("full and incremental cross-server catalogue sync passed")


def check_audits(port, go, sql, admin):
    def compare(suffix):
        def read(server):
            data = admin.send(server, "library/audits" + suffix)
            for row in data if isinstance(data, list) else [data]:
                if row:
                    for field in ("started_at", "finished_at", "created_at"):
                        if field in row:
                            row[field] = parse_time(row[field].replace("Z", "+00:00"))
            return data, admin.meta

        actual = read(port)
        assert actual == read(go), suffix
        return actual[0]

    assert compare("") is None
    assert compare("/current") is None
    sql("""INSERT INTO library_audit_runs(id,mode,status,started_at,finished_at) VALUES
        ('older','deep','running',now()-interval '2 hours',NULL),
        ('newer','quick','completed',now()-interval '1 hour',now());
        INSERT INTO library_audit_findings(id,run_id,finding_code,severity,relative_path,evidence,track_id) VALUES
        ('a','newer','FILE_UNTRACKED','warning','file-a','{"level":"EXACT_CONTENT","hidden":true}',NULL),
        ('b','newer','TAG_MISMATCH','error','file-b','{"mismatched_tags":["title"]}','c2'),
        ('c','newer','FILE_UNTRACKED','info','file-c','{}',NULL)""")
    assert compare("/current")["id"] == "older"
    assert compare("/newer")["duration_ms"] == 3600000
    compare("?limit=1&offset=1")
    compare("?offset=2")
    findings = compare("/newer/findings")
    assert (
        findings[0]["suggested_action"] == "RESTORE_TAGS"
        and findings[1]["suggested_action"] == "ADOPT_FILE"
    )
    assert "suggested_action" not in findings[2]
    for query in (
        "track_id=c2",
        "finding_code=FILE_UNTRACKED&severity=info",
        "limit=1&offset=1",
        "release_id=missing",
    ):
        compare("/newer/findings?" + query)
    admin.send(port, "library/audits/absent", 404)
    route = "library/repairs/preview"
    admin.send(port, route, 400, "POST", {"finding_ids": []})
    admin.send(port, route, 403, "POST", {"finding_ids": ["a"]}, csrf=False)
    sql("""INSERT INTO library_audit_findings(id,run_id,finding_code,severity,relative_path,evidence,track_id) VALUES
        ('d','newer','PATH_MISMATCH','warning','file-d.flac','{}','c2'),
        ('e','newer','FILE_UNTRACKED','warning','../outside','{}',NULL)""")
    ids = {"finding_ids": ["a", "b", "c", "d", "missing"]}

    def preview(server):
        return admin.send(server, route, 200, "POST", ids)

    assert preview(port) == preview(go)
    for name in ["file-b", "file-c", "file-d.flac"]:
        (Path("library") / name).write_bytes(b"synthetic")
    native = preview(port)
    assert (
        sql("SELECT evidence->>'sha256' FROM library_audit_findings WHERE id='c'")
        == hashlib.sha256(b"synthetic").hexdigest().encode()
    )
    assert native == preview(go)
    assert not admin.send(port, route, 200, "POST", {"finding_ids": ["e"]})[0][
        "allowed"
    ]
    for name in ["file-b", "file-c", "file-d.flac"]:
        (Path("library") / name).unlink()
    sql("DELETE FROM library_audit_runs WHERE id IN ('older','newer')")
    print("audit progress, findings and action suggestions passed")


def check_radio(port, go, sql, admin):
    for query in (
        "",
        "artist=sample",
        "release=release",
        "seed=c1",
        "genre=none",
        "exclude=c1,c2&exclude=c3",
        "limit=1",
    ):
        base = "library/radio?nonce=abc&" + query
        assert admin.send(port, base) == admin.send(go, base), query
        a = b = ""
        for _ in range(5):

            def station(server, cursor):
                result = admin.send(
                    server,
                    "library/radio/station?limit=1&nonce=abc&"
                    + query
                    + "&cursor="
                    + cursor,
                )
                return result, result.pop("next_cursor")

            actual, a = station(port, a)
            expected, b = station(go, b)
            assert actual == expected and bool(a) == bool(b), query
            if not a:
                break
        assert not a
    for q, status in (
        ("seed=missing", 404),
        ("artist=missing", 404),
        ("release=missing", 404),
        ("seed=c1&artist=sample", 400),
        ("limit=0", 400),
    ):
        admin.send(port, "library/radio?" + q, status)
    admin.send(port, "library/radio/station?cursor=bad", 400)
    print("personal, seeded and paginated radio passed")


def check_mixes(port, go, sql, admin):
    admin.send(port, "library/mixes?tz=bad", 400)
    admin.send(port, "library/mixes/missing", 404)
    assert admin.send(port, "library/mixes") == []
    assert admin.send(port, "library/mixes?preview=1") == []
    sql("""INSERT INTO artists (id,name,provider,source_id,genres_json,created_at,updated_at)
        SELECT 'mix-a'||i,'Artist '||i,'test','mix-a'||i,'["Tone"]',now(),now() FROM generate_series(1,8) i;
        INSERT INTO tracks(id,artist_id,title,identity_key,year,created_at,updated_at)
        SELECT 'mix-t'||i,'mix-a'||(1+i%8),'Song '||i,'mix-i'||i,1996,now(),now() FROM generate_series(1,80) i;
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        SELECT 'mix-f'||i,'mix-t'||i,'song-'||i,now(),now() FROM generate_series(1,80) i;
        INSERT INTO favorite_tracks SELECT id,'mix-t'||i,now()-interval '61 days' FROM users CROSS JOIN generate_series(1,24) i WHERE username='tester';
        INSERT INTO listening_history SELECT id,'mix-t'||i,5,now()-interval '100 days' FROM users CROSS JOIN generate_series(1,42) i WHERE username='tester';
        INSERT INTO playback_events SELECT id,'mix-e'||i,'mix-t'||(1+i%30),now()-interval '1 day' FROM users CROSS JOIN generate_series(1,60) i WHERE username='tester'""")
    base = "library/mixes"
    expected = admin.send(go, base + "?tz=UTC")
    actual = admin.send(port, base + "?tz=UTC")
    assert admin.send(port, base + "?tz=UTC&preview=1") == actual[:4]
    assert len(expected) >= 10, len(expected)
    # Mixes that only the Rust server has come last.
    extra = actual[len(expected) :]
    assert actual[: len(expected)] == expected, (
        [m["kind"] for m in actual],
        [m["kind"] for m in expected],
    )
    assert "daily" in [m["id"] for m in extra]
    for mix in extra:
        data = admin.send(port, base + "/" + mix["id"] + "?tz=UTC")
        assert len(data["tracks"]) == mix["track_count"], mix["kind"]
    for mix in expected:
        path = base + "/" + mix["id"] + "?tz=UTC"
        data = admin.send(port, path)
        assert data == admin.send(go, path), mix["kind"]
        assert len(data["tracks"]) == mix["track_count"]
    # Four qualifying genres fill the shelf without daypart or artist queries.
    sql("""UPDATE artists SET genres_json='["A","B","C","D","E"]' WHERE id LIKE 'mix-a%'""")
    preview = admin.send(port, base + "?preview=1&tz=UTC")
    assert len(preview) == 4 and all(m["kind"] == "genre" for m in preview)
    assert preview == admin.send(port, base + "?tz=UTC")[:4]
    sql(
        "DELETE FROM files WHERE id LIKE 'mix-f%'; DELETE FROM tracks WHERE id LIKE 'mix-t%'; DELETE FROM artists WHERE id LIKE 'mix-a%'"
    )
    print("personal mixes and track order passed")
