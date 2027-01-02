"""Cross-check native and Go session behavior in replay.sh's disposable cluster."""

import hashlib
import http.client
from http.cookies import SimpleCookie
import json
import os
from pathlib import Path
import secrets
import socket
import shutil
import subprocess
import time

root = Path(os.environ["YTMDL_TEST_ROOT"])
assert root.resolve() == Path.cwd() and (root / "db/postmaster.pid").exists()
go = int(os.environ["YTMDL_GO_UPSTREAM"].split(":")[1])


class Browser:
    def __init__(self):
        self.jar = {}

    def send(self, port, path, status=200, method="GET", body=None, csrf=True):
        headers = {"User-Agent": "synthetic-client"}
        if self.jar:
            headers["Cookie"] = "; ".join(k + "=" + v for k, v in self.jar.items())
        if csrf and "ytmdl_csrf" in self.jar:
            headers["X-CSRF-Token"] = self.jar["ytmdl_csrf"]
        if body is not None:
            headers["Content-Type"] = "application/json"
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=15)
        try:
            c.request(
                method,
                "/api/v1/" + path,
                json.dumps(body) if body is not None else None,
                headers,
            )
            r = c.getresponse()
            raw = r.read()
            assert r.status == status, (method, path.split("/")[0], status, r.status)
            for value in r.headers.get_all("Set-Cookie", []):
                for name, cookie in SimpleCookie(value).items():
                    assert cookie["path"] == "/" and cookie["samesite"].lower() == "lax"
                    if name == "ytmdl_session":
                        assert cookie["httponly"]
                    if cookie.value:
                        self.jar[name] = cookie.value
                    else:
                        self.jar.pop(name, None)
            if status == 429:
                assert 1 <= int(r.headers["Retry-After"]) <= 300
            if status == 204:
                assert not raw
                return None
            data = json.loads(raw)
            if status >= 400:
                assert data["error"]["request_id"] == r.headers["X-Request-ID"]
                return data["error"]["code"]
            self.meta = data.get("meta")
            return data["data"]
        finally:
            c.close()


def sql(statement):
    return subprocess.check_output(
        [
            "psql",
            "-XAtq",
            "-v",
            "ON_ERROR_STOP=1",
            "-h",
            str(root),
            "-d",
            "postgres",
            "-c",
            statement,
        ],
        stderr=subprocess.DEVNULL,
    ).strip()


def check_duplicate_trash(port, admin, reader, restore_port):
    route = "library/duplicates"
    folder = root / "library" / "repeat"
    folder.mkdir()
    for name in ("best.flac", "best.txt", "other.flac", "other.txt", "placement.flac"):
        (folder / name).write_bytes(b"fixture")
    sql("""INSERT INTO tracks(id,title,identity_key,created_at,updated_at)
       SELECT id,'Repeated',id,now(),now() FROM unnest(ARRAY['r-best','r-other']) id;
       INSERT INTO files(id,track_id,path,created_at,updated_at) VALUES
       ('r-best-file','r-best','repeat/best.flac',now(),now()),('r-other-file','r-other','repeat/other.flac',now(),now());
       INSERT INTO releases(id,title,provider,source_id,created_at,updated_at) VALUES ('r-album','Test','dummy','r-album',now(),now());
       INSERT INTO track_placements(id,track_id,release_id,path,created_at,updated_at)
       VALUES ('r-placement','r-other','r-album','repeat/placement.flac',now(),now())""")
    group = admin.send(port, route)[0]
    review = dict(
        group_key=group["key"],
        fingerprint=group["fingerprint"],
        outcome="preferred",
        preferred_track_id="r-best",
    )
    payload = dict(review, remove_track_ids=["r-other"], confirmed=True)
    reader.send(port, route + "/remove", 403, "POST", payload)
    admin.send(port, route + "/remove", 400, "POST", payload)
    admin.send(port, route + "/review", 204, "POST", review)
    admin.send(port, route + "/remove", 400, "POST", dict(payload, confirmed=False))
    admin.send(
        port, route + "/remove", 400, "POST", dict(payload, remove_track_ids=["r-best"])
    )
    admin.send(
        port, route + "/remove", 409, "POST", dict(payload, fingerprint="0" * 64)
    )
    sql("""INSERT INTO jobs(id,type,status,paused,label,priority,target_id,created_at,updated_at)
        VALUES ('busy-repeat','track','queued',true,'Synthetic',1,'r-other',now(),now())""")
    admin.send(port, route + "/remove", 409, "POST", payload)
    sql("DELETE FROM jobs WHERE id='busy-repeat'")
    sql("""INSERT INTO tracks(id,title,identity_key,created_at,updated_at) VALUES ('r-shared','Another','r-shared',now(),now());
        INSERT INTO files(id,track_id,path,created_at,updated_at) VALUES ('r-shared-file','r-shared','repeat/other.opus',now(),now())""")
    (folder / "other.opus").write_bytes(b"fixture")
    other = folder / "other.flac"
    other.unlink()
    other.symlink_to(folder / "best.flac")
    admin.send(port, route + "/remove", 502, "POST", payload)
    other.unlink()
    other.write_bytes(b"fixture")
    assert admin.send(port, route + "/remove", 200, "POST", payload) == {
        "deleted_track_ids": ["r-other"]
    }
    assert sorted(f.name for f in folder.iterdir()) == [
        "best.flac",
        "best.txt",
        "other.opus",
        "other.txt",
    ]
    key = sql("SELECT id FROM library_trash WHERE track_id='r-other'").decode()
    admin.send(restore_port, "library/trash/" + key + "/restore", 204, "POST")
    assert (folder / "other.txt").read_bytes() == b"fixture"
    assert (folder / "placement.flac").read_bytes() == b"fixture"
    assert sql("SELECT count(*) FROM track_placements WHERE id='r-placement'") == b"1"
    sql(
        "DELETE FROM files WHERE track_id IN ('r-best','r-other','r-shared'); DELETE FROM tracks WHERE id IN ('r-best','r-other','r-shared');DELETE FROM releases WHERE id='r-album'"
    )
    shutil.rmtree(folder)
    print("reviewed duplicate trash, sidecars and secondary placements passed")


def check_restore(port, admin, reader):
    route = "library/trash/restore-test/restore"
    reader.send(port, route, 403, "POST")
    admin.send(port, route, 403, "POST", csrf=False)
    admin.send(port, route, 404, "POST")
    base = root / "library"
    folder = base / ".ytmdl-trash" / "songs" / ("b" * 32)
    folder.mkdir(parents=True)
    moves = []
    for i, ext in enumerate(["flac", "txt"]):
        file = folder / f"{i:03}.{ext}"
        file.write_bytes(b"synthetic")
        moves.append(
            dict(
                original="restore/track." + ext,
                stored=str(file.relative_to(base)),
                size=file.stat().st_size,
                mtime_ns=file.stat().st_mtime_ns,
            )
        )
    payload = (root / "trash_payload.sql").read_text().replace("$1", "'r-song'")
    sql(f"""BEGIN;
      INSERT INTO tracks(id,title,identity_key,created_at,updated_at)
       SELECT id,'Fixture',id,now(),now() FROM unnest(ARRAY['r-first','r-song','r-last']) id;
      INSERT INTO files(id,track_id,path,created_at,updated_at) VALUES ('r-file','r-song','restore/track.flac',now(),now());
      INSERT INTO playlists(id,user_id,name,created_at,updated_at)
        SELECT 'r-list',id,'Fixture',now(),now() FROM users WHERE username='reader';
      INSERT INTO playlist_tracks VALUES ('r-list','r-first',1,now()),('r-list','r-song',2,now()),('r-list','r-last',3,now());
      INSERT INTO favorite_tracks SELECT id,'r-song',now() FROM users WHERE username='reader';
      INSERT INTO library_trash(id,track_id,title,state,payload,moves)
        SELECT 'restore-test','r-song',title,'ready',doc,'{json.dumps(moves)}' FROM ({payload}) snap(title,doc);
      COMMIT;""")
    admin.send(port, route, 409, "POST")
    recovery = "library/trash/recover"
    reader.send(port, recovery, 403, "POST")
    admin.send(port, recovery, 403, "POST", csrf=False)
    sql("UPDATE library_trash SET state='preparing' WHERE id='restore-test'")
    destination = base / "restore"
    destination.mkdir()
    os.link(folder / "000.flac", destination / "track.flac")
    admin.send(port, recovery, 204, "POST")
    assert sql("SELECT count(*) FROM library_trash WHERE id='restore-test'") == b"0"
    assert (destination / "track.txt").read_bytes() == b"synthetic"
    assert not (folder / "000.flac").exists()
    sql(f"""INSERT INTO library_trash(id,track_id,title,state,payload,moves)
        SELECT 'restore-test','r-song',title,'restoring',doc,'{json.dumps(moves)}' FROM ({payload}) snap(title,doc)""")
    sql("""DELETE FROM files WHERE id='r-file';DELETE FROM tracks WHERE id='r-song';
        UPDATE playlist_tracks SET position=2 WHERE playlist_id='r-list' AND track_id='r-first';
        UPDATE playlist_tracks SET position=1 WHERE playlist_id='r-list' AND track_id='r-last'""")
    admin.send(port, recovery, 204, "POST")
    admin.send(port, recovery, 204, "POST")
    assert sql("SELECT state FROM library_trash WHERE id='restore-test'") == b"ready"
    assert (folder / "000.flac").exists() and not (destination / "track.flac").exists()
    text = destination / "track.txt"
    text.write_bytes(b"existing")
    admin.send(port, route, 409, "POST")
    assert (
        text.read_bytes() == b"existing" and not (destination / "track.flac").exists()
    )
    assert sql("SELECT count(*) FROM tracks WHERE id='r-song'") == b"0"
    text.unlink()
    admin.send(port, route, 204, "POST")
    assert (
        text.read_bytes() == b"synthetic"
        and (destination / "track.flac").read_bytes() == b"synthetic"
    )
    assert (
        sql(
            "SELECT string_agg(track_id,',' ORDER BY position) FROM playlist_tracks WHERE playlist_id='r-list'"
        )
        == b"r-song,r-last,r-first"
    )
    assert sql("SELECT count(*) FROM favorite_tracks WHERE track_id='r-song'") == b"1"
    assert sql("SELECT count(*) FROM files WHERE id='r-file'") == b"1"
    admin.send(port, route, 404, "POST")
    sql(
        "DELETE FROM playlists WHERE id='r-list'; DELETE FROM files WHERE id='r-file';DELETE FROM tracks WHERE id IN ('r-song','r-first','r-last')"
    )
    folder.rmdir()
    shutil.rmtree(destination)
    print("trash restore, collision rollback, favorite and playlist anchors passed")


