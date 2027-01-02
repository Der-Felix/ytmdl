"""All activity is inserted synthetically, never through an audio player."""

from datetime import datetime


def instant(value):
    # Go trims trailing fractional zeroes. Older Python fromisoformat only
    # accepts three or six digits, while strptime accepts all six widths.
    fmt = "%Y-%m-%dT%H:%M:%S" + (".%f" if "." in value else "") + "%z"
    return datetime.strptime(value, fmt)


def normalize(value):
    # Go returns session-local offsets for these fields, Rust consistently emits UTC.
    if isinstance(value, list):
        return [normalize(item) for item in value]
    if isinstance(value, dict):
        return {
            key: instant(item)
            if key in ("last_played_at", "created_at", "expires_at")
            else normalize(item)
            for key, item in value.items()
        }
    return value


def check_listening(port, go, sql, admin, reader):
    def compare(path):
        actual = admin.send(port, path)
        expected = admin.send(go, path)
        assert normalize(actual) == normalize(expected), path
        return actual

    prefs = "listening-preferences"
    data = {"kind": "genre", "target": "  Äther "}
    pref = admin.send(port, prefs, 200, "PUT", data)
    assert pref == admin.send(port, prefs, 200, "PUT", dict(data, target="äTHER"))
    assert compare(prefs) == [pref]
    reader.send(port, prefs + "/" + pref["id"], 404, "DELETE")
    admin.send(port, prefs + "?kind=genre&target=%C3%A4ther", 204, "DELETE")
    admin.send(port, prefs, 404, "PUT", {"kind": "artist", "target": "missing"})
    pref = admin.send(port, prefs, 200, "PUT", {"kind": "track", "target": "c1"})
    assert compare(prefs) == [pref]
    admin.send(port, prefs + "/" + pref["id"], 204, "DELETE")
    assert compare(prefs) == []
    for i, track in enumerate(["c1", "c1", "c2"]):
        event = {"event_id": f"synthetic-event-{i}", "track_id": track}
        for _ in range(2):
            admin.send(port, "history", 204, "POST", event)
            admin.send(port, "history/skips", 204, "POST", event)
    sql("""INSERT INTO artists (id,name,provider,source_id,created_at,updated_at,genres_json)
      VALUES ('sample','Synthetic','test','sample',now(),now(),'["Rock","Äther"]');
      INSERT INTO releases(id,title,artist_id,provider,source_id,created_at,updated_at)
      VALUES ('release','Test','sample','test','sample',now(),now());
      UPDATE tracks SET artist_id='sample',release_id='release' WHERE id IN ('c1','c2')""")
    assert compare("library/genres")
    from library_flow import check_library
    from artwork_flow import check_artwork

    check_artwork(port, admin, reader)

    check_library(port, go, sql, admin)
    assert compare("library/artists/sample/top-tracks?limit=1")[0]["play_count"] == 2
    for period in ("week", "month", "year", "all"):
        route = "history/stats?period=" + period + "&tz=Europe%2FBerlin"
        stats = admin.send(port, route)
        other = admin.send(go, route)
        for obj in (stats, other):
            assert obj.pop("to")
            assert (obj.pop("from") is None) == (period == "all")
        assert stats == other, [key for key in stats if stats[key] != other.get(key)]
        assert stats["totals"]["plays"] == 3
    admin.send(port, "history/stats?tz=NotAZone", 400)
    assert compare("history")[0]["id"] == "c2"
    assert compare("history?sort=frequent")[0]["play_count"] == 2
    assert reader.send(port, "history") == []
    assert sql("SELECT sum(skip_count) FROM track_skips") == b"3"
    admin.send(port, "history?sort=unknown", 400)
    admin.send(port, "history", 204, "DELETE")
    assert compare("history") == []
    assert sql("SELECT count(*) FROM track_skips") == b"0"
    path = "playback/handoff"
    assert compare(path) is None
    data = {
        "queue_ids": ["c1", "c2", "c1"],
        "queue_index": 1,
        "position_seconds": 90.5,
        "repeat_mode": "queue",
        "source_name": " Synthetic ",
    }
    admin.send(port, path, 409, "POST", dict(data, queue_ids=["c1", "missing"]))
    admin.send(port, path, 400, "POST", dict(data, queue_index=-1))
    first = admin.send(port, path, 200, "POST", data)
    assert first["source_name"] == "Synthetic" and first["queue"] is None
    assert reader.send(port, path) is None
    value = compare(path)
    assert [t["id"] for t in value["queue"]] == data["queue_ids"]
    assert abs(value["position_seconds"] - 61.752) < 0.0001
    second = admin.send(port, path, 200, "POST", data)
    admin.send(port, path, 409, "DELETE", {"id": first["id"]})
    admin.send(port, path, 204, "DELETE", {"id": second["id"]})
    assert compare(path) is None
    sql(
        "DELETE FROM releases WHERE id='release'; DELETE FROM artists WHERE id='sample'"
    )
    print("history, preferences and playback handoff passed")
