"""Subscription syncs for Spotify, YouTube Music and Deezer without a Go server.

Usage: python3 tests/subscriptions_providers.py [server binary]
Uses the loopback catalogues of providers_flow.py and a disposable PostgreSQL.
A trigger cancels every job on insert, so nothing is resolved or downloaded.
"""

from contextlib import contextmanager
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import tempfile
from threading import Thread
import time

import providers_flow as fixture

ONE, TWO = fixture.ONE, fixture.TWO
# The fixture derives the ISRC from the track ID: "X" + "T1232400001".
HELD, RETRY, NEW = "T1232400001", "T1232400002", "T1232400003"


def prepare_catalogue():
    album, track = fixture.spotify_album, fixture.spotify_track
    fixture.CATALOGUE[:] = [
        album("Main1", "Main"),
        album("Guest1", "Guest", artists=[TWO]),
        album("Single1", "Single", "single", 1),
        album("Gone1", "Gone"),
        album("Swap1", "Swapped"),
    ]
    fixture.ALBUMS.update(
        Main1=(
            album("Main1", "Main"),
            [
                track(HELD, "Held", 1),
                track(RETRY, "Retry", 2),
                track(NEW, "New", 3),
            ],
        ),
        Guest1=(
            album("Guest1", "Guest", artists=[TWO]),
            [track("T1232400009", "Foreign", 1, artists=[TWO])],
        ),
        Swap1=(album("Other1", "Swapped"), [track("T1232400008", "Wrong", 1)]),
    )


SEED = f"""
INSERT INTO settings(key,value,updated_at) VALUES ('subscriptions.include_appearances','false',now());
-- The same IDs under Deezer must not influence a Spotify sync.
INSERT INTO releases(id,title,provider,source_id,created_at,updated_at)
 VALUES ('foreign','Foreign','deezer','Main1',now(),now());
INSERT INTO tracks(id,title,isrc,identity_key,created_at,updated_at)
 VALUES ('held','Held','X{HELD}','held',now(),now());
INSERT INTO files(id,track_id,path,created_at,updated_at) VALUES ('file','held','held.flac',now(),now());
INSERT INTO jobs(id,type,status,priority,metadata_provider,target_id,created_at,updated_at) VALUES
 ('failed-spotify','release','failed',1,'spotify','Main1',now(),now()),
 ('failed-deezer','release','failed',1,'deezer','Main1',now(),now()),
 ('open-deezer','release','queued',1,'deezer','Main1',now(),now());
UPDATE jobs SET paused=true WHERE id='open-deezer';
INSERT INTO job_items(id,job_id,position,status,track_json,error_code,created_at,updated_at) VALUES
 ('a','failed-spotify',1,'failed','{{"source_id":"{RETRY}"}}','MATCH_FAILED',now(),now()),
 ('b','failed-deezer',1,'failed','{{"source_id":"{NEW}"}}','MATCH_FAILED',now(),now());
CREATE FUNCTION cancel_sync() RETURNS trigger LANGUAGE plpgsql AS $$
 BEGIN UPDATE jobs SET status='cancelled' WHERE id=NEW.id; RETURN NEW; END $$;
CREATE TRIGGER cancel_sync AFTER INSERT ON jobs FOR EACH ROW EXECUTE FUNCTION cancel_sync();
INSERT INTO artist_subscriptions(id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,
  enabled,auto_download,release_filter)
 SELECT id,provider,source,'Fixture',now()+interval '9 days',now(),now(),true,true,'{{"albums":true}}'
 FROM (VALUES ('spotify','spotify','One1'),('ytmusic','ytmusic','UCone'),('deezer','deezer','41'),
  ('busy','spotify','Busy1'),('unknown','soundcloud','1')) AS v(id,provider,source);
"""


class Go(BaseHTTPRequestHandler):
    """Stands in for the paired Go scheduler and only records requests."""

    def log_message(self, *args):
        pass

    def do_POST(self):
        self.server.calls.append(self.path)
        raw = json.dumps(dict(data=dict(id="from-go"))).encode()
        self.send_response(202)
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)