def check_purge(port, admin, reader):
    route = "library/trash/purge-test/purge"
    confirm = {"confirmed": True}
    reader.send(port, route, 403, "POST", confirm)
    admin.send(port, route, 403, "POST", confirm, csrf=False)
    admin.send(port, route, 400, "POST", {"confirmed": False})
    admin.send(port, route, 404, "POST", confirm)
    base = root / "library"
    folder = base / ".ytmdl-trash" / "songs" / ("a" * 32)
    folder.mkdir(parents=True)
    file = folder / "000.flac"
    sidecar = folder / "001.txt"
    file.write_bytes(b"synthetic")
    sidecar.write_bytes(b"fixture")

    def move(p):
        return dict(
            stored=str(p.relative_to(base)),
            size=p.stat().st_size,
            mtime_ns=p.stat().st_mtime_ns,
        )

    moves = [move(file), move(sidecar)]
    sql(f"""INSERT INTO library_trash(id,track_id,title,state,payload,moves)
        VALUES ('purge-test','purge-song','Fixture','restoring','{{}}','{json.dumps(moves)}')""")
    admin.send(port, route, 409, "POST", confirm)
    sql("UPDATE library_trash SET state='ready' WHERE id='purge-test'")
    sidecar.write_bytes(b"changed after snapshot")
    admin.send(port, route, 502, "POST", confirm)
    assert file.read_bytes() == b"synthetic"
    assert sql("SELECT state FROM library_trash WHERE id='purge-test'") == b"ready"
    moves[1] = move(sidecar)
    sql(
        f"""UPDATE library_trash SET moves='{json.dumps(moves)}' WHERE id='purge-test'"""
    )
    moved = folder.with_name("hidden")
    folder.rename(moved)
    folder.symlink_to(moved)
    admin.send(port, route, 502, "POST", confirm)
    folder.unlink()
    moved.rename(folder)
    assert file.exists() and sidecar.exists()
    sql("UPDATE library_trash SET state='purging' WHERE id='purge-test'")
    file.unlink()
    admin.send(port, route, 204, "POST", confirm)
    assert not sidecar.exists()
    admin.send(port, route, 404, "POST", confirm)
    folder.rmdir()
    print("confirmed trash purge, changed files, symlinks and restart passed")


def check_audits(port, admin, reader):
    route = "library/audits"
    reader.send(port, route, 403, "POST", {})
    admin.send(port, route, 403, "POST", {}, csrf=False)
    admin.send(port, route + "/unknown/cancel", 404, "POST")
    sql(
        "INSERT INTO library_audit_runs(id,mode,status) VALUES ('busy-audit','quick','running')"
    )
    admin.send(port, route, 409, "POST", {})
    assert admin.send(port, route + "/busy-audit/cancel", 200, "POST") == {
        "status": "cancelled"
    }
    sql("DELETE FROM library_audit_runs WHERE id='busy-audit'")

    def execute(server, mode):
        run = admin.send(server, route, 202, "POST", dict(mode=mode))
        assert run["status"] == "running" and run["mode"] == mode
        key = run["id"]
        url = route + "/" + key
        for _ in range(250):
            current = admin.send(server, url)
            if current["status"] != "running":
                break
            time.sleep(0.04)
        assert current["status"] == "completed", current["status"]
        rows = admin.send(server, url + "/findings?limit=100")
        assert len(rows) == current["findings_count"]
        sql(f"DELETE FROM library_audit_runs WHERE id='{key}'")
        return (
            current["scanned"],
            current["total"],
            sorted(
                (
                    r["finding_code"],
                    r["relative_path"],
                    r.get("track_id", ""),
                    r["severity"],
                    r["evidence"].get("expected_path", ""),
                )
                for r in rows
            ),
        )

    for mode in ("quick", "deep"):
        expected = execute(go, mode)
        actual = execute(port, mode)
        assert actual == expected, (
            set(actual[2]) - set(expected[2]),
            set(expected[2]) - set(actual[2]),
            actual[:2],
            expected[:2],
        )
    run = admin.send(port, route, 202, "POST", dict(mode="deep"))
    url = route + "/" + run["id"]
    admin.send(port, url + "/cancel", 200, "POST")
    time.sleep(0.3)
    assert admin.send(port, url)["status"] == "cancelled"
    assert not admin.send(port, url + "/findings")
    sql("DELETE FROM library_audit_runs WHERE status='cancelled'")
    print("quick and deep audit comparison and cancellation passed")


def check_lyrics_refresh(port, reader):
    folder = root / "library" / "refresh"
    folder.mkdir()
    audio = folder / "sample.opus"
    audio.write_bytes(b"fixture")
    sql("""INSERT INTO tracks(id,title,identity_key,artists_json,album,duration_ms,created_at,updated_at)
        VALUES ('refresh','timed','refresh','["Test & Test"]','Dummy',11500,now(),now());
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        VALUES ('refresh','refresh','refresh/sample.opus',now(),now())""")
    base = "library/tracks/refresh/lyrics"
    route = base + "/refresh"
    reader.send(port, route, 403, "POST", csrf=False)
    reader.send(port, "library/tracks/missing/lyrics/refresh", 404, "POST")

    def lookup(title, status=200):
        sql(f"UPDATE tracks SET title='{title}',updated_at=now() WHERE id='refresh'")
        return reader.send(port, route, status, "POST")

    result = lookup("timed")
    assert (
        result["synced"]
        and result["state"] == "available_synced"
        and result["provider"] == "lrclib"
    )
    assert (
        sql("SELECT body FROM track_lyrics_search WHERE track_id='refresh'")
        == b"Fixture"
    )
    audio.with_suffix(".lrc").write_text("Local edit")
    assert lookup("error")["content"] == "Local edit"
    audio.with_suffix(".lrc").unlink()
    result = lookup("retry")
    assert not result["synced"] and result["content"] == "Plain fixture"
    audio.with_suffix(".txt").unlink()
    assert lookup("instrumental")["state"] == "instrumental"
    assert lookup("missing")["state"] == "not_found"
    lookup("error", 502)
    lookup("limited", 429)
    assert sql("SELECT lyrics_state FROM tracks WHERE id='refresh'") == b"not_found"
    backfill = "library/lyrics/backfill"
    assert reader.send(port, backfill) == {"status": "idle"}
    reader.send(port, backfill, 403, "POST", csrf=False)
    sql(
        "UPDATE tracks SET lyrics_checked_at=NULL,created_at='2000-01-01' WHERE id='refresh'"
    )

    def run(status):
        initial = reader.send(port, backfill, 202, "POST")
        assert initial["status"] == "running"
        reader.send(port, backfill, 409, "POST")
        for _ in range(120):
            result = reader.send(port, backfill)
            if result["status"] != "running":
                break
            time.sleep(0.05)
        assert result["status"] == status and result["finished_at"]
        return result

    failed = run("failed")
    assert failed["processed"] == 1 and failed["remaining"] == failed["candidates"] - 1
    sql("UPDATE tracks SET title='timed' WHERE id='refresh'")
    completed = run("completed")
    assert (
        completed["synced"] >= 1 and completed["processed"] == completed["candidates"]
    )
    audio.with_suffix(".lrc").unlink()
    assert list(folder.iterdir()) == [audio]
    sql("DELETE FROM files WHERE id='refresh'; DELETE FROM tracks WHERE id='refresh'")
    shutil.rmtree(folder)
    print("loopback text lookup, local edits, album retry and rate limiting passed")


def check_sync(port, admin, reader):
    route = "subscriptions/native-sync"
    sync = route + "/sync"
    admin.send(port, "subscriptions/absent/sync", 404, "POST")
    sql("""INSERT INTO artist_subscriptions
        (id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,enabled,auto_download,release_filter)
        VALUES ('native-sync','deezer','41','Fixture',now()+interval '1 day',now(),now(),true,true,'{"albums":true}');
        INSERT INTO jobs(id,type,status,label,priority,metadata_provider,target_id,created_at,updated_at)
        VALUES ('sync-old','release','failed','Synthetic',1,'deezer','7',now(),now());
        INSERT INTO job_items(id,job_id,position,status,track_json,error_code,created_at,updated_at)
        VALUES ('sync-old-1','sync-old',1,'failed','{"source_id":"12"}','MATCH_FAILED',now(),now());
        CREATE FUNCTION cancel_sync() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            UPDATE jobs SET status='cancelled' WHERE id=NEW.id;
            RETURN NEW;
        END $$;
        CREATE TRIGGER cancel_sync AFTER INSERT ON jobs FOR EACH ROW EXECUTE FUNCTION cancel_sync()""")
    reader.send(port, sync, 403, "POST")
    admin.send(port, sync, 403, "POST", csrf=False)
    assert admin.send(port, sync, 202, "POST")["syncing"]
    admin.send(port, sync, 409, "POST")
    assert reader.send(port, route)["subscription"]["syncing"]
    for _ in range(120):
        detail = reader.send(port, route)
        if not detail["subscription"]["syncing"]:
            break
        time.sleep(0.05)
    result = detail["last_result"]
    assert result["status"] == "success" and result["releases_seen"] == 1, result
    assert result["tracks_seen"] == 3 and result["unmatched_tracks"] == 1
    assert (
        result["new_tracks"] == 2
        and result["queued_tracks"] == 2
        and result["new_releases"] == 1
    )
    assert (
        sql(
            "SELECT count(*) FROM jobs WHERE target_id='7' AND options_json->>'origin'='subscription' AND status='cancelled'"
        )
        == b"1"
    )
    assert (
        sql(
            "SELECT next_sync_at>now() FROM artist_subscriptions WHERE id='native-sync'"
        )
        == b"t"
    )
    sql("""DROP TRIGGER cancel_sync ON jobs; DROP FUNCTION cancel_sync();
        DELETE FROM jobs WHERE target_id='7' AND (options_json->>'origin'='subscription' OR id='sync-old')""")
    admin.send(port, route, 204, "DELETE")
    print(
        "native subscription sync, concurrent claim, retry cooldown and release admission passed"
    )


