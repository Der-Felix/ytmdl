"""Synthetic two-account playlist and favorite interoperability."""


def check_collections(port, go, sql, admin, reader):
    check_compatibility(port, go, sql, admin, reader)
    sql("""INSERT INTO tracks(id,title,identity_key,duration_ms,created_at,updated_at,artists_json)
        SELECT 'c'||i,'Title '||i,'key'||i,62000+i,now(),now(),'["Test"]' FROM generate_series(1,3) i;
        INSERT INTO files(id,track_id,path,duration_ms,created_at,updated_at)
        SELECT 'cf'||i,'c'||i,'test-'||i,62000,now(),now() FROM generate_series(1,3) i;
        INSERT INTO files(id,track_id,path,duration_ms,created_at,updated_at)
        VALUES ('cf4','c1','a-wrong-duration',120000,now(),now())""")

    def same(path):
        actual = admin.send(port, path)
        expected = admin.send(go, path)
        assert actual == expected, path
        return actual

    assert same("favorites") == []
    admin.send(port, "favorites/missing", 404, "PUT")
    for track in ("c1", "c2", "c2"):
        admin.send(port, "favorites/" + track, 204, "PUT")
    assert same("favorites/ids") == ["c2", "c1"]
    assert same("favorites/c1") == {"favorited": True}
    assert same("favorites")[1]["file_path"] == "test-1"
    from listening_flow import check_listening
    from stream_flow import check_stream

    if port != go:
        check_fingerprint(port, go, sql, admin, reader)
    check_stream(port, go, sql, admin)

    check_listening(port, go, sql, admin, reader)
    assert reader.send(port, "favorites") == []
    admin.send(port, "playlists", 400, "POST", {"name": " "})
    pl = admin.send(
        port, "playlists", 201, "POST", {"name": "  Mix ", "description": " ok "}
    )
    assert pl["name"] == "Mix" and pl["description"] == "ok"
    path = "playlists/" + pl["id"]
    assert same("playlists")[0]["id"] == pl["id"]
    assert same(path)["tracks"] == []

    def covers():
        rows = admin.send(port, "playlists?covers=1")
        item = next(row for row in rows if row["id"] == pl["id"])
        assert "tracks" not in item
        return [track["id"] for track in item["covers"]]

    assert covers() == []
    assert all(row["id"] != pl["id"] for row in reader.send(port, "playlists?covers=1"))
    reader.send(port, path, 404)
    reader.send(port, path, 404, "DELETE")
    reader.send(port, path + "/tracks", 404, "POST", {"track_id": "c1"})

    def change(suffix, method, body=None):
        actual = admin.send(port, path + suffix, 200, method, body)
        assert actual == same(path)
        return actual

    change("/tracks", "POST", {"track_id": "c1"})
    admin.send(port, path + "/tracks", 409, "POST", {"track_id": "c1"})
    admin.send(
        port, path + "/tracks/bulk", 404, "POST", {"track_ids": ["c2", "missing"]}
    )
    assert same(path)["track_count"] == 1
    change("/tracks/bulk", "POST", {"track_ids": ["c2", "c2", "c3"]})
    admin.send(
        port, path + "/tracks/reorder", 400, "PUT", {"track_ids": ["c1", "c1", "c2"]}
    )
    change("/tracks/reorder", "PUT", {"track_ids": ["c3", "c2", "c1"]})
    sql("UPDATE tracks SET cover_url='shared' WHERE id IN ('c2','c3')")
    assert covers() == ["c3", "c1"]
    sql("UPDATE tracks SET cover_url='' WHERE id IN ('c2','c3')")
    change("/tracks/c2", "DELETE")
    assert covers() == ["c3", "c1"]
    assert [t["id"] for t in same(path)["tracks"]] == ["c3", "c1"]
    admin.send(port, path, 200, "PATCH", {"name": "New"})
    assert same(path)["name"] == "New"
    rules = {"favorites": True, "sort": "title", "limit": 20}
    admin.send(port, path + "/rules", 204, "PUT", {"smart_rules": rules})
    assert covers() == ["c1", "c2"]
    assert [t["id"] for t in same(path)["tracks"]] == ["c1", "c2"]
    admin.send(port, path + "/tracks", 400, "POST", {"track_id": "c3"})
    same("playlists")
    admin.send(port, path + "/rules", 204, "PUT", {"smart_rules": None})
    assert covers() == ["c3", "c1"]
    assert [t["id"] for t in same(path)["tracks"]] == ["c3", "c1"]
    admin.send(port, path, 204, "DELETE")
    admin.send(port, path, 404)
    for track in ("c1", "c2", "c2"):
        admin.send(port, "favorites/" + track, 204, "DELETE")
    assert same("favorites") == []
    sql(
        "DELETE FROM files WHERE id IN ('cf1','cf2','cf3','cf4'); DELETE FROM tracks WHERE id IN ('c1','c2','c3')"
    )
    print("playlist and favorite lifecycle passed")
    if port != go:
        check_smart_rules(port, sql, admin, reader)


