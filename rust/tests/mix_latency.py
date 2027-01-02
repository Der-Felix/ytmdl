"""SOAK_MIXES=1 python3 tests/soak.py uses the isolated soak server."""
from http.client import HTTPConnection
import json
from statistics import median
from time import monotonic


def measure(sql, port, headers):
    sql("""
        INSERT INTO artists (id,name,provider,source_id,genres_json,created_at,updated_at)
        SELECT 'a'||i,'Artist '||i,'test','a'||i,jsonb_build_array('Style '||(i%12)),now(),now()
        FROM generate_series(1,1250) i;
        INSERT INTO tracks(id,artist_id,title,identity_key,year,created_at,updated_at)
        SELECT 't'||i,'a'||(1+i%1250),'Song '||i,'i'||i,1980+i%45,now(),now()
        FROM generate_series(1,240000) i;
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        SELECT 'f'||i,'t'||i,'song-'||i,now(),now() FROM generate_series(1,240000) i;
        INSERT INTO favorite_tracks SELECT 'media','t'||i,now()-interval '61 days'
        FROM generate_series(1,300) i;
        INSERT INTO listening_history SELECT 'media','t'||i,5,now()-interval '100 days'
        FROM generate_series(1,2000) i;
        ANALYZE;
    """)
    conn = HTTPConnection("127.0.0.1", port, timeout=90)
    try:
        samples = {"feed": [], "preview": []}
        for _ in range(6):
            for name, query in (("feed", ""), ("preview", "?preview=1")):
                start = monotonic()
                conn.request("GET", "/api/v1/library/mixes" + query, headers=headers)
                response = conn.getresponse()
                body = response.read()
                samples[name].append((monotonic() - start) * 1000)
                assert response.status == 200, (name, response.status)
                data = json.loads(body)["data"]
                if name == "feed":
                    assert len(data) >= 4
                    first = data[:4]
                else:
                    assert data == first, "Home and feed disagree"
        for name, (cold, *warm) in samples.items():
            print(f"{name}: first {cold:.1f} ms, repeat median {median(warm):.1f} ms")
    finally:
        conn.close()