def check_completion(port, admin, reader):
    route = "library/complete-releases"
    scan = route + "/scan"
    apply = route + "/apply"
    assert reader.send(port, route) == reader.send(go, route)
    reader.send(port, scan, 403, "POST")
    admin.send(port, scan, 403, "POST", csrf=False)
    admin.send(port, apply, 400, "POST")
    admin.send(port, scan, 400, "DELETE")
    folder = root / "library" / "completion"
    folder.mkdir()
    for title in ("first", "second", "third"):
        (folder / f"{title}.flac").write_bytes(b"fixture")
    sql("""INSERT INTO releases(id,title,provider,source_id,created_at,updated_at)
        VALUES ('comp-a','Album','deezer','7',now(),now()), ('comp-b','Other','fixture','no-source',now(),now());
        INSERT INTO tracks(id,title,release_id,artists_json,identity_key,duration_ms,created_at,updated_at)
        VALUES ('comp-1','First','comp-b','["Example"]','example'||chr(31)||'first'||chr(31),15000,now(),now()),
        ('comp-2','Second','comp-a','["Other"]','other'||chr(31)||'second'||chr(31),20000,now(),now()),
        ('comp-3','Third','comp-b','["Example"]','example'||chr(31)||'third'||chr(31),25000,now(),now());
        INSERT INTO files(id,track_id,path,size_bytes,duration_ms,created_at,updated_at) VALUES
        ('comp-1','comp-1','completion/first.flac',7,15000,now(),now()),
        ('comp-2','comp-2','completion/second.flac',7,20000,now(),now()),
        ('comp-3','comp-3','completion/third.flac',7,50000,now(),now())""")
    assert admin.send(port, scan, 202, "POST")["state"] == "scanning"
    assert admin.send(port, scan, 200, "DELETE")["state"] == "cancelled"
    assert admin.send(port, scan, 202, "POST")["state"] == "scanning"
    admin.send(port, scan, 409, "POST")
    for _ in range(120):
        status = reader.send(port, route)
        if status["state"] != "scanning":
            break
        time.sleep(0.05)
    assert status["state"] == "scanned" and "expires_at" in status
    result = status["result"]
    assert (
        result["copies"] == 1
        and result["held_tracks"] == 1
        and result["unknown_tracks"] == 1
    ), result
    assert result["bytes"] == 7 and result["releases"][0]["release_id"] == "comp-a"
    sql("""CREATE FUNCTION cancel_copies() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            UPDATE jobs SET status='cancelled' WHERE id=NEW.id;
            RETURN NEW;
        END $$;
        CREATE TRIGGER cancel_copies AFTER INSERT ON jobs FOR EACH ROW EXECUTE FUNCTION cancel_copies()""")
    reader.send(port, apply, 403, "POST")
    summary = admin.send(port, apply, 200, "POST")
    assert summary == dict(
        queued_jobs=1, already_queued=0, failed_jobs=0, copies=1, bytes=7
    )
    assert (
        sql(
            "SELECT count(*) FROM jobs WHERE target_id='7' AND type='release' AND options_json->>'copies_only'='true' AND status='cancelled'"
        )
        == b"1"
    )
    admin.send(port, apply, 409, "POST")
    sql("""DROP TRIGGER cancel_copies ON jobs; DROP FUNCTION cancel_copies();
    DELETE FROM jobs WHERE target_id='7' AND options_json->>'copies_only'='true';
    DELETE FROM files WHERE id LIKE 'comp-%'; DELETE FROM tracks WHERE id LIKE 'comp-%'; DELETE FROM releases WHERE id LIKE 'comp-%'""")
    shutil.rmtree(folder)
    print(
        "release review, cancellation, duration guards and copies-only admission passed"
    )


def check_deletion(port, admin, reader):
    folder = root / "library" / "deletion"
    folder.mkdir()
    for file in (
        "song.opus",
        "song.lrc",
        "song.flac",
        "cover.png",
        "keep.txt",
        "extra.opus",
        "album.flac",
        "album.txt",
    ):
        (folder / file).write_bytes(b"fixture")
    sql("""INSERT INTO releases(id,title,provider,source_id,created_at,updated_at) VALUES ('del-album','Test','dummy','del-src',now(),now());
        INSERT INTO tracks(id,title,identity_key,created_at,updated_at)
        SELECT 'del-'||i,'Synthetic','del-'||i,now(),now() FROM generate_series(1,3) i;
        UPDATE tracks SET release_id='del-album' WHERE id='del-3';
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        VALUES ('del-1','del-1','deletion/song.opus',now(),now()), ('del-2','del-2','deletion/song.flac',now(),now()), ('del-3','del-3','deletion/album.flac',now(),now());
        INSERT INTO track_placements(id,track_id,release_id,path,created_at,updated_at)
        VALUES ('del-placement','del-2','del-album','deletion/extra.opus',now(),now());
        INSERT INTO jobs(id,type,status,paused,label,priority,target_id,created_at,updated_at)
        VALUES ('busy-del','track','queued',true,'Synthetic',1,'del-1',now(),now())""")
    song = "library/tracks/del-1"
    album = "library/releases/del-album"
    reader.send(port, song, 403, "DELETE")
    admin.send(port, album, 403, "DELETE", csrf=False)
    admin.send(port, song, 409, "DELETE")
    sql("UPDATE jobs SET type='release',target_id='del-src' WHERE id='busy-del'")
    admin.send(port, album, 409, "DELETE")
    sql("DELETE FROM jobs WHERE id='busy-del'")
    assert admin.send(port, song, 200, "DELETE") == {"ok": True}
    assert not (folder / "song.opus").exists() and (folder / "song.lrc").exists()
    (folder / "extra.opus").unlink()
    (folder / "extra.opus").symlink_to(folder / "song.flac")
    admin.send(port, album, 502, "DELETE")
    assert sql("SELECT count(*) FROM tracks WHERE id='del-3'") == b"1"
    assert (folder / "album.flac").exists() and not list(folder.glob(".ytmdl-*.delete"))
    (folder / "extra.opus").unlink()
    (folder / "extra.opus").write_bytes(b"fixture")
    assert admin.send(port, album, 200, "DELETE") == {"ok": True}
    assert sorted(f.name for f in folder.iterdir()) == [
        "cover.png",
        "keep.txt",
        "song.flac",
        "song.lrc",
    ]
    assert sql("SELECT count(*) FROM track_placements WHERE id='del-placement'") == b"0"
    assert sql("SELECT count(*) FROM releases WHERE id='del-album'") == b"0"
    admin.send(port, "library/tracks/del-2", 200, "DELETE")
    assert sorted(f.name for f in folder.iterdir()) == ["cover.png", "keep.txt"]
    shutil.rmtree(folder)
    print(
        "track and release deletion, active jobs, shared sidecars and placements passed"
    )