def check_smart_rules(port, sql, admin, reader):
    """Combined rules and the permanent favorites, which only the Rust server has."""
    sql("""INSERT INTO artists(id,name,provider,source_id,genres_json,created_at,updated_at) VALUES
        ('sa1','Eins','test','sa1','["Pop"]',now(),now()),('sa2','Zwei','test','sa2','["Rock","Indie"]',now(),now()),
        ('sa3','Drei','test','sa3','["Jazz"]',now(),now());
        INSERT INTO releases(id,title,year,provider,source_id,created_at,updated_at) VALUES ('sr','Album',1994,'test','sr',now(),now());
        INSERT INTO tracks(id,artist_id,release_id,title,identity_key,year,duration_ms,lyrics_state,created_at,updated_at) VALUES
        ('s1','sa1',NULL,'A','s1',1991,1000,'available_plain',now(),now()),
        ('s2','sa2',NULL,'B','s2',2005,1000,'available_plain',now(),now()),
        ('s3','sa3','sr','C','s3',0,1000,'available_plain',now(),now()),
        ('s4','sa1',NULL,'D','s4',0,1000,'available_plain',now(),now()),
        ('s5','sa2',NULL,'E','s5',2015,1000,'unknown',now(),now());
        INSERT INTO files(id,track_id,path,created_at,updated_at) SELECT 'sf'||i,'s'||i,'smart-'||i,now(),now() FROM generate_series(1,5) i;
        INSERT INTO track_overrides(track_id,year) VALUES ('s2',1999);
        INSERT INTO track_lyrics_search(track_id,body,document) SELECT id,body,to_tsvector('simple',body) FROM (VALUES
        ('s1','ich und du wir sind nicht allein das ist mein lied for you and me'),
        ('s2','you and your friends know that this is never what they want mein ich'),
        ('s3','ich und nicht das the and you that'),
        ('s4','ich und la la la')) v(id,body)""")

    def titles(**rules):
        rules = dict(dict(sort="title", limit=50), **rules)
        body = {"name": "Regeln", "smart_rules": rules}
        item = admin.send(port, "playlists", 201, "POST", body)
        path = "playlists/" + item["id"]
        detail = admin.send(port, path)
        assert detail["track_count"] == item["track_count"] == len(detail["tracks"])
        admin.send(port, path, 204, "DELETE")
        return "".join(track["title"] for track in detail["tracks"])

    def same(expected, **rules):
        actual = titles(**rules)
        assert actual == expected, (rules, actual, expected)

    same("ABDE", artist_ids=["sa1", "sa2"])
    same("ACD", genres=["pop", "JAZZ"])
    same("BE", genres=["Pop", "Rock"], artist_ids=["sa2", "sa3"])
    # Own year first, then the track, then the release; unknown years never match.
    same("ABC", year_from=1990, year_to=1999)
    same("E", year_from=2000)
    same("AC", year_to=1994)
    # The dominant language counts, a tie counts for both, too few words for none.
    same("AC", languages=["de"])
    same("BC", languages=["en"])
    same("ABC", languages=["de", "en"])
    same("AB", languages=["de", "en"], limit=2)
    same("", languages=["fr"])
    same("A", languages=["de"], genres=["Pop"], year_from=1990, year_to=1999)
    for bad in ({"languages": ["xx"]}, {"year_from": 2000, "year_to": 1999}, {"year_to": 10000}):
        body = {"name": "x", "smart_rules": dict(bad, sort="title", limit=5)}
        admin.send(port, "playlists", 400, "POST", body)

    # Rules can be changed, and later titles join without another change.
    item = admin.send(port, "playlists", 201, "POST", {"name": "Mix"})
    path = "playlists/" + item["id"]
    rules = dict(artist_ids=["sa3", "sa1"], languages=["de"], sort="title", limit=50)
    admin.send(port, path + "/rules", 204, "PUT", {"smart_rules": rules})
    detail = admin.send(port, path)
    assert detail["smart_rules"] == rules
    assert [a["name"] for a in detail["smart_artists"]] == ["Drei", "Eins"]
    assert [t["id"] for t in detail["tracks"]] == ["s1", "s3"]
    sql("""UPDATE track_lyrics_search SET document=to_tsvector('simple','ich und nicht das mein') WHERE track_id='s4'""")
    assert [t["id"] for t in admin.send(port, path)["tracks"]] == ["s1", "s3", "s4"]
    admin.send(port, path + "/rules", 204, "PUT", {"smart_rules": dict(rules, artist_ids=["sa1"])})
    saved = admin.send(port, path)["smart_rules"]
    assert saved["artist_id"] == "sa1" and "artist_ids" not in saved

    def favorites(client):
        item = client.send(port, "playlists?covers=1")[0]
        assert item["kind"] == item["id"] == "favorites"
        return item["track_count"], item["duration_ms"], [t["id"] for t in item["covers"]]

    assert all(row["id"] != "favorites" for row in admin.send(port, "playlists"))
    assert favorites(admin) == favorites(reader) == (0, 0, [])
    for track in ("s1", "s2"):
        admin.send(port, "favorites/" + track, 204, "PUT")
    assert favorites(admin) == (2, 2000, ["s2", "s1"])
    assert favorites(reader) == (0, 0, [])
    admin.send(port, "favorites/s2", 204, "DELETE")
    assert favorites(admin) == (1, 1000, ["s1"])
    admin.send(port, "favorites/s1", 204, "DELETE")
    admin.send(port, "playlists/favorites", 404, "DELETE")
    admin.send(port, path, 204, "DELETE")
    sql("""DELETE FROM files WHERE id LIKE 'sf_'; DELETE FROM tracks WHERE id IN ('s1','s2','s3','s4','s5');
        DELETE FROM releases WHERE id='sr'; DELETE FROM artists WHERE id IN ('sa1','sa2','sa3')""")
    print("combined smart rules, languages and permanent favorites passed")


