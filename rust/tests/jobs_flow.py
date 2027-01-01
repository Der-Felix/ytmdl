"""Completed synthetic jobs are never eligible for background dispatch."""


def check_jobs(port, go, sql, admin, reader):
    for action, paused in [("pause", True), ("pause", True), ("resume", False)]:
        path = "storage/queue/" + action
        reader.send(port, path, 403, "POST")
        admin.send(port, path, 403, "POST", csrf=False)
        assert admin.send(port, path, 200, "POST") == {"paused": paused}
        assert admin.send(go, "jobs/runtime/snapshot")["paused"] is paused
        assert (
            sql("SELECT value FROM settings WHERE key='queue.paused'")
            == str(paused).lower().encode()
        )
    sql("""INSERT INTO jobs(id,type,status,label,priority,created_by,created_at,updated_at,options_json)
        SELECT 'sample-'||i,'track','completed','Synthetic',i%4,id,now(),now(),
        '{"skip_existing":true,"release_filter":{"albums":true},"internal_test_key":"excluded"}'
        FROM generate_series(1,5) i CROSS JOIN users WHERE username='reader';
        INSERT INTO job_items(id,job_id,position,status,track_json,created_at,updated_at)
        SELECT 'item-'||i,'sample-1',i,CASE WHEN i=1 THEN 'completed' ELSE 'skipped' END,
        '{"title":"Synthetic","internal_test_key":"excluded"}',now(),now() FROM generate_series(1,2) i""")

    import http.client
    import json

    def subscribe(path):
        stream = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        stream.request(
            "GET",
            "/api/v1/events" + path,
            headers={"Cookie": "; ".join(k + "=" + v for k, v in admin.jar.items())},
        )
        events = stream.getresponse()
        assert events.status == 200 and events.headers["Content-Type"].startswith(
            "text/event-stream"
        )
        assert events.headers["X-Accel-Buffering"] == "no"
        assert (
            events.readline().strip() == b"retry: 3000" and events.readline() == b"\n"
        )
        return stream, events

    stream, events = subscribe("?job_id=sample-1")
    other, all_events = subscribe("")
    reader.send(port, "jobs/sample-4/pause", 200, "POST")

    def check_event(source, event, job):
        assert source.readline().decode().strip() == "event: " + event
        assert json.loads(source.readline()[6:])["job_id"] == job
        assert source.readline() == b"\n"

    check_event(all_events, "job.paused", "sample-4")
    try:
        for actor, method, suffix, body, event in (
            (reader, "PATCH", "", {"priority": "urgent"}, "job.priority_changed"),
            (admin, "POST", "/pause", None, "job.paused"),
            (reader, "POST", "/resume", None, "job.resumed"),
        ):
            updated = actor.send(port, "jobs/sample-1" + suffix, 200, method, body)
            assert updated == actor.send(go, "jobs/sample-1")["job"]
            for source in (events, all_events):
                check_event(source, event, "sample-1")
    finally:
        events.close()
        stream.close()
        all_events.close()
        other.close()
    sql("UPDATE jobs SET created_by=NULL WHERE id='sample-2'")
    reader.send(port, "jobs/sample-2/pause", 403, "POST")
    admin.send(port, "jobs/sample-1", 400, "PATCH", {})
    admin.send(port, "jobs/sample-1", 400, "PATCH", {"priority": "bad"})
    admin.send(port, "jobs/sample-1/pause", 403, "POST", csrf=False)
    admin.send(port, "jobs/missing/pause", 404, "POST")

    if port != go:
        import time

        # Match require_listener and wait for the old session to actually exit.
        # With no timeout pg_terminate_backend only reports signal delivery.
        listener = """SELECT pid FROM pg_locks WHERE locktype='advisory'
            AND database=(SELECT oid FROM pg_database WHERE datname=current_database())
            AND classid=192701 AND objid=1 AND objsubid=2 AND mode='ShareLock' AND granted"""
        old_pid = int(sql(listener))
        assert sql(f"SELECT pg_terminate_backend({old_pid}, 5000)") == b"t"
        for _ in range(100):
            current = sql(listener)
            if current and int(current) != old_pid:
                break
            time.sleep(0.05)
        else:
            raise AssertionError("queue listener did not reconnect")
        assert (
            reader.send(
                port,
                "jobs/sample-1",
                200,
                "PATCH",
                {"priority": "normal", "paused": False},
            )["priority"]
            == "normal"
        )

    def compare_queue():
        summary = reader.send(port, "jobs/summary")
        assert summary == reader.send(go, "jobs/summary")
        return summary

    assert compare_queue()["total_jobs"] == 5
    sql("UPDATE jobs SET status='queued',paused=true WHERE id='sample-2'")
    assert compare_queue()["paused_jobs"] == 1
    sql("UPDATE jobs SET status='completed',paused=false WHERE id='sample-2'")
    for browser in (admin, reader):
        for suffix in (
            "",
            "?view=done",
            "?view=active",
            "?status=completed&type=track",
            "?priority=urgent",
            "?limit=2&offset=2",
            "?offset=9",
            "/sample-1",
            "/sample-4",
        ):
            path = "jobs" + suffix
            result = browser.send(port, path)
            meta = browser.meta
            expected = browser.send(go, path)
            assert result == expected and meta == browser.meta, path
            if suffix == "/sample-1":
                assert result["summary"]["total"] == 2
                assert result["job"]["own"] == (browser is reader)
                assert ("created_by_name" in result["job"]) == (browser is admin)
                assert "created_by" not in result["job"]
        browser.send(port, "jobs?view=bad", 400)
        browser.send(port, "jobs/missing", 404)
    sql("""UPDATE jobs SET status='failed',paused=true,total=2 WHERE id='sample-1';
        UPDATE job_items SET status='failed',attempts=4,error_code='TEST' WHERE job_id='sample-1'""")
    reader.send(port, "jobs/sample-2/items/item-1/retry", 403, "POST")
    admin.send(port, "jobs/sample-2/items/item-1/retry", 400, "POST")
    item = reader.send(port, "jobs/sample-1/items/item-1/retry", 200, "POST")
    assert item["status"] == "pending" and item["attempts"] == 0
    assert item == reader.send(go, "jobs/sample-1")["items"][0]
    retry = admin.send(port, "jobs/sample-1/retry-failed", 200, "POST")
    assert retry["retried"] == 1 and retry["skipped"] == 0 and retry["job"]["paused"]
    assert admin.send(port, "jobs/sample-1/retry-failed", 200, "POST")["retried"] == 0
    cancelled = reader.send(port, "jobs/sample-1", 200, "DELETE")
    detail = reader.send(go, "jobs/sample-1")
    assert cancelled["status"] == "cancelled" and detail["job"] == cancelled
    assert all(row["status"] == "cancelled" for row in detail["items"])
    admin.send(port, "jobs/sample-1", 400, "DELETE")
    sql("""UPDATE jobs SET status='failed' WHERE id='sample-1';
        UPDATE job_items SET status='failed',error_code=CASE WHEN id='item-1' THEN 'PROVIDER_RATE_LIMITED' ELSE 'MATCH_FAILED' END,
         error_message='Test (best score 0.0, required 70.0).' WHERE job_id='sample-1'""")
    reader.send(port, "jobs/retry-blocked", 403, "POST")
    assert compare_queue()["blocked_failed_items"] == 1
    assert admin.send(port, "jobs/retry-blocked", 200, "POST") == {
        "items": 1,
        "jobs": 1,
    }
    assert admin.send(port, "jobs/retry-blocked", 200, "POST") == {
        "items": 0,
        "jobs": 0,
    }
    assert admin.send(
        port, "jobs/retry-blocked", 200, "POST", {"include_zero_score_matches": True}
    ) == {"items": 1, "jobs": 1}
    assert compare_queue()["blocked_failed_items"] == 0
    sql("UPDATE jobs SET status='completed' WHERE id='sample-1'")
    sql("UPDATE jobs SET created_at=now()-interval '31 days' WHERE id='sample-1'")
    reader.send(port, "jobs/history", 403, "DELETE")
    admin.send(port, "jobs/history", 400, "DELETE", {"older_than_days": 3})
    if port != go:
        admin.send(port, "jobs/history", 400, "DELETE", {"statuses": ["queued"]})
    result = admin.send(
        port,
        "jobs/history",
        200,
        "DELETE",
        {"older_than_days": 30, "statuses": ["completed"]},
    )
    assert result == {"deleted_jobs": 1, "deleted_items": 2}
    assert len(admin.send(go, "jobs")) == 4
    sql("DELETE FROM jobs WHERE id LIKE 'sample-%'")
    check_admission(port, go, sql, admin, reader)
    print("job pages, ownership and live item counts passed")