def check_scan(port, admin, reader):
    assert shutil.which("ffprobe") and shutil.which("ffmpeg")
    folder = root / "library" / "scan"
    folder.mkdir()
    for name in ("broken.mp3", "extra.mp3", ".skip.mp3"):
        (folder / name).write_bytes(b"fixture")
    (folder / ".ytmdl-trash").mkdir()
    (folder / ".ytmdl-trash" / "skip.mp3").write_bytes(b"fixture")
    subprocess.run(
        [
            "ffmpeg",
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=mono",
            "-t",
            "1",
            str(folder / "silent.flac"),
        ],
        check=True,
    )
    subprocess.run(
        [
            "ffmpeg",
            "-v",
            "error",
            "-nostdin",
            "-i",
            str(folder / "silent.flac"),
            "-metadata",
            "title=Mismatch",
            "-metadata",
            "artist=Sample",
            "-c:a",
            "libopus",
            str(folder / "tags.opus"),
        ],
        check=True,
    )
    for name in ("copy1.flac", "copy2.flac"):
        shutil.copyfile(folder / "silent.flac", folder / name)
    sql("""INSERT INTO tracks(id,title,identity_key,created_at,updated_at,artists_json)
        SELECT 'scan-'||i,'Synthetic','scan-'||i,now(),now(),'["Sample"]' FROM generate_series(1,5) i;
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        VALUES ('scan-1','scan-1','scan/silent.flac',now(),now()),
        ('scan-4','scan-4','scan/tags.opus',now(),now()),('scan-5','scan-5','scan/copy1.flac',now(),now()),
        ('scan-6','scan-5','scan/copy2.flac',now(),now()),
        ('scan-2','scan-2','scan/broken.mp3',now(),now()),('scan-3','scan-3','scan/missing.flac',now(),now())""")
    if port != go:
        check_audits(port, admin, reader)
    path = "library/tracks/scan-1/loudness"
    reader.send(port, path, 403, "POST", csrf=False)
    actual = reader.send(port, path, 200, "POST")
    assert actual == {"gain_db": 0, "integrated_lufs": -99, "true_peak_db": -99}
    assert reader.send(go, path, 200, "POST") == actual
    sql("UPDATE track_loudness SET gain_db=3 WHERE track_id='scan-1'")
    assert reader.send(port, path, 200, "POST")["gain_db"] == 3
    silent = folder / "silent.flac"
    stamp = silent.stat().st_mtime_ns + 2000000000
    os.utime(silent, ns=(stamp, stamp))
    assert reader.send(port, path, 200, "POST") == actual
    reader.send(port, "library/tracks/scan-2/loudness", 400, "POST")
    reader.send(port, "library/tracks/scan-3/loudness", 404, "POST")
    reader.send(port, "library/tracks/missing/loudness", 404, "POST")
    sql("UPDATE tracks SET duration_ms=3600001 WHERE id='scan-1'")
    reader.send(port, path, 400, "POST")
    sql("UPDATE tracks SET duration_ms=0 WHERE id='scan-1'")
    route = "library/scan"
    admin.send(port, route + "?limit=0", 400)
    admin.send(port, route, 403, "POST", csrf=False)
    assert admin.send(port, route) == admin.send(go, route)

    def scan(server):
        result = admin.send(server, route, 200, "POST")
        for field in ("id", "started_at", "finished_at", "duration_ms"):
            result.pop(field)
        result["issues"].sort(key=lambda row: row["path"])
        for row in result["issues"]:
            row.pop("id")
        return result

    expected = scan(go)
    actual = scan(port)
    assert actual["summary"] == expected["summary"], (
        actual["summary"],
        expected["summary"],
    )
    assert actual == expected
    assert actual["summary"]["healthy"] == 1
    assert actual["summary"]["duplicate_files"] == 2
    assert actual["summary"]["metadata_mismatches"] == 1
    assert len(reader.send(port, route + "?limit=1&offset=1")["issues"]) == 1
    entries = admin.send(port, route + "?status=orphan_file")["issues"]
    assert len(entries) == 1
    delete = route + "/issues/" + entries[0]["id"]
    reader.send(port, delete, 403, "DELETE")
    if port != go:
        (folder / "extra.mp3").write_bytes(b"modified")
        admin.send(port, delete, 409, "DELETE")
        scan(port)
        delete = (
            route
            + "/issues/"
            + admin.send(port, route + "?status=orphan_file")["issues"][0]["id"]
        )
    assert admin.send(port, delete, 200, "DELETE") == {"ok": True}
    assert not (folder / "extra.mp3").exists()
    assert admin.send(port, "library/stats")["healthy_count"] == 1

    def packets(file):
        return subprocess.check_output(
            [
                "ffmpeg",
                "-v",
                "error",
                "-nostdin",
                "-i",
                str(file),
                "-map",
                "0:a:0",
                "-c:a",
                "copy",
                "-f",
                "hash",
                "-hash",
                "sha256",
                "-",
            ]
        )

    def retag(i, status=200, **opts):
        return reader.send(
            port, f"library/tracks/scan-{i}/retag", status, "POST", **opts
        )

    retag(1, 403, csrf=False)
    retag(99, 404)
    sql("""INSERT INTO jobs(id,type,status,paused,label,priority,target_id,created_at,updated_at)
        VALUES ('busy-retag','track','queued',true,'Synthetic',1,'scan-1',now(),now())""")
    retag(1, 409)
    sql("DELETE FROM jobs WHERE id='busy-retag'")
    if port != go:
        retag(2, 400)
        retag(3, 404)
        orig = (folder / "copy1.flac").read_bytes()
        other = folder / "copy2.flac"
        other.unlink()
        other.symlink_to(silent)
        retag(5, 404)
        assert orig == (folder / "copy1.flac").read_bytes()
        assert not list(folder.glob(".ytmdl-*.tmp*"))
        other.unlink()
        shutil.copyfile(silent, other)
    sql("""UPDATE tracks SET album_artist='Various Artists',artists_json='["Sample","Artist 2"]',album='Fixture',disc_number=2,year=2026,track_number=3,track_total=4 WHERE id LIKE 'scan-%';
    UPDATE files SET source_id='fixture-id' WHERE id LIKE 'scan-%'""")
    for i, file in [(1, silent), (4, folder / "tags.opus")]:
        before = packets(file)
        assert retag(i) == {"ok": True}
        assert packets(file) == before
        info = json.loads(
            subprocess.check_output(
                [
                    "ffprobe",
                    "-v",
                    "error",
                    "-show_entries",
                    "format_tags:stream_tags",
                    "-of",
                    "json",
                    str(file),
                ]
            )
        )
        tags = {
            k.lower(): v
            for entry in [info["format"], *info["streams"]]
            for k, v in entry.get("tags", {}).items()
        }
        assert tags["title"] == "Synthetic" and "Artist 2" in tags["artist"]
        if port != go:
            assert tags["source_id"] == "fixture-id" and tags["compilation"] == "1"
            assert (
                int(sql(f"SELECT size_bytes FROM files WHERE id='scan-{i}'"))
                == file.stat().st_size
            )
    assert not list(folder.glob(".ytmdl-*.tmp*"))
    if port != go:
        check_covers(port, admin, reader, [silent, folder / "tags.opus"], packets)
        check_repairs(port, admin, reader, folder, packets)
    sql(
        "DELETE FROM files WHERE id LIKE 'scan-%'; DELETE FROM tracks WHERE id LIKE 'scan-%'"
    )
    shutil.rmtree(folder)
    print("scan, pagination, status and orphan checks passed")


def check_covers(port, admin, reader, files, packets):
    sql("""INSERT INTO releases(id,title,album_artist,provider,source_id,created_at,updated_at)
    VALUES ('cover-fixture','Pixel','Test Cover','deezer','77',now(),now()),('bad-image','Bad','Test Cover','deezer','7',now(),now());
    UPDATE tracks SET release_id='cover-fixture' WHERE id IN ('scan-1','scan-4')""")
    before = [packets(f) for f in files]
    route = "library/releases/cover-fixture/artwork/"
    batch = {"release_ids": ["missing", "cover-fixture"]}
    reader.send(port, route + "preview", 403, "POST")
    admin.send(port, route + "refresh", 403, "POST", csrf=False)
    admin.send(port, "library/artwork/preview", 400, "POST", {})
    admin.send(port, "library/releases/missing/artwork/preview", 404, "POST")
    assert (
        admin.send(port, "library/releases/bad-image/artwork/refresh", 200, "POST")[
            "status"
        ]
        == "IMAGE_INVALID"
    )
    preview = admin.send(port, route + "preview", 200, "POST")
    assert (
        preview["cover_path"] == "Test Cover/Pixel/cover.jpg"
        and preview["tracks_affected"] == 2
    ), preview
    assert admin.send(port, "library/artwork/preview", 200, "POST", batch) == [preview]
    cover = root / "library" / preview["cover_path"]
    assert not cover.exists()
    cover.parent.mkdir(parents=True)
    cover.write_bytes(b"custom")
    assert admin.send(port, route + "refresh", 200, "POST")["status"] == "FAILED"
    assert cover.read_bytes() == b"custom"
    cover.unlink()
    result = admin.send(port, "library/artwork/refresh", 200, "POST", batch)[0]
    assert result["status"] == "APPLIED" and result["tracks_repaired"] == 2, result
    assert (
        admin.send(port, route + "refresh", 200, "POST")["status"] == "ALREADY_CORRECT"
    )
    assert [packets(f) for f in files] == before
    assert (
        sql(
            "SELECT count(*) FROM tracks WHERE release_id='cover-fixture' AND cover_url LIKE '%/test.jpg'"
        )
        == b"2"
    )
    assert cover.read_bytes().startswith(bytes.fromhex("ffd8ff"))
    sql(
        "UPDATE tracks SET release_id=NULL,cover_url='' WHERE release_id='cover-fixture';DELETE FROM releases WHERE id IN ('cover-fixture','bad-image')"
    )
    shutil.rmtree(cover.parent.parent)
    print(
        "cover preview, existing artwork protection, FLAC and Opus audio packet parity passed"
    )