def check_fingerprint(port, go, sql, admin, reader):
    import json
    from pathlib import Path

    path = "library/audio-analysis"
    reader.send(port, path, 403, "DELETE")
    reader.send(port, path + "/c1", 403, "POST")
    admin.send(port, path, 403, "DELETE", csrf=False)
    admin.send(port, path + "/missing", 404, "POST")
    files = [Path("library") / ("test-" + str(i)) for i in range(1, 4)]
    for i, file in enumerate(files):
        file.write_text(
            json.dumps(dict(duration=62, fingerprint=list(range(150 if i < 2 else 50))))
        )
        response = admin.send(port, path + "/c" + str(i + 1), 200, "POST")
        assert response["state"] == ("ready" if i < 2 else "inconclusive")
    assert admin.send(go, path)["ready"] == 2
    assert sql("SELECT count(*) FROM audio_duplicate_pairs WHERE similarity=1") == b"1"
    files[0].write_text("x" * 65537)
    assert admin.send(port, path + "/c1", 200, "POST") == {"state": "failed"}
    assert sql("SELECT count(*) FROM audio_duplicate_pairs") == b"0"
    admin.send(port, path, 204, "DELETE")
    assert admin.send(go, path)["pending"] == 3
    for f in files:
        f.unlink()
    print("fingerprint comparison, invalidation and reset passed with stub tools")


def check_compatibility(port, go, sql, admin, reader):
    from pathlib import Path

    root = Path("library")
    old = root / "old.flac"
    old.write_bytes(b"fixture")
    old.with_suffix(".lrc").write_bytes(b"sidecar")
    sql("""INSERT INTO tracks(id,title,identity_key,created_at,updated_at,artists_json,album_artist,album,disc_total,disc_number,track_number)
        VALUES ('layout','A/B','layout',now(),now(),'["One","Two"]','One & Two','Disc',2,2,4);
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        VALUES ('layout-file','layout','old.flac',now(),now())""")

    def report(server):
        data = admin.send(server, "library/compatibility")
        keys = [item.pop("id") for item in data["issues"]]
        return keys, data

    _, reference = report(go)
    keys, data = report(port)
    assert data == reference and data["files_scanned"] == 1
    dest = root / data["issues"][0]["to"]
    assert dest == root / "One/Disc/2-04 - A／B.flac" and not dest.parent.exists()
    path = "library/reorganize"
    body = dict(confirm=True, issue_ids=keys[:1])
    reader.send(port, path, 403, "POST", body)
    admin.send(port, path, 400, "POST", dict(body, confirm=False))
    dest.parent.mkdir(parents=True)
    conflict = dest.with_suffix(".lrc")
    conflict.write_bytes(b"occupied")
    assert admin.send(port, path, 200, "POST", body)["skipped"] == 1
    assert old.exists() and not dest.exists() and conflict.read_bytes() == b"occupied"
    conflict.unlink()
    if port != go:
        sql(
            "UPDATE files SET updated_at=updated_at+interval '1 second' WHERE id='layout-file'"
        )
        assert admin.send(port, path, 200, "POST", body)["skipped"] == 1
        assert old.exists() and not dest.exists()
        body["issue_ids"] = report(port)[0][:1]
    result = admin.send(port, path, 200, "POST", body)
    assert result == dict(requested=1, skipped=0, moved=1)
    assert dest.read_bytes() == b"fixture" and conflict.read_bytes() == b"sidecar"
    assert not old.exists() and not old.with_suffix(".lrc").exists()
    assert sql("SELECT path FROM files WHERE track_id='layout'").decode() == str(
        dest.relative_to(root)
    )
    sql(
        "DELETE FROM files WHERE track_id='layout'; DELETE FROM tracks WHERE id='layout'"
    )
    dest.unlink()
    conflict.unlink()
    dest.parent.rmdir()
    dest.parent.parent.rmdir()
    print("layout dry run, sidecar conflict and confirmed move passed")