class Client:
    def __init__(self, port, jar):
        self.port, self.jar = port, jar

    def send(self, path, method="GET", body=None):
        headers = {"X-CSRF-Token": self.jar.get("ytmdl_csrf", "")}
        headers["Cookie"] = "; ".join(f"{k}={v}" for k, v in self.jar.items())
        if body is not None:
            body = json.dumps(body)
            headers["Content-Type"] = "application/json"
        conn = http.client.HTTPConnection("127.0.0.1", self.port, timeout=20)
        conn.request(method, "/api/v1/" + path, body, headers)
        res = conn.getresponse()
        data = json.loads(res.read())
        for cookie in res.headers.get_all("Set-Cookie", []):
            name, value = cookie.split(";")[0].split("=", 1)
            self.jar[name] = value
        conn.close()
        return res.status, data

    def sync(self, key):
        status, body = self.send(f"subscriptions/{key}/sync", "POST")
        assert status == 202 and body["data"]["syncing"], (key, status, body)
        return self.result(key)

    def result(self, key):
        for _ in range(200):
            detail = self.send("subscriptions/" + key)[1]["data"]
            if "last_result" in detail and not detail["subscription"]["syncing"]:
                return detail
            if detail["subscription"].get("last_sync_status") == "failed":
                return detail
            time.sleep(0.05)
        raise AssertionError((key, "did not finish", detail))


@contextmanager
def running(binary, env, jar):
    port = fixture.free_port()
    env = dict(env, YTMDL_RUST_LISTEN=f"127.0.0.1:{port}")
    process = subprocess.Popen([binary], env=env)
    try:
        client = Client(port, jar)
        for _ in range(200):
            try:
                client.send("auth/status")
                break
            except ConnectionRefusedError:
                assert process.poll() is None, "server stopped"
                time.sleep(0.05)
        yield client
    finally:
        process.terminate()
        process.wait(15)


def check_standalone(client, sql):
    def delay(key):
        return float(
            sql(
                f"SELECT extract(epoch FROM next_sync_at-last_sync_at) FROM artist_subscriptions WHERE id='{key}'"
            )
        )

    def jobs(provider):
        return sql(
            "SELECT string_agg(target_id||':'||status,',' ORDER BY target_id) FROM jobs "
            f"WHERE metadata_provider='{provider}' AND options_json->>'origin'='subscription'"
        )

    def counts(result):
        fields = "releases_seen new_releases tracks_seen new_tracks queued_tracks skipped_tracks"
        return [result[k] for k in fields.split()]

    result = client.sync("spotify")["last_result"]
    # One held, one waiting after a failed match and one new recording.
    assert counts(result) == [1, 1, 3, 1, 1, 1], result
    assert result["artist"] == "One" and result["status"] == "partial"
    assert result["unmatched_tracks"] == 1 and result["appearances_skipped"] == 1
    assert result["copies_queued"] == 1
    # The missing and the substituted release are reported, not queued.
    assert len(result["warnings"]) == 2, result
    assert jobs("spotify") == "Main1:cancelled", jobs("spotify")
    assert delay("spotify") == 3600

    result = client.sync("ytmusic")["last_result"]
    assert counts(result) == [1, 1, 2, 2, 2, 0], result
    assert result["status"] == "success" and "warnings" not in result
    assert jobs("ytmusic") == "MPREa:cancelled"
    assert delay("ytmusic") == 86400

    # A rate limit ends the run without queueing anything.
    detail = client.sync("busy")
    assert detail["subscription"]["last_sync_status"] == "failed", detail
    assert detail["subscription"]["last_error"] and delay("busy") == 3600
    assert jobs("spotify") == "Main1:cancelled"

    assert client.sync("deezer")["last_result"]["artist"] == "Deezer One"
    status, body = client.send("subscriptions/unknown/sync", "POST")
    assert (status, body["error"]["code"]) == (404, "PROVIDER_NOT_FOUND"), body
    print("standalone Spotify, YouTube Music and Deezer syncs passed")

    first = client.result("ytmusic")["last_result"]["started_at"]
    sql("UPDATE artist_subscriptions SET next_sync_at=now() WHERE id='ytmusic'")
    for _ in range(200):
        result = client.result("ytmusic")["last_result"]
        if result["started_at"] != first:
            break
        time.sleep(0.05)
    assert result["started_at"] != first and result["status"] == "success", result
    assert delay("ytmusic") == 86400
    print("scheduled YouTube Music sync passed")