def check_admission(port, go, sql, admin, reader):
    # Mark synthetic inserts terminal before another transaction can ever
    # discover a target. Both implementations still return the admission row.
    sql("""INSERT INTO jobs(id,type,status,paused,label,priority,created_by,created_at,updated_at)
        SELECT 'waiting-'||i,'track','queued',true,'Synthetic',1,id,now(),now()
        FROM generate_series(1,50) i CROSS JOIN users WHERE username='reader'""")
    sql("""CREATE FUNCTION cancel_fixture() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            UPDATE jobs SET status='cancelled' WHERE id=NEW.id;
            RETURN NEW;
        END $$;
        CREATE TRIGGER cancel_fixture AFTER INSERT ON jobs FOR EACH ROW EXECUTE FUNCTION cancel_fixture()""")
    for server in (port, go):
        reader.send(server, "downloads/track", 409, "POST", {"track_id": "demo"})
        admin.send(server, "downloads/track", 202, "POST", {"track_id": "demo"})
    sql("DELETE FROM jobs WHERE id LIKE 'waiting-%'")
    for actor in (admin, reader):
        for kind, body in (
            (
                "track",
                {"track_id": " demo ", "release_id": " x ", "skip_existing": False},
            ),
            ("release", {"release_id": "demo", "priority": "urgent"}),
            (
                "artist",
                {
                    "artist_id": "demo",
                    "provider": "deezer",
                    "release_filter": {"live": True},
                },
            ),
        ):
            path = "downloads/" + kind

            def submit(server):
                result = actor.send(server, path, 202, "POST", body)
                key = result.pop("id")
                assert actor.send(go, "jobs/" + key)["job"]["status"] == "cancelled"
                assert result["own"] and result["can_manage"]
                for name in ("created_at", "updated_at"):
                    result.pop(name)
                return result

            assert submit(port) == submit(go)
        for kind in ("track", "release", "artist"):
            actor.send(port, "downloads/" + kind, 400, "POST", {})
        actor.send(
            port,
            "downloads/artist",
            400,
            "POST",
            {"artist_id": "demo", "release_filter": {}},
        )
        actor.send(
            port,
            "downloads/track",
            404,
            "POST",
            {"track_id": "demo", "provider": "unknown"},
        )
        actor.send(
            port,
            "downloads/track",
            404,
            "POST",
            {"track_id": "demo", "media_provider": "unknown"},
        )
    sql("""INSERT INTO tracks(id,title,artists_json,identity_key,created_at,updated_at)
        VALUES ('retry-track','Fixture','["One","Two"]','retry-track',now(),now())""")
    route = "library/tracks/retry-track/redownload"
    reader.send(port, route, 403, "POST", csrf=False)
    reader.send(port, route, 400, "POST")
    reader.send(port, "library/tracks/missing/redownload", 404, "POST")
    sql("""INSERT INTO track_sources(id,track_id,provider,kind,source_id,created_at) VALUES
        ('origin','retry-track','deezer','metadata','retry-synthetic',now()),
        ('recording','retry-track','youtube','media','ignore',now())""")

    def redownload(server):
        result = reader.send(server, route, 200, "POST")
        for field in ("id", "created_at", "updated_at"):
            result.pop(field)
        assert result["label"] == "One - Fixture"
        return result

    assert redownload(port) == redownload(go)
    sql("UPDATE jobs SET status='queued',paused=true WHERE target_id='retry-synthetic'")
    reader.send(port, route, 409, "POST")
    sql(
        "DELETE FROM jobs WHERE target_id='retry-synthetic'; DELETE FROM tracks WHERE id='retry-track'"
    )
    sql("""DROP TRIGGER cancel_fixture ON jobs; DROP FUNCTION cancel_fixture();
        DELETE FROM jobs WHERE target_id='demo'""")
    print("manual job admission with dispatch prevented passed")