def check_repairs(port, admin, reader, folder, packets):
    base = folder.parent
    silent = folder / "silent.flac"
    before = packets(silent)
    for name in ("lost.flac", "unregistered.flac"):
        shutil.copyfile(silent, folder / name)
    sql("""INSERT INTO releases(id,title,album_artist,provider,source_id,created_at,updated_at) VALUES ('scan-album','Test','Repair artist','dummy','scan-album',now(),now());
        UPDATE tracks SET release_id='scan-album' WHERE id='scan-4';
        INSERT INTO tracks(id,title,identity_key,created_at,updated_at) VALUES ('scan-new','Synthetic','scan-new',now(),now());
        INSERT INTO library_audit_runs(id,mode,status,started_at,finished_at) VALUES ('repair-run','deep','completed',now(),now());
        INSERT INTO library_audit_findings(id,run_id,finding_code,severity,relative_path,evidence,track_id) VALUES
        ('repair-adopt','repair-run','FILE_UNTRACKED','warning','scan/lost.flac','{"level":"EXACT_CONTENT"}','scan-new'),
        ('repair-tag','repair-run','TAG_MISMATCH','warning','scan/silent.flac','{}','scan-1'),
        ('repair-move','repair-run','PATH_MISMATCH','warning','scan/tags.opus','{}','scan-4'),
        ('repair-quarantine','repair-run','FILE_UNTRACKED','warning','scan/unregistered.flac','{}',NULL),
        ('repair-registered','repair-run','FILE_UNTRACKED','warning','scan/silent.flac','{}',NULL)""")
    route = "library/repairs/apply"

    def payload(key, action):
        return dict(
            confirm=True, actions=[dict(finding_id="repair-" + key, action=action)]
        )

    def run(key, action, success=True):
        result = admin.send(port, route, 200, "POST", payload(key, action))
        assert result["applied"] == int(success) and result["failed"] == int(
            not success
        ), result
        return result

    args = payload("tag", "RESTORE_TAGS")
    reader.send(port, route, 403, "POST", args)
    admin.send(port, route, 403, "POST", args, csrf=False)
    admin.send(port, route, 400, "POST", dict(args, confirm=False))
    run("tag", "RESTORE_TAGS", False)
    previews = admin.send(
        port,
        "library/repairs/preview",
        200,
        "POST",
        dict(
            finding_ids=[
                "repair-" + key
                for key in ["adopt", "tag", "move", "quarantine", "registered"]
            ]
        ),
    )
    run("registered", "QUARANTINE_FILE", False)
    run("tag", "QUARANTINE_FILE", False)
    sql("UPDATE tracks SET title='Updated' WHERE id='scan-1'")
    run("tag", "RESTORE_TAGS")
    assert packets(silent) == before
    run("tag", "RESTORE_TAGS", False)
    run("adopt", "ADOPT_FILE")
    assert sql("SELECT path FROM files WHERE track_id='scan-new'") == b"scan/lost.flac"
    orphan = folder / "unregistered.flac"
    data = orphan.read_bytes()
    orphan.write_bytes(b"changed")
    run("quarantine", "QUARANTINE_FILE", False)
    assert orphan.exists()
    orphan.write_bytes(data)
    assert run("quarantine", "QUARANTINE_FILE")["quarantined"] == 1
    stored = base / ".ytmdl-trash" / "repair-quarantine" / orphan.name
    assert not orphan.exists() and stored.read_bytes() == data
    stored.unlink()
    stored.parent.rmdir()
    target = base / previews[2]["destination_path"]
    target.parent.mkdir(parents=True, exist_ok=True)
    (folder / "tags.lrc").write_bytes(b"fixture")
    side = target.with_suffix(".lrc")
    side.write_bytes(b"occupied")
    run("move", "MOVE_CANONICAL", False)
    assert not target.exists() and side.read_bytes() == b"occupied"
    side.unlink()
    run("move", "MOVE_CANONICAL")
    assert target.exists() and side.read_bytes() == b"fixture"
    assert not (folder / "tags.opus").exists()
    assert (
        sql("SELECT path FROM files WHERE id='scan-4'")
        == str(target.relative_to(base)).encode()
    )
    target.unlink()
    side.unlink()
    sql(
        "DELETE FROM library_audit_runs WHERE id='repair-run'; DELETE FROM files WHERE track_id='scan-new'; DELETE FROM releases WHERE id='scan-album'"
    )
    print("confirmed repair actions, stale evidence and collision rollback passed")


def check_settings(port, admin, reader):
    reader.send(port, "settings", 403, "PUT", {"max_workers": 2})
    admin.send(port, "settings", 403, "PUT", {"max_workers": 2}, csrf=False)
    before = admin.send(go, "settings")
    for patch in [
        {},
        {"schedule_start": "24:00"},
        {"schedule_timezone": "Invalid/Zone"},
        {"rate_limit": "1KiB"},
        {"max_workers": 0},
        {"max_waiting_jobs_per_user": 1001},
        {"subscription_default_release_filter": {}},
        {"match_min_score": 101},
        {"schedule_enabled": True, "schedule_start": "08:00", "schedule_end": "08:00"},
    ]:
        admin.send(port, "settings", 400, "PUT", patch)
    if port != go:
        admin.send(
            port, "settings", 400, "PUT", {"max_workers": 15, "match_min_score": 0}
        )
        assert before == admin.send(go, "settings")
    patch = dict(
        max_workers=2,
        auto_workers=False,
        max_waiting_jobs_per_user=11,
        schedule_start=" 23:00 ",
        schedule_end="01:00",
        schedule_timezone="Europe/Berlin",
        schedule_enabled=False,
        rate_limit=" 2M ",
        match_min_score=95.5,
        subscription_default_auto_download=False,
        subscription_default_priority="urgent",
        subscription_default_release_filter={"albums": True},
        subscription_include_appearances=False,
        complete_releases=False,
        skip_existing=True,
        embed_cover=False,
        write_cover_file=False,
        lyrics_enabled=False,
        lyrics_write_sidecar=False,
        lyrics_genius_enabled=False,
    )
    result = admin.send(port, "settings", 200, "PUT", patch)
    assert result == reader.send(go, "settings")
    assert (
        result["rate_limit"] == "2M"
        and result["subscription_default_priority"] == "very_high"
    )
    assert (
        result["max_waiting_jobs_per_user"] == 11 and result["match_min_score"] == 95.5
    )
    assert sql("SELECT value FROM settings WHERE key='downloads.max_workers'") == b"2"
    assert (
        admin.send(port, "settings", 200, "PUT", {"max_workers": 3})["auto_workers"]
        is False
    )
    print("runtime settings validation and persistence passed")


def check_standalone(admin):
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    env = dict(
        os.environ,
        PORT=str(port),
        YTMDL_RUST_STANDALONE="1",
        YTMDL_RUST_MIGRATE="1",
        YTMDL_GO_UPSTREAM="127.0.0.1:1",
        YTMDL_RUST_DEEZER="http://127.0.0.1:" + os.environ["MOCK_PORT"],
    )
    env.pop("YTMDL_SCHEDULER_UPSTREAM", None)
    proc = subprocess.Popen(["./rust/tests/candidate.sh"], env=env)
    try:
        for _ in range(150):
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                time.sleep(0.03)
        assert admin.send(port, "health?scope=essential")["status"] == "ok"
        admin.send(port, "missing", 404)
        settings = admin.send(port, "settings")
        assert settings["library_path"] == str(root / "library")
        admin.send(port, "settings", 403, "PUT", {"match_min_score": 81}, csrf=False)
        admin.send(port, "settings", 400, "PUT", {"match_min_score": 101})
        assert (
            admin.send(port, "settings", 200, "PUT", {"match_min_score": 81})[
                "match_min_score"
            ]
            == 81
        )
        assert admin.send(port, "settings")["match_min_score"] == 81
        admin.send(
            port,
            "settings",
            200,
            "PUT",
            {"match_min_score": settings["match_min_score"]},
        )
        for path in [
            "auth/me",
            "subscriptions?limit=500",
            "subscriptions?limit=500&offset=500",
            "subscriptions/bench42",
        ]:
            assert admin.send(port, path) == admin.send(go, path), path
        assert admin.send(port, "jobs/summary")["storage_healthy"]
        admin.send(port, "library/stats")
        s = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        s.request(
            "GET",
            "/api/v1/events",
            headers={"Cookie": "; ".join(k + "=" + v for k, v in admin.jar.items())},
        )
        r = s.getresponse()
        assert r.status == 200 and r.readline() == b"retry: 3000\n"
        proc.terminate()
        assert proc.wait(timeout=5) == 0
        r.close()
        s.close()
        print(
            "standalone health, sessions, queue, stats, 1000 subscriptions and SSE shutdown passed"
        )
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()


