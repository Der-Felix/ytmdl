"""Run from rust/ after cargo build. Checks the mixes only Rust has, in a temporary DB."""
from http.client import HTTPConnection
import json
import os

import soak
from worker_flow import isolated

GERMAN = "ich und nicht das ist mit auf wir"
ENGLISH = "the and you your that with this when"


def check(sql, port, headers):
    conn = HTTPConnection("127.0.0.1", port, timeout=30)

    def get(path="", status=200):
        conn.request("GET", "/api/v1/library/mixes" + path, headers=headers)
        response = conn.getresponse()
        body = json.loads(response.read())
        assert response.status == status, (path, response.status)
        return body.get("data")

    def ids(key):
        return [t["id"] for t in get("/" + key)["tracks"]]

    # Artists 1-40 are known (calm, then energetic), 41-100 are new. Track N-6 has no file,
    # N-1 to N-3 of the known ones were heard, all but N-5 of 41-60 belong to a new release.
    # At once, so that no feed is computed from half of it.
    sql(f"""BEGIN;
        INSERT INTO artists(id,name,provider,source_id,genres_json,created_at,updated_at)
        SELECT 'a'||i,'Artist '||i,'deezer',i::text,CASE WHEN i<=20 THEN '["Jazz","Folk"]' WHEN i<=40 THEN '["Rock","Dance"]'
        ELSE '["rock "]' END::jsonb,now(),now() FROM generate_series(1,100) i;
        INSERT INTO artist_sources(id,artist_id,provider,source_id,created_at,updated_at)
        SELECT 's'||i,'a'||i,'deezer',i::text,now(),now() FROM generate_series(41,100) i;
        UPDATE artist_subscriptions SET enabled=artist_source_id::int BETWEEN 41 AND 60;
        INSERT INTO releases(id,artist_id,title,provider,source_id,release_date,created_at,updated_at)
        SELECT r||i,'a'||i,r,'deezer',r||i,to_char(now()-d*interval '1 day','YYYY-MM-DD'),now(),now()
        FROM generate_series(41,100) i,(VALUES('new',5),('old',400)) AS v(r,d);
        INSERT INTO tracks(id,artist_id,release_id,title,identity_key,created_at,updated_at)
        SELECT i||'-'||n,'a'||i,CASE WHEN i>40 THEN CASE n WHEN 5 THEN 'old' ELSE 'new' END||i END,'Song '||n,i||'-'||n,now(),now()
        FROM generate_series(1,100) i,generate_series(1,6) n;
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        SELECT id,id,id,now()-interval '90 days',now() FROM tracks WHERE id NOT LIKE '%-6';
        INSERT INTO listening_history SELECT 'media',i||'-'||n,5,now()-interval '100 days'
        FROM generate_series(1,40) i,generate_series(1,3) n;
        INSERT INTO track_lyrics_search(track_id,body,document)
        SELECT t.id,'',to_tsvector('simple',CASE WHEN a.source_id::int<=20 THEN '{GERMAN}' ELSE '{ENGLISH}' END)
        FROM tracks t JOIN artists a ON a.id=t.artist_id;
        INSERT INTO track_loudness(track_id,file_id,size_bytes,mtime_ns,gain_db,integrated_lufs,true_peak_db)
        SELECT id,id,1,1,0,-5,0 FROM files WHERE id LIKE '1-%';
        INSERT INTO listening_exclusions(id,user_id,kind,artist_id) VALUES('x','media','artist','a42'),('y','media','artist','a30');
        COMMIT""")
    feed = {m["id"]: m for m in get()}
    extra = ["daily", "weekly", "releases", "mood-energy", "mood-calm", "language-de", "language-en"]
    assert [i for i in feed if i in extra] == extra, list(feed)
    assert get("?preview=1") == list(feed.values())[:4]
    tracks = {}
    for key in extra:
        card, detail = feed[key], get("/" + key)
        found = tracks[key] = [t["id"] for t in detail.pop("tracks")]
        assert detail == card and len(found) == card["track_count"] == len(set(found)) >= 10, key
        artists = [i.split("-")[0] for i in found]
        assert all(artists.count(a) <= 3 for a in artists), key
        assert not {"42", "30"} & set(artists), (key, "excluded artist")
        assert not any(i.endswith("-6") for i in found), (key, "no file")
        assert ids(key) == found, (key, "order")

    def numbers(key):
        return {int(i.split("-")[0]) for i in tracks[key]}

    assert numbers("mood-energy") <= set(range(21, 41))
    # Artist 1 is measured as too loud for a calm mix.
    assert numbers("mood-calm") <= set(range(2, 21))
    assert numbers("language-de") <= set(range(1, 21)) and numbers("language-en") <= set(range(21, 41))
    assert numbers("releases") <= set(range(41, 61)) and not any(i.endswith("-5") for i in tracks["releases"])
    # Every track from another artist as long as there are new ones.
    assert len(numbers("weekly")) == 50 and min(numbers("weekly")) > 40
    # Listening to the weekly mix does not change it.
    sql(f"""INSERT INTO listening_history SELECT 'media',id,1,now() FROM tracks WHERE id=ANY('{{{",".join(tracks["weekly"][:5])}}}');
        INSERT INTO playback_events SELECT 'media',id,id,now() FROM tracks WHERE id=ANY('{{{",".join(tracks["weekly"][:5])}}}')""")
    assert ids("weekly") == tracks["weekly"]
    for key in ("mood-other", "language-xx", "language-fr", "weekly-1"):
        get("/" + key, 404)
    # One language or one genre of a mood alone repeats other mixes.
    sql("""DELETE FROM track_lyrics_search WHERE track_id LIKE '3%'; DELETE FROM track_lyrics_search WHERE track_id LIKE '2%-%';
        UPDATE artists SET genres_json='["Jazz"]' WHERE genres_json ? 'Jazz';
        INSERT INTO listening_exclusions(id,user_id,kind,genre) VALUES('z','media','genre','ROCK')""")
    left = [m["id"] for m in get()]
    assert "daily" in left and not {"mood-calm", "mood-energy", "language-de", "language-en"} & set(left), left
    conn.close()
    print("daily, weekly, release, mood and language mixes passed")


if __name__ == "__main__":
    os.environ.setdefault("SOAK_SERVER_PROFILE", "debug")
    isolated(lambda root, env: soak.run(root, env, scenario=check))