def check_bridge(client, go, sql):
    before = sql("SELECT last_sync_at FROM artist_subscriptions WHERE id='spotify'")
    for key in ("spotify", "ytmusic"):
        status, body = client.send(f"subscriptions/{key}/sync", "POST")
        assert status == 202 and body["data"]["id"] == "from-go", (status, body)
    assert go.calls == [
        f"/api/v1/subscriptions/{key}/sync" for key in ("spotify", "ytmusic")
    ]
    after = sql("SELECT last_sync_at FROM artist_subscriptions WHERE id='spotify'")
    assert before == after
    print("paired mode still hands other catalogues to Go")


def main(binary):
    binary = str(Path(binary).resolve())
    bindir = subprocess.check_output(["pg_config", "--bindir"], text=True).strip()
    prepare_catalogue()
    server = fixture.start()
    go = ThreadingHTTPServer(("127.0.0.1", 0), Go)
    go.calls = []
    Thread(target=go.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(prefix="ytmdl-subs-", dir="/tmp") as folder:
        root = Path(folder).resolve()
        quiet = dict(check=True, stdout=subprocess.DEVNULL)
        initdb = [bindir + "/initdb", "-D", root / "db", "--auth-local=trust"]
        subprocess.run([*initdb, "--no-locale", "-E", "UTF8"], **quiet)
        control = [bindir + "/pg_ctl", "-D", root / "db", "-w"]
        options = f"-c listen_addresses='' -k {root}"
        subprocess.run([*control, "-l", root / "log", "-o", options, "start"], **quiet)

        def sql(text):
            command = [bindir + "/psql", "-XqAt", "-v", "ON_ERROR_STOP=1"]
            return subprocess.check_output(
                [*command, "-h", root, "-d", "postgres", "-c", text], text=True
            ).strip()

        try:
            token = secrets.token_hex(20)
            (root / "setup").touch(mode=0o600)
            (root / "setup").write_text(token)
            for name in ("library", "staging"):
                (root / name).mkdir(mode=0o700)
            database = f"postgresql://localhost/postgres?host={root}&sslmode=disable"
            env = dict(
                fixture.environment(server),
                PATH=os.environ["PATH"],
                HOME=str(root),
                YTMDL_DB_SOCKET=str(root),
                YTMDL_DB_NAME="postgres",
                YTMDL_PROBE_DATABASE_URL=database,
                YTMDL_AUTH_DATABASE_URL=database,
                YTMDL_SETUP_TOKEN_FILE=str(root / "setup"),
                YTMDL_LIBRARY_ROOT=str(root / "library"),
                YTMDL_STAGING_ROOT=str(root / "staging"),
                YTMDL_RUST_SUBSCRIPTION_SYNC="1",
                YTMDL_RUST_JOB_CONTROLS="1",
                YTMDL_RUST_SUBSCRIPTION_SCHEDULER="1",
                YTMDL_RUST_SUBSCRIPTION_INTERVAL_SECONDS="1",
            )
            subprocess.run([binary, "migrate-local"], env=env, **quiet)
            jar = {}
            # The worker requires an executable, but these fixtures must never download media.
            alone = dict(env, YTMDL_RUST_STANDALONE="1", YTMDL_RUST_WORKER="1", MUSICDL_YTDLP="/usr/bin/false")
            with running(binary, alone, jar) as client:
                account = dict(username="tester", password=secrets.token_urlsafe(24))
                status, body = client.send(
                    "auth/setup", "POST", dict(account, setup_token=token)
                )
                assert status == 201, body
                sql(SEED)
                check_standalone(client, sql)
            upstream = f"127.0.0.1:{go.server_port}"
            paired = dict(
                env, YTMDL_GO_UPSTREAM=upstream, YTMDL_SCHEDULER_UPSTREAM=upstream
            )
            with running(binary, paired, jar) as client:
                check_bridge(client, go, sql)
        finally:
            subprocess.run([*control, "-m", "fast", "stop"], **quiet)


if __name__ == "__main__":
    here = Path(__file__).resolve().parent.parent
    main(sys.argv[1] if sys.argv[1:] else str(here / "target/debug/ytmdl-server"))
