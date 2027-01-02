"""Run from rust/ after cargo build. Mixes computed ahead of the visit, in a temporary DB."""
from contextlib import contextmanager
import hashlib
from http.client import HTTPConnection
import json
from pathlib import Path
import secrets
import subprocess as sp
import time

from media_flow import free_port
from worker_flow import isolated


def run(root, env):
    binary = Path("target/debug/ytmdl-server").resolve(strict=True)
    port = free_port()
    for folder in ("library", "staging"):
        (root / folder).mkdir()
    token = root / "setup"
    token.write_text(secrets.token_hex(20))
    token.chmod(0o600)
    config = dict(env, TZ="Europe/Berlin", MUSICDL_YTDLP="/usr/bin/false", MUSICDL_LIBRARY=str(root / "library"),
                  MUSICDL_STAGING_DIR=str(root / "staging"),
                  YTMDL_SETUP_TOKEN_FILE=str(token), YTMDL_RUST_MIGRATE="1",
                  YTMDL_AUTH_DATABASE_URL=f"postgresql://localhost/postgres?host={root}&sslmode=disable",
                  YTMDL_RUST_LISTEN=f"127.0.0.1:{port}", MUSICDL_UPDATE_CHECKS_ENABLED="false",
                  YTDM_DEEZER_API_BASE_URL="http://127.0.0.1:1", YTDM_YTMUSIC_BASE_URL="http://127.0.0.1:1",
                  YTMDL_RUST_LRCLIB="http://127.0.0.1:1/", MUSICDL_SUBSCRIPTIONS_ENABLED="false")

    def sql(statement):
        return sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root), "-d", "postgres"],
                               input=statement, env=env, text=True).strip()

    def until(statement):
        for _ in range(200):
            if sql(statement) == "t":
                return
            time.sleep(.1)
        raise TimeoutError(statement)

    def request(path, cookie=""):
        conn = HTTPConnection("127.0.0.1", port, timeout=10)
        try:
            conn.request("GET", "/api/v1/" + path, headers={"Cookie": cookie})
            response = conn.getresponse()
            return response.status, json.loads(response.read())
        finally:
            conn.close()

    @contextmanager
    def server(**more):
        proc = sp.Popen([binary, "serve"], env=dict(config, **more), cwd=root)
        try:
            for _ in range(300):
                assert proc.poll() is None, "server exited"
                try:
                    request("health?scope=essential")
                    break
                except OSError:
                    time.sleep(.05)
            else:
                raise TimeoutError("server did not start")
            yield
        finally:
            proc.terminate()
            proc.wait(timeout=15)
        assert proc.returncode == 0

    tokens = {}

    def get(user, query="", status=200):
        actual, body = request("library/mixes" + query, "ytmdl_session=" + tokens[user])
        assert actual == status, (user, query, actual)
        return body.get("data")

    with server():
        pass
    for user in ("one", "two", "away"):
        tokens[user] = secrets.token_hex(32)
        sql(f"""INSERT INTO users(id,username,display_name,password_hash,role,enabled,created_at,updated_at)
            VALUES ('{user}','{user}','','x','user',true,now(),now());
            INSERT INTO sessions(id,user_id,token_hash,created_at,expires_at,last_seen_at) VALUES ('{user}','{user}',
            '{hashlib.sha256(tokens[user].encode()).hexdigest()}',now(),now()+interval '1 day',now())""")
    sql("""UPDATE sessions SET expires_at=now()-interval '1 hour' WHERE id='away';
        INSERT INTO artists (id,name,provider,source_id,genres_json,created_at,updated_at)
        SELECT 'a'||i,'Artist '||i,'test','a'||i,'["A","B","C","D","E"]',now(),now() FROM generate_series(1,8) i;
        INSERT INTO tracks(id,artist_id,title,identity_key,year,created_at,updated_at)
        SELECT 't'||i,'a'||(1+i%8),'Song '||i,'i'||i,1996,now(),now() FROM generate_series(1,80) i;
        INSERT INTO files(id,track_id,path,created_at,updated_at)
        SELECT 'f'||i,'t'||i,'song-'||i,now(),now() FROM generate_series(1,80) i;
        INSERT INTO favorite_tracks SELECT 'one','t'||i,now()-interval '61 days' FROM generate_series(1,24) i;
        INSERT INTO listening_history SELECT 'one','t'||i,5,now()-interval '100 days' FROM generate_series(1,42) i""")
    # A cached answer is recognizable by this mark.
    marked = """UPDATE mix_feeds SET feed='[{"id":"'||user_id||'"},{},{},{},{}]'"""

    with server(YTMDL_RUST_MIXES="0"):
        live = {user: get(user) for user in ("one", "two")}
        assert sql("SELECT count(*) FROM mix_feeds") == "0"
    with server():
        # Nobody has visited yet.
        until("SELECT count(feed)=2 FROM mix_feeds")
        assert sql("SELECT string_agg(user_id||time_zone,',' ORDER BY user_id) FROM mix_feeds") \
            == "oneEurope/Berlin,twoEurope/Berlin"
        for user in live:
            assert get(user) == live[user] and get(user, "?preview=1") == live[user][:4]
        kinds = {user: {mix["kind"] for mix in live[user]} for user in live}
        assert "favorites" in kinds["one"] and "favorites" not in kinds["two"]

        sql(marked)
        for user in live:
            assert get(user)[0] == {"id": user} and len(get(user)) == 5
            assert len(get(user, "?preview=1")) == 4
            assert get(user, "?tz=Europe/Berlin")[0] == {"id": user}
        get("one", "?tz=bad", 400)
        # Another zone has its own feed. The preview has the full one prepared.
        assert get("one", "?preview=1&tz=Asia/Tokyo")[0] != {"id": "one"}
        until("SELECT count(feed)=1 FROM mix_feeds WHERE time_zone='Asia/Tokyo'")
        assert sql("SELECT count(*) FROM mix_feeds WHERE user_id='two'") == "1"
        print("warm feeds per account and time zone passed", flush=True)

        # An exclusion counts at once, and only for its account.
        sql("INSERT INTO listening_exclusions(id,user_id,kind,artist_id) VALUES ('x','one','artist','a1')")
        fresh = get("one", "?preview=1")
        assert len(fresh) == 4 and fresh[0] != {"id": "one"} and fresh != live["one"][:4]
        assert get("one")[:4] == fresh
        assert get("two")[0] == {"id": "two"}
        # A first new play must not make a pre-clear feed valid again.
        sql(marked + """; DELETE FROM listening_history WHERE user_id='one';
            INSERT INTO listening_history VALUES ('one','t42',1,now())""")
        assert get("one")[0] != {"id": "one"}

        # So does a new day, a damaged row, an empty feed and a cleared history.
        for change in ("slot='2000-01-01|0'", "feed='{'", "feed='[]'"):
            sql(marked + "; UPDATE mix_feeds SET " + change)
            assert get("two") == live["two"], change

        # New favorites are picked up later, in the background.
        taste = sql("SELECT taste FROM mix_feeds WHERE user_id='two'")
        sql("""INSERT INTO favorite_tracks SELECT 'two','t'||i,now() FROM generate_series(1,24) i;
            UPDATE mix_feeds SET computed_at=now()-interval '11 minutes' WHERE user_id='two';
            DELETE FROM mix_feeds WHERE time_zone='Asia/Tokyo'""")
        get("one", "?preview=1&tz=Asia/Tokyo")
        until("""SELECT feed LIKE '%"favorites"%' FROM mix_feeds WHERE user_id='two'""")
        assert "favorites" in {mix["kind"] for mix in get("two")}
        assert sql("SELECT taste FROM mix_feeds WHERE user_id='two'") != taste

        sql("DELETE FROM users WHERE id='two'")
        assert sql("SELECT count(*) FROM mix_feeds WHERE user_id='two'") == "0"
        # Without the table every visit computes its own.
        sql("DROP TABLE mix_feeds")
        assert get("one", "?preview=1") == get("one")[:4]
        print("invalidation, refresh and fallback passed")


if __name__ == "__main__":
    isolated(run)
