"""Run from rust/ after cargo build --release. Uses only a temporary socket DB."""
from concurrent.futures import ThreadPoolExecutor
from http.client import HTTPConnection
import json
import statistics
import os
from pathlib import Path
import secrets
import socket
import subprocess as sp
import time

from media_flow import signed_in
from worker_flow import isolated, free_port


def run(root, env, *, scenario=None):
    profile = os.environ.get("SOAK_SERVER_PROFILE", "release")
    assert profile in ("debug", "release")
    binary = (Path("target") / profile / "ytmdl-server").resolve(strict=True)
    port = free_port()
    for folder in ("library", "staging"):
        (root / folder).mkdir()
    token = root / "setup"
    token.write_text(secrets.token_hex(20))
    token.chmod(0o600)
    config = dict(env, MUSICDL_YTDLP="/usr/bin/false", MUSICDL_LIBRARY=str(root / "library"),
                  MUSICDL_STAGING_DIR=str(root / "staging"),
                  YTMDL_SETUP_TOKEN_FILE=str(token), YTMDL_RUST_MIGRATE="1",
                  YTMDL_AUTH_DATABASE_URL=f"postgresql://localhost/postgres?host={root}&sslmode=disable",
                  YTMDL_RUST_LISTEN=f"127.0.0.1:{port}", MUSICDL_UPDATE_CHECKS_ENABLED="false",
                  YTDM_DEEZER_API_BASE_URL="http://127.0.0.1:1", YTDM_YTMUSIC_BASE_URL="http://127.0.0.1:1",
                  YTMDL_RUST_LRCLIB="http://127.0.0.1:1/", MUSICDL_SUBSCRIPTIONS_ENABLED="false")
    proc = sp.Popen([binary, "serve"], env=config, cwd=root)
    try:
        for _ in range(300):
            assert proc.poll() is None, "server exited"
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                time.sleep(.05)
        else:
            raise TimeoutError("server did not start")

        def sql(statement):
            return sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root),
                                    "-d", "postgres"], input=statement, env=env, text=True).strip()

        cookies = signed_in(sql)
        sql("""INSERT INTO artist_subscriptions
                (id,provider,artist_source_id,artist_name,next_sync_at,created_at,updated_at,download_priority,enabled)
                SELECT 'bench'||i,'deezer',i::text,'Test '||lpad(i::text,4,'0'),now()+interval '1 day',
                now(),now(),1,true FROM generate_series(1,1000) i;
        """)
        headers = {"Cookie": "; ".join(f"{k}={v}" for k, v in cookies.items()),
                   "X-CSRF-Token": cookies["ytmdl_csrf"], "Content-Type": "application/json"}
        if scenario is not None:
            scenario(sql, port, headers)
            return
        seconds = int(os.getenv("SOAK_SECONDS", "300"))
        assert seconds >= 1
        start = time.monotonic()

        def client(index):
            conn = HTTPConnection("127.0.0.1", port, timeout=10)
            durations = []
            try:
                while time.monotonic() - start < seconds:
                    before = time.monotonic()
                    if index == 0:
                        body = {"ids": [f"bench{i}" for i in range(1, 21)],
                                "patch": {"enabled": bool(len(durations) % 2)}}
                        conn.request("PATCH", "/api/v1/subscriptions/batch", json.dumps(body), headers)
                    else:
                        offset = ((len(durations) + index) % 2) * 500
                        conn.request("GET", f"/api/v1/subscriptions?limit=500&offset={offset}&include_total=1",
                                     headers=headers)
                    response = conn.getresponse()
                    raw = response.read()
                    assert response.status == 200, (index, response.status)
                    page = json.loads(raw)
                    if index:
                        assert len(page["data"]) == 500 and page["meta"]["total"] == 1000
                    durations.append((time.monotonic() - before) * 1000)
                    time.sleep(.5 if index == 0 else .15)
                return durations
            finally:
                conn.close()

        rss = []
        with ThreadPoolExecutor(max_workers=8) as pool:
            jobs = [pool.submit(client, i) for i in range(8)]
            while not all(job.done() for job in jobs):
                rss.append(int(sp.check_output(["ps", "-p", str(proc.pid), "-o", "rss="])))
                time.sleep(1)
            writes, *reads = [job.result() for job in jobs]
        assert sql("SELECT count(*) FROM artist_subscriptions WHERE enabled") == (
            "980" if len(writes) % 2 else "1000")
        times = sum(reads, [])
        print(f"{seconds}s, {len(times)} reads, {len(writes)} writes, "
              f"read p95 {statistics.quantiles(times, n=100)[94]:.1f} ms, "
              f"RSS peak/end {max(rss)/1024:.1f}/{rss[-1]/1024:.1f} MiB")
    finally:
        proc.terminate()
        proc.wait(timeout=15)
    assert proc.returncode == 0


if __name__ == "__main__":
    if os.getenv("SOAK_MIXES") == "1":
        from mix_latency import measure
        isolated(lambda root, env: run(root, env, scenario=measure))
    else:
        isolated(run)