def check(port):
    admin = Browser()
    assert admin.send(port, "auth/status")["setup_required"]
    if port == go:
        token = next(
            row["setup_token"]
            for row in map(json.loads, (root / "original.log").read_text().splitlines())
            if "setup_token" in row
        )
    else:
        token = (root / "setup").read_text().strip()
    login = dict(username="tester", password=secrets.token_urlsafe(24))
    assert (
        admin.send(port, "auth/setup", 403, "POST", dict(login, setup_token="invalid"))
        == "SETUP_TOKEN_INVALID"
    )
    user = admin.send(port, "auth/setup", 201, "POST", dict(login, setup_token=token))
    assert (
        admin.send(port, "auth/setup", 409, "POST", dict(login, setup_token=token))
        == "SETUP_COMPLETED"
    )
    assert user["role"] == "admin"
    sql(
        "UPDATE sessions SET created_at=timestamp with time zone '2026-01-02 03:04:05.123400+00'"
    )
    assert admin.send(port, "auth/me") == admin.send(go, "auth/me")
    assert admin.send(port, "auth/status") == admin.send(go, "auth/status")
    assert admin.send(port, "profile") == admin.send(go, "profile")
    got, expected = (
        admin.send(port, "profile/sessions"),
        admin.send(go, "profile/sessions"),
    )
    assert got == expected, [k for k in expected[0] if got[0].get(k) != expected[0][k]]
    sql("""INSERT INTO artist_subscriptions
        (id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,include_appearances,download_priority,enabled)
        SELECT 'bench'||i,CASE WHEN i%2=0 THEN 'x' ELSE 'y' END,'src'||i,'Artist '||(i%13),
        now()+interval '1 day',now(),now(),CASE i%3 WHEN 0 THEN true WHEN 1 THEN false ELSE NULL END,i%4,false
        FROM generate_series(1,1000) i""")
    seen = set()
    for query in (
        "?limit=999",
        "?limit=500&offset=500",
        "?offset=1000",
        "?provider=x",
        "?artist_source_id=src7",
        "",
    ):
        path = "subscriptions" + query
        expected = admin.send(go, path)
        meta = admin.meta
        actual = admin.send(port, path)
        assert actual == expected and admin.meta == meta, (
            query,
            len(actual),
            meta,
            admin.meta,
        )
        if query.startswith("?limit="):
            assert len(actual) == 500
            assert not seen.intersection(row["id"] for row in actual)
            seen.update(row["id"] for row in actual)
    assert len(seen) == 1000
    if port != go:
        check_standalone(admin)
        for query, total in [("", 1000), ("provider=x", 500), ("offset=1000", 1000)]:
            admin.send(port, "subscriptions?include_total=1&" + query)
            assert admin.meta["total"] == total
        batch = "subscriptions/batch"
        ids = sorted(seen)
        payload = dict(ids=ids + [ids[0]], patch={"enabled": True})
        admin.send(port, batch, 403, "PATCH", payload, csrf=False)
        admin.send(port, batch, 404, "PATCH", dict(payload, ids=ids + ["absent"]))
        assert sql("SELECT count(*) FROM artist_subscriptions WHERE enabled") == b"0"
        assert admin.send(port, batch, 200, "PATCH", payload) == {"updated": 1000}
        assert sql("SELECT count(*) FROM artist_subscriptions WHERE enabled") == b"1000"
        admin.send(port, batch, 200, "PATCH", dict(payload, patch={"enabled": False}))
        print("subscription totals and atomic 1000-entry selection passed")
    key = "subscriptions/bench2"
    for patch in (
        {
            "auto_download": True,
            "include_appearances": True,
            "download_priority": "urgent",
        },
        {"release_filter": {"eps": True}, "include_appearances": False},
        {"include_appearances": None},
        {"release_filter": {}},
    ):
        updated = admin.send(port, key, 200, "PATCH", patch)
        detail = admin.send(go, key)
        assert detail["subscription"] == updated and detail == admin.send(port, key)
    for patch in ({}, {"download_priority": "other"}, {"include_appearances": 1}):
        admin.send(port, key, 400, "PATCH", patch)
    admin.send(port, "subscriptions/missing", 404)
    admin.send(port, "subscriptions/missing", 404, "PATCH", {"enabled": False})
    portable = admin.send(port, "subscriptions/export")
    expected = admin.send(go, "subscriptions/export")
    assert portable.pop("exported_at") and expected.pop("exported_at")
    assert portable == expected and len(portable["subscriptions"]) == 1000
    assert all("id" not in sub for sub in portable["subscriptions"])
    for query in ("?limit=0", "?offset=-1", "?limit=oops"):
        assert admin.send(port, "subscriptions" + query, 400) == "INVALID_REQUEST"
    sql("DELETE FROM artist_subscriptions WHERE id LIKE 'bench%'")
    device = Browser()
    device.send(port, "auth/status")

    def start():
        return device.send(
            port, "auth/device", 201, "POST", {"device_name": "Synthetic TV"}
        )

    def user_code(grant):
        return {"user_code": grant["user_code"].lower().replace("-", "")}

    def poll(grant, code=200):
        return device.send(
            port,
            "auth/device/poll",
            code,
            "POST",
            {"device_code": grant["device_code"]},
        )

    pending = start()
    assert poll(pending)["status"] == "authorization_pending"
    assert poll(pending)["status"] == "slow_down"
    admin.send(port, "auth/device/deny", 204, "POST", user_code(pending))
    poll(pending, 400)
    approved = start()
    preview = admin.send(port, "auth/device/preview", 200, "POST", user_code(approved))
    assert preview["device_name"] == "Synthetic TV"
    admin.send(port, "auth/device/confirm", 204, "POST", user_code(approved))
    assert poll(approved)["status"] == "authorized"
    poll(approved, 400)
    assert device.send(go, "auth/me") == admin.send(port, "auth/me")
    device.send(go, "auth/logout", 204, "POST")
    device.send(port, "auth/me", 401)
    # Administrative changes must be visible to existing Go clients immediately.
    assert admin.send(port, "users") == admin.send(go, "users")
    own = "users/" + user["id"]
    assert admin.send(port, own, 409, "PATCH", {"enabled": False}) == "LAST_ADMIN"
    assert admin.send(port, own, 409, "DELETE") == "LAST_ADMIN"
    account = dict(username="reader", password=secrets.token_urlsafe(24), role="user")
    created = admin.send(port, "users", 201, "POST", account)
    path = "users/" + created["id"]
    stored = admin.send(go, path)
    if port == go:
        # Go returns its in-memory zero times before reloading the inserted row.
        for key in ("created_at", "updated_at"):
            assert created[key].startswith("0001-01-01")
            created[key] = stored[key]
    assert created == stored
    assert stored == admin.send(port, path)
    assert "password_hash" not in created
    reader = Browser()
    reader.send(go, "auth/status")
    cred = dict(username="reader", password=account["password"])
    reader.send(go, "auth/login", 200, "POST", cred)
    from urllib.parse import urlencode

    token = "A0" * 11
    for status, addresses in [
        (
            200,
            [
                "MPRE_demo",
                "UC_demo",
                "OLAK_test",
                "MPLA_demo",
                "youtube.com/channel/UC_mock",
                "music.youtube.com/browse/MPRE_demo",
                "m.youtube.com/watch?v=demo&list=OLAK_mock",
                "deezer:artist:9",
                "deezer.com/de/album/43",
                "www.deezer.com/track/1",
                "open.spotify.com/intl-de/artist/" + token,
                "spotify:album:" + token,
                "play.spotify.com/track/" + token,
            ],
        ),
        (
            400,
            [
                "",
                "x" * 2049,
                "No address",
                "ftp://deezer.com/track/1",
                "youtu.be/demo",
                "youtube.com/playlist?list=PL_fake",
                "open.spotify.com/track/123",
                "deezer.com/album/1x",
                "https://deezer.com.invalid/track/1",
            ],
        ),
    ]:
        for address in addresses:
            route = "resolve?" + urlencode({"url": address})
            assert reader.send(port, route, status) == reader.send(go, route, status)
    reader.send(port, "users", 403)
    if port != go:
        reader.send(
            port,
            "subscriptions/batch",
            403,
            "PATCH",
            {"ids": ["test"], "patch": {"enabled": True}},
        )
    if port != go:
        essential = "health?scope=essential"
        anon = Browser()
        assert anon.send(port, essential) == anon.send(go, essential)
        assert anon.send(port, "health") == {
            "status": "degraded",
            "checks": {"database": {"ok": True}},
        }
        anon.jar["ytmdl_session"] = "invalid"
        anon.send(port, essential, 401)
        health = admin.send(port, essential)
        reference = admin.send(go, essential)
        for k in ("checks", "status", "features"):
            assert health[k] == reference[k]
        detailed = admin.send(port, "health")
        assert detailed["status"] == "degraded" and detailed["checks"]["yt-dlp"] == {
            "ok": False
        }
        assert (
            detailed["checks"]["ffmpeg"]["ok"] and detailed["checks"]["ffprobe"]["ok"]
        )
        print(
            "health disclosure, invalid session, tool status and feature parity passed"
        )
    if port != go:
        report = reader.send(port, "library/identity-migration")
        assert (
            report["state"] == "incomplete"
            and report["rewritten"] == 1
            and report["held"] == 2
        )
        assert {hold["reason"] for hold in report["holds"]} == {
            "collision",
            "not_derivable",
        }
        assert report["unchanged"] == 202 and report["examined"] == 205
        print("online identity migration, second page and unresolved rows passed")
        naming = reader.send(port, "library/naming-migration")
        assert (
            naming["state"] == "incomplete"
            and naming["moved"] == 3
            and naming["skipped"] == 1
        )
        assert (
            naming["skips"][0]["reason"] == "target_exists"
            and naming["extras_carried"] == 1
        )
        print("legacy naming, interrupted journal, covers and collision passed")
    if port != go:
        status = "storage/status"
        probe = "storage/probe"
        marker = root / "library" / ".ytmdl-storage-id"
        reader.send(port, status, 403)
        admin.send(port, probe, 403, "POST", csrf=False)
        assert admin.send(port, status)["library"]["status"] == "guard_missing"
        marker.write_text("wrong")
        assert (
            admin.send(port, probe, 200, "POST")["library"]["status"]
            == "guard_mismatch"
        )
        admin.send(port, "library/tracks/none/lyrics", 502, "DELETE")
        marker.unlink()
        marker.symlink_to(root / "setup")
        assert (
            admin.send(port, probe, 200, "POST")["library"]["status"]
            == "guard_mismatch"
        )
        marker.unlink()
        marker.write_text("ytmdl-storage:fixture-library")
        stage = root / "staging" / "item" / ".ytdm-attempt-test"
        stage.mkdir(parents=True)
        (stage / "one.part").write_bytes(b"fixture")
        (stage / "two.ytdl").write_bytes(b"x")
        got = admin.send(port, probe, 200, "POST")
        assert (
            got["library"]["guard_status"] == "verified"
            and got["library"]["status"] == "healthy"
        )
        assert (
            got["staging"]["active_partials"] == 1
            and got["staging"]["current_staged_bytes"] >= 8
        )
        assert admin.send(port, status)["library"] == got["library"]
        assert admin.send(go, status)["queue"] == got["queue"]
        shutil.rmtree(stage.parent)
        print("storage probe, markers, cached status and staging passed")
    reader.send(port, "library/trash", 403)
    reader.send(port, "library/audio-analysis", 403)
    reader.send(port, "subscriptions/missing", 403, "PATCH", {"enabled": False})
    assert reader.send(port, "subscriptions/export")["subscriptions"] == []
    from collections_flow import check_collections
    from jobs_flow import check_jobs

    from subscription_flow import check_subscription_import

    check_subscription_import(port, go, sql, admin, reader)
    check_jobs(port, go, sql, admin, reader)

    check_collections(port, go, sql, admin, reader)
    if port != go:
        update_path = "system/update"
        reader.send(port, update_path, 403)
        admin.send(port, update_path + "/check", 403, "POST", csrf=False)
        adm = admin.send(port, update_path)
        assert (
            not adm["cached"]
            and adm["latest_version"] == "1.2.3"
            and "release_url" not in adm
        )
        assert admin.send(port, update_path)["cached"]
        assert (
            admin.send(port, update_path + "/check", 200, "POST")["state"]
            == "invalid_release"
        )
        admin.send(port, update_path + "/channel", 400, "PUT", {"channel": "other"})
        dev = admin.send(
            port, update_path + "/channel", 200, "PUT", {"channel": "Development"}
        )
        assert dev["latest_version"] == "1.3.0-rc.2" and dev["latest_prerelease"]
        assert (
            sql("SELECT value FROM settings WHERE key='updates.channel'")
            == b"development"
        )
        assert (
            admin.send(
                port, update_path + "/channel", 200, "PUT", {"channel": "stable"}
            )["latest_version"]
            == "1.2.3"
        )
        print("update channels, cache and draft rejection passed")
    provider_flow.check(port, go, reader, admin)
    check_scan(port, admin, reader)
    if port != go:
        check_deletion(port, admin, reader)
        check_completion(port, admin, reader)
        check_sync(port, admin, reader)
        check_lyrics_refresh(port, reader)
    if port != go:
        check_purge(port, admin, reader)
        check_restore(port, admin, reader)
        check_duplicate_trash(port, admin, reader, port)
        check_duplicate_trash(port, admin, reader, go)
    check_settings(port, admin, reader)
    reader.send(port, own, 403, "DELETE")
    other_id = reader.send(port, "profile/sessions")[0]["id"]
    admin.send(port, "profile/sessions/" + other_id, 403, "DELETE")
    assert reader.send(port, "auth/me")["role"] == "user"
    admin.send(port, path, 200, "PATCH", {"enabled": False})
    reader.send(go, "auth/me", 401)
    admin.send(port, path, 200, "PATCH", {"enabled": True, "display_name": "Reader"})
    reader.send(port, "auth/login", 200, "POST", cred)
    cred["password"] = secrets.token_urlsafe(24)
    admin.send(
        port, path + "/reset-password", 204, "POST", {"password": cred["password"]}
    )
    reader.send(go, "auth/me", 401)
    reader.send(go, "auth/login", 200, "POST", cred)
    admin.send(port, path, 204, "DELETE")
    reader.send(port, "auth/me", 401)
    admin.send(port, path, 404)
    assert admin.send(port, "auth/logout", 403, "POST", csrf=False) == "CSRF_INVALID"
    client = Browser()
    assert client.send(port, "auth/status") == {
        "authenticated": False,
        "setup_required": False,
    }
    assert (
        client.send(port, "auth/login", 403, "POST", login, csrf=False)
        == "CSRF_INVALID"
    )
    old = client.jar["ytmdl_csrf"]
    assert (
        client.send(port, "auth/login", 200, "POST", dict(login, username=" TESTER "))[
            "id"
        ]
        == user["id"]
    )
    assert old != client.jar["ytmdl_csrf"]
    assert client.send(go, "auth/me") == client.send(port, "auth/me")
    assert len(client.send(port, "profile/sessions")) == 2
    assert (
        client.send(port, "profile", 200, "PATCH", {"display_name": "  Test Ä  "})[
            "display_name"
        ]
        == "Test Ä"
    )
    assert client.send(go, "profile")["display_name"] == "Test Ä"
    revoked = start()
    admin.send(port, "auth/device/confirm", 204, "POST", user_code(revoked))
    client.send(port, "profile/sessions/revoke-others", 204, "POST")
    admin.send(go, "auth/me", 401)
    admin.send(port, "auth/me", 401)
    poll(revoked, 400)
    assert len(client.send(port, "profile/sessions")) == 1
    for _ in range(5):
        start()
    assert (
        device.send(port, "auth/device", 429, "POST", {"device_name": "Synthetic TV"})
        == "RATE_LIMITED"
    )
    admin.send(go, "auth/login", 200, "POST", login)
    other = next(
        s for s in client.send(port, "profile/sessions") if not s["is_current"]
    )
    client.send(port, "profile/sessions/" + other["id"], 204, "DELETE")
    admin.send(go, "auth/me", 401)
    admin.send(go, "auth/login", 200, "POST", login)
    new = secrets.token_urlsafe(24)
    client.send(
        port,
        "profile/password",
        204,
        "POST",
        {"current_password": login["password"], "new_password": new},
    )
    admin.send(go, "auth/me", 401)
    admin.send(go, "auth/login", 200, "POST", dict(login, password=new))
    client.send(port, "auth/logout", 204, "POST")
    assert "ytmdl_session" not in client.jar
    assert len(admin.send(go, "profile/sessions")) == 1
    sql("UPDATE sessions SET last_seen_at=now()-interval '16 minutes'")
    admin.send(port, "auth/me")
    assert (
        sql(
            "SELECT count(*) FROM sessions WHERE last_seen_at>now()-interval '1 minute'"
        )
        == b"1"
    )
    sql("UPDATE sessions SET last_seen_at=now()-interval '8 days'")
    admin.send(port, "auth/me", 401)
    assert sql("SELECT count(*) FROM sessions") == b"0"
    admin.send(port, "auth/login", 200, "POST", dict(login, password=new))
    sql("UPDATE users SET enabled=false")
    admin.send(port, "auth/me", 401)
    assert sql("SELECT count(*) FROM sessions") == b"0"
    print("session lifecycle and cross-server checks passed")


