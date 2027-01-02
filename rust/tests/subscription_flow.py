"""Portable subscription imports never trigger a real provider request."""


def check_subscription_import(port, go, sql, admin, reader):
    preview = "subscriptions/import/preview"
    apply = "subscriptions/import/apply"

    def entry(key, **values):
        return dict(provider="deezer", artist_source_id=key, enabled=False, **values)

    payload = dict(
        format="ytmdl-subscriptions",
        version=1,
        subscriptions=[
            entry(
                "a",
                artist_name="Name",
                include_appearances=True,
                download_priority="urgent",
            ),
            entry("b", artist_image_url="local", release_filter={"eps": True}),
            entry("a"),
            {},
            dict(provider="invalid", artist_source_id="foo"),
        ],
    )
    for path in (preview, apply):
        reader.send(port, path, 403, "POST", payload)
        admin.send(port, path, 400, "POST", dict(payload, version=2))

    def compare():
        expected = admin.send(go, preview, 200, "POST", payload)
        assert expected == admin.send(port, preview, 200, "POST", payload)
        return expected

    initial = compare()
    assert (
        initial["new"] == 2 and initial["invalid"] == 2 and initial["duplicates"] == 1
    )
    assert admin.send(go, "subscriptions") == []
    result = admin.send(port, apply, 200, "POST", payload)
    assert result["created"] == 2 and result["failed"] == 3
    assert compare()["unchanged"] == 2
    payload["subscriptions"][0].update(
        artist_name="Renamed",
        include_appearances=None,
        auto_download=True,
        release_filter={"live": True},
        download_priority="normal",
    )
    assert compare()["would_update"] == 1
    result = admin.send(port, apply, 200, "POST", payload)
    assert result["updated"] == 1 and result["unchanged"] == 1
    assert compare()["unchanged"] == 2
    assert admin.send(go, "jobs") == []
    reader.send(port, "subscriptions", 403, "POST", {})
    admin.send(port, "subscriptions", 400, "POST", {})
    admin.send(
        port,
        "subscriptions",
        404,
        "POST",
        {"provider": "unknown", "artist_source_id": "x"},
    )
    existing = admin.send(go, "subscriptions?artist_source_id=a")[0]
    again = admin.send(
        port,
        "subscriptions",
        201,
        "POST",
        {
            "provider": "deezer",
            "artist_source_id": " a ",
            "artist_image_url": " refreshed ",
        },
    )
    assert (
        again["id"] == existing["id"]
        and not again["enabled"]
        and again["auto_download"]
    )
    assert (
        again["artist_image_url"] == "refreshed" and again["artist_name"] == "Renamed"
    )
    assert again == admin.send(go, "subscriptions/" + existing["id"])["subscription"]
    path = "subscriptions/" + existing["id"]
    reader.send(port, path, 403, "DELETE")
    admin.send(port, path, 403, "DELETE", csrf=False)
    admin.send(go, path)
    admin.send(port, path, 204, "DELETE")
    admin.send(port, path, 404, "DELETE")
    admin.send(go, path, 404)
    sql(
        "DELETE FROM artist_subscriptions WHERE provider='deezer' AND artist_source_id IN ('a','b')"
    )
    if port != go:
        bulk = dict(
            payload,
            subscriptions=[entry(str(i), artist_name="A" * 220) for i in range(5000)],
        )
        admin.send(
            port,
            preview,
            400,
            "POST",
            dict(bulk, subscriptions=bulk["subscriptions"] + [{}]),
        )
        assert admin.send(port, apply, 200, "POST", bulk)["created"] == 5000
        portable = admin.send(port, "subscriptions/export")
        assert admin.send(port, apply, 200, "POST", portable)["unchanged"] == 5000
        assert admin.send(go, "jobs") == []
        sql(
            "DELETE FROM artist_subscriptions WHERE provider='deezer' AND artist_source_id ~ '^[0-9]+$'"
        )
    print("portable subscription import, preview and repeat import passed")