import provider_flow

provider_server = provider_flow.start()
if os.environ.get("GO_BASELINE"):
    check(go)
else:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    # Only the explicitly addressed Go requests can use the original server.
    # A missing native handler must fail instead of silently passing via fallback.
    (root / "setup").touch(mode=0o600)
    (root / "setup").write_text(secrets.token_hex(20))
    for name, script in [
        ("decoder", "cat"),
        ("calculator", "cat; exit 3"),
    ]:
        program = root / name
        program.write_text("#!/bin/sh\n" + script + "\n")
        program.chmod(0o700)
    # Unregistered providers fail before any external request. The initial
    # batch must pick the three oldest due subscriptions across both workers.
    sql("""INSERT INTO artist_subscriptions
        (id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,enabled,auto_download)
        SELECT 'scheduled-'||i,'fixture','src'||i,'Synthetic',
        now()+ (i-5)*interval '1 hour',now(),now(),i<>1,false
        FROM generate_series(1,6) i;
        INSERT INTO artist_subscriptions
        (id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,enabled,auto_download,release_filter)
        VALUES ('scheduled-native','deezer','41','Synthetic',now()-interval '2 days',now(),now(),true,false,'{"albums":true}')""")
    sql("""INSERT INTO artists (id,name,provider,source_id,genres_json,genres_manual,created_at,updated_at)
        SELECT 'genre-'||i,'Dummy '||i,'deezer',i::text,'[]',i=941,now(),now() FROM generate_series(940,942) i;
        INSERT INTO tracks(id,artist_id,title,identity_key,created_at,updated_at)
        SELECT 'genre-'||i,'genre-'||i,'Example','genre-'||i,now(),now() FROM generate_series(940,942) i;
        INSERT INTO artist_genre_lookups(artist_id,checked_at,found,failed) VALUES ('genre-942',now(),false,true)""")
    marker = root / "library" / ".ytmdl-storage-id"
    marker.write_text("ytmdl-storage:fixture-library")
    folder = root / "library" / ".ytmdl-trash" / "songs" / ("b" * 32)
    folder.mkdir(parents=True, exist_ok=True)
    for i, (state, days) in enumerate([("ready", -1), ("ready", 1), ("purging", 1)]):
        file = folder / f"{i:03}.flac"
        file.write_bytes(b"fixture")
        moves = [
            dict(
                stored=str(file.relative_to(root / "library")),
                size=file.stat().st_size,
                mtime_ns=file.stat().st_mtime_ns,
            )
        ]
        sql(f"""INSERT INTO library_trash(id,track_id,title,state,expires_at,payload,moves)
        VALUES ('maint-{i}','maint-{i}','Fixture','{state}',now()+interval '{days} day','{{}}','{json.dumps(moves)}')""")
    indexed = root / "library" / "indexed"
    indexed.mkdir()
    (indexed / "sample.opus").write_bytes(b"fixture")
    (indexed / "sample.lrc").write_text(
        "[ar:Fixture]\n[00:02.30][00:03.34] Straße Test"
    )
    (indexed / "sample.txt").write_text("secondary")
    sql("""INSERT INTO tracks(id,title,identity_key,lyrics_state,lyrics_checked_at,created_at,updated_at)
        VALUES ('idx-local','Fixture','idx-local','available_synced',now(),now(),now()),
        ('idx-removed','Fixture','idx-removed','not_found',now(),now(),now());
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        VALUES ('idx-local','idx-local','indexed/sample.opus',now(),now());
        INSERT INTO track_lyrics_search(track_id,body,document,indexed_at)
        VALUES ('idx-removed','stale',to_tsvector('simple','stale'),now())""")
    sql("""UPDATE tracks SET identity_scheme=2 WHERE id LIKE 'genre-%' OR id LIKE 'idx-%';
        INSERT INTO tracks(id,title,artists_json,identity_key,created_at,updated_at)
        SELECT 'identity-'||n,'Track '||n,'["One"]','one'||chr(31)||'track '||n||chr(31),now(),now()
        FROM generate_series(1,201) n;
        INSERT INTO tracks(id,title,artists_json,identity_key,created_at,updated_at) VALUES
        ('identity-rewrite','Example Demo Club Remix','["Two"]','two'||chr(31)||'example'||chr(31)||'remix',now(),now()),
        ('identity-old','Example Demo Club Remix','["One"]','one'||chr(31)||'example'||chr(31)||'remix',now(),now()),
        ('identity-other','Example Demo Club Remix','["One"]','one'||chr(31)||'example demo'||chr(31)||'remix',now(),now()),
        ('identity-edited','Changed','["One"]','unrelated',now(),now())""")
    naming_root = root / "library" / "Naming"
    old = naming_root / "Old-Album"
    new = naming_root / "Old：Album"
    old.mkdir(parents=True)
    new.mkdir()
    (old / "cover.jpg").write_bytes(b"fixture")
    (old / "Test-.lrc").write_bytes(b"fixture")
    (old / "Test-.flac").write_bytes(b"fixture")
    (old / "Second_.opus").write_bytes(b"fixture")
    (new / "Journal.flac").write_bytes(b"fixture")
    collision = naming_root / "Taken"
    collision.mkdir()
    (collision / "Collision_.flac").write_bytes(b"fixture")
    (collision / "Collision？.flac").write_bytes(b"keep")
    journal = dict(
        file_id="name-c",
        track_id="name-c",
        size=7,
        sha256=hashlib.sha256(b"fixture").hexdigest(),
        to="Naming/Old：Album/Journal.flac",
    )
    journal["from"] = "Naming/Old-Album/Journal.flac"
    sql(f"""INSERT INTO tracks(id,title,artists_json,album,identity_key,identity_scheme,created_at,updated_at) VALUES
        ('name-a','Test:','["Naming"]','Old:Album','name-a',2,now(),now()),
        ('name-b','Second?','["Naming"]','Old:Album','name-b',2,now(),now()),
        ('name-c','Journal','["Naming"]','Old:Album','name-c',2,now(),now()),
        ('name-d','Collision?','["Naming"]','Taken','name-d',2,now(),now());
        INSERT INTO files(id,track_id,path,created_at,updated_at) VALUES
        ('name-a','name-a','Naming/Old-Album/Test-.flac',now(),now()),
        ('name-b','name-b','Naming/Old-Album/Second_.opus',now(),now()),
        ('name-c','name-c','Naming/Old-Album/Journal.flac',now(),now()),
        ('name-d','name-d','Naming/Taken/Collision_.flac',now(),now());
        INSERT INTO settings(key,value,updated_at) VALUES ('library.naming_migration.journal','{json.dumps(journal)}',now())""")
    proc = subprocess.Popen(
        ["./rust/tests/candidate.sh"],
        env=dict(
            os.environ,
            PORT=str(port),
            YTMDL_RUST_LOUDNESS=shutil.which("ffmpeg"),
            YTMDL_RUST_FFMPEG=str(root / "decoder"),
            YTMDL_RUST_FPCALC=str(root / "calculator"),
            YTMDL_RUST_JOB_CONTROLS="1",
            YTMDL_RUST_HEALTH="1",
            MUSICDL_YTDLP=str(root / "absent-test-tool"),
            MUSICDL_FFMPEG=shutil.which("ffmpeg"),
            MUSICDL_FFPROBE=shutil.which("ffprobe"),
            YTMDL_RUST_SUBSCRIPTION_SCHEDULER="1",
            MUSICDL_SUBSCRIPTION_BATCH_SIZE="3",
            YTMDL_RUST_GENRES="1",
            YTMDL_RUST_STORAGE="1",
            YTMDL_RUST_LIBRARY_DELETE="1",
            YTMDL_RUST_TRASH_PURGE="1",
            YTMDL_RUST_SUBSCRIPTION_SYNC="1",
            YTMDL_RUST_COMPLETION="1",
            YTMDL_RUST_NAMING="1",
            YTMDL_NAMING_DELAY_SECONDS="1",
            YTMDL_RUST_IDENTITIES="1",
            YTMDL_IDENTITY_DELAY_SECONDS="1",
            YTMDL_RUST_TRASH_MAINTENANCE="1",
            YTMDL_RUST_LYRICS_INDEX="1",
            YTMDL_LYRICS_INDEX_DELAY_SECONDS="1",
            YTMDL_TRASH_START_DELAY_SECONDS="1",
            YTMDL_RUST_TRASH_RESTORE="1",
            YTMDL_RUST_REPAIR_PREVIEW="1",
            YTMDL_RUST_REPAIR_APPLY="1",
            YTMDL_RUST_AUDITS="1",
            YTMDL_RUST_RETAG="1",
            YTMDL_RUST_COVER="1",
            YTMDL_RUST_TRASH_DUPLICATES="1",
            MUSICDL_STAGING_DIR=str(root / "staging"),
            MUSICDL_STORAGE_GUARD_ID="fixture-library",
            YTMDL_RUST_UPDATES="http://127.0.0.1:" + os.environ["MOCK_PORT"],
            YTMDL_RUST_LRCLIB="http://127.0.0.1:" + os.environ["MOCK_PORT"],
            YTMDL_RUST_DEEZER="http://127.0.0.1:" + os.environ["MOCK_PORT"],
            YTMDL_RUST_REORGANIZE="1",
            YTMDL_RUST_FFPROBE=shutil.which("ffprobe") or "/missing",
            YTMDL_RUST_REMOVE_LYRICS="1",
            YTMDL_RUST_SYNC_MAINTENANCE="1",
            YTMDL_SETUP_TOKEN_FILE=str(root / "setup"),
            YTMDL_SCHEDULER_UPSTREAM=f"127.0.0.1:{go}",
            YTMDL_GO_UPSTREAM="127.0.0.1:1",
        ),
    )
    try:
        for _ in range(150):
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                time.sleep(0.03)
        for _ in range(120):
            ids = sql(
                "SELECT id FROM artist_subscriptions WHERE last_sync_status='failed' AND next_sync_at>now() ORDER BY id"
            )
            if (
                ids == b"scheduled-2\nscheduled-3"
                and sql(
                    "SELECT last_sync_status FROM artist_subscriptions WHERE id='scheduled-native'"
                )
                == b"success"
            ):
                break
            time.sleep(0.06)
        else:
            raise AssertionError("incorrect scheduled subscription batch")
        assert (
            sql(
                "SELECT count(*) FROM artist_subscriptions WHERE last_sync_at IS NOT NULL"
            )
            == b"3"
        )
        sql("DELETE FROM artist_subscriptions WHERE id LIKE 'scheduled-%'")
        print("due subscription batch, disabled entries and retry dates passed")
        for _ in range(120):
            if (
                sql(
                    "SELECT found FROM artist_genre_lookups WHERE artist_id='genre-940'"
                )
                == b"t"
            ):
                break
            time.sleep(0.06)
        else:
            raise AssertionError("genre backfill failed")
        assert json.loads(
            sql("SELECT genres_json FROM artists WHERE id='genre-940'")
        ) == ["Genre Five", "Genre Three", "Genre Nine"]
        assert (
            sql(
                "SELECT count(*) FROM artist_genre_lookups WHERE artist_id='genre-941' OR (artist_id='genre-942' AND NOT failed)"
            )
            == b"0"
        )
        sql(
            "DELETE FROM tracks WHERE id LIKE 'genre-%'; DELETE FROM artists WHERE id LIKE 'genre-%'"
        )
        print("genre lookup, manual protection and retry window passed")
        for _ in range(120):
            if (
                sql("SELECT id FROM library_trash WHERE id LIKE 'maint-%' ORDER BY id")
                == b"maint-1"
            ):
                break
            time.sleep(0.05)
        else:
            raise AssertionError("trash expiry failed")
        assert sorted(file.name for file in folder.iterdir()) == ["001.flac"]
        (folder / "001.flac").unlink()
        folder.rmdir()
        for _ in range(120):
            if (
                sql(
                    "SELECT count(*) FROM track_lyrics_search WHERE track_id='idx-local' AND document @@ to_tsquery('simple','strasse')"
                )
                == b"1"
                and sql(
                    "SELECT count(*) FROM track_lyrics_search WHERE track_id='idx-removed'"
                )
                == b"0"
            ):
                break
            time.sleep(0.05)
        else:
            raise AssertionError("lyrics index pass failed")
        assert (
            sql("SELECT body FROM track_lyrics_search WHERE track_id='idx-local'")
            == "Straße Test".encode()
        )
        sql(
            "DELETE FROM files WHERE id='idx-local'; DELETE FROM tracks WHERE id IN ('idx-local','idx-removed')"
        )
        shutil.rmtree(indexed)
        print("lyrics indexing, Unicode search and stale pruning passed")
        for _ in range(120):
            if (
                sql(
                    "SELECT value::jsonb->>'state' FROM settings WHERE key='catalog.identity_migration'"
                )
                == b"incomplete"
            ):
                break
            time.sleep(0.05)
        else:
            raise AssertionError("identity migration did not complete")
        assert (
            sql(
                "SELECT count(*) FROM tracks WHERE id LIKE 'identity-%' AND identity_scheme=2"
            )
            == b"203"
        )
        assert (
            sql(
                "SELECT count(*) FROM tracks WHERE identity_scheme=1 AND id IN ('identity-old','identity-edited')"
            )
            == b"2"
        )
        sql("DELETE FROM tracks WHERE id LIKE 'identity-%'")
        for _ in range(120):
            if (
                sql(
                    "SELECT value::jsonb->>'state' FROM settings WHERE key='library.naming_migration'"
                )
                == b"incomplete"
            ):
                break
            time.sleep(0.05)
        else:
            raise AssertionError("naming migration did not complete")
        assert not old.exists()
        assert {file.name for file in new.iterdir()} == {
            "Journal.flac",
            "cover.jpg",
            "Test：.lrc",
            "Test：.flac",
            "Second？.opus",
        }
        assert (collision / "Collision？.flac").read_bytes() == b"keep"
        assert (collision / "Collision_.flac").read_bytes() == b"fixture"
        assert (
            sql("SELECT path FROM files WHERE id='name-c'")
            == "Naming/Old：Album/Journal.flac".encode()
        )
        assert (
            sql(
                "SELECT value FROM settings WHERE key='library.naming_migration.journal'"
            )
            == b""
        )
        sql(
            "DELETE FROM files WHERE id LIKE 'name-%'; DELETE FROM tracks WHERE id LIKE 'name-%'"
        )
        shutil.rmtree(naming_root)
        marker.unlink()
        sql("DELETE FROM library_trash WHERE id='maint-1'")
        print("expired trash and interrupted purge processed, unexpired files retained")
        check(port)
    finally:
        proc.terminate()
        assert proc.wait(timeout=5) == 0
