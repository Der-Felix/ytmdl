"""Finished downloads wait in staging for the library, also across a killed server.

Runs target/debug/ytmdl-server with a disposable PostgreSQL, loopback metadata and a
mock yt-dlp that copies silent files. No provider or production access.
"""
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import signal
import socket
import subprocess as sp
import tempfile
from threading import Thread
import time

from media_flow import free_port, prepare, signed_in
from provider_flow import Provider

RUST = Path(__file__).resolve().parents[1]
GUARD = "staging-fixture"
TOOL = r"""#!/bin/sh
set -eu
root=$(dirname "$0")
case "$*" in
  *--version*) exit 0;;
  *First*|*fixture0001*) n=1 name=First artist=Example seconds=15;;
  *Second*|*fixture0002*) n=2 name=Second artist=Other seconds=20;;
  *Third*|*fixture0003*) n=3 name=Third artist=Example seconds=25;;
  *) exit 9;;
esac
case "$*" in
  *--no-simulate*)
    echo $n >> "$root/calls"
    [ ! -e "$root/broken" ] || { echo "ERROR: unable to download video data: HTTP Error 500" >&2; exit 1; }
    cp "$root/$seconds.webm" source.webm;;
  *--dump-json*) echo '{"id":"fixture000'$n'","title":"'$artist' - '$name'","artist":"'$artist'","track":"'$name'","duration":'$seconds',"webpage_url":"https://www.youtube.com/watch?v=fixture000'$n'","formats":[{"format_id":"251","acodec":"opus","vcodec":"none","abr":110,"ext":"webm"}]}';;
  *) exit 8;;
esac
"""


def run(root, env):
    library, staging = root / "library", root / "staging"
    library.mkdir()
    staging.mkdir()
    for seconds in (15, 20, 25):
        sp.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-t", str(seconds),
                "-c:a", "libopus", str(root / f"{seconds}.webm")], check=True, env=env)
    tool = root / "fixture"
    tool.write_text(TOOL)
    tool.chmod(0o700)
    marker = library / ".ytmdl-storage-id"
    online = lambda: marker.write_text(f"ytmdl-storage:{GUARD}")

    def sql(statement):
        return sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root),
                                "-d", "postgres", "-c", statement], env=env).decode().strip()

    def until(check, what, seconds=40):
        end = time.monotonic() + seconds
        while not check():
            assert time.monotonic() < end, (what, sql(
                "SELECT label,status,error_code,attempts,staged_sha256<>'' FROM job_items ORDER BY created_at"))
            time.sleep(.1)

    mock = ThreadingHTTPServer(("127.0.0.1", 0), Provider)
    Thread(target=mock.serve_forever, daemon=True).start()
    (root / "worker.yml").write_text("""
library: {path: ./library, lyrics_enabled: false}
downloads: {staging_dir: ./staging, allow_offline_staging: true, max_retries: 1}
providers: {spotify: {enabled: false}, youtube: {enabled: false}, soundcloud: {enabled: false}}
update: {enabled: false}
""")
    port = free_port()
    api = f"http://127.0.0.1:{mock.server_port}"
    config = dict(env, **prepare(root), MUSICDL_YTDLP=str(tool), MUSICDL_STORAGE_GUARD_ID=GUARD,
                  YTMDL_RUST_MIGRATE="1", YTMDL_RUST_LISTEN=f"127.0.0.1:{port}",
                  YTMDL_AUTH_DATABASE_URL=f"postgresql://localhost/postgres?host={root}&sslmode=disable",
                  YTDM_DEEZER_API_BASE_URL=api, YTDM_YTMUSIC_BASE_URL=api)
    del config["YTMDL_RUST_MEDIA"]
    server = None

    def start(**more):
        nonlocal server
        server = sp.Popen([RUST / "target/debug/ytmdl-server", "serve", "--config", "worker.yml"],
                          env=config | more, cwd=root)

        def listening():
            assert server.poll() is None, "server exited"
            with socket.socket() as probe:
                return probe.connect_ex(("127.0.0.1", port)) == 0
        until(listening, "server start")

    def kill():
        server.send_signal(signal.SIGKILL)
        server.wait()

    def call(method, path, body, status):
        connection = HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request(method, "/api/v1/" + path, body and json.dumps(body), headers)
        response = connection.getresponse()
        data = json.loads(response.read())
        connection.close()
        assert response.status == status, (path, response.status, data.get("error"))
        return data["data"]

    def submit(track):
        """Returns job and item ID."""
        job = call("POST", "downloads/track", dict(track_id=track, release_id="7"), 202)["id"]
        until(lambda: sql(f"SELECT id FROM job_items WHERE job_id='{job}'"), "catalogue lookup")
        return job, sql(f"SELECT id FROM job_items WHERE job_id='{job}'")

    row = lambda item, columns="status": sql(f"SELECT {columns} FROM job_items WHERE id='{item}'")
    calls = lambda: sorted((root / "calls").read_text().split())
    folders = lambda: {p.name for p in staging.iterdir()}
    try:
        # The library is away: downloads finish into staging and wait.
        start()
        jar = signed_in(sql)
        headers = {"Cookie": "; ".join(f"{k}={v}" for k, v in jar.items()),
                   "X-CSRF-Token": jar["ytmdl_csrf"], "Content-Type": "application/json"}
        (_, first), (_, second), (third_job, third) = (submit(t) for t in ("11", "12", "13"))
        items = [first, second, third]
        for item in items:
            until(lambda: row(item) == "waiting_for_storage", "staging")
            record = json.loads((staging / item / "finalise.json").read_text())
            audio = staging / item / record["audio"]
            assert row(item, "attempts,staged_sha256,staged_size,staging_relpath") == \
                f"1|{record['sha256']}|{audio.stat().st_size}|{item}/{audio.name}"
            assert sorted(p.name for p in audio.parent.iterdir()) == ["audio.opus", "finalise.json"]
        assert calls() == ["1", "2", "3"] and not list(library.iterdir())
        assert sql("SELECT count(*) FROM files") == "0"
        print("offline staging passed", flush=True)

        # A killed server leaves the results. One is damaged, one folder is not ours to judge.
        kill()
        data = bytearray((staging / second / "audio.opus").read_bytes())
        data[-1] ^= 1
        (staging / second / "audio.opus").write_bytes(data)
        unknown = "f" * 32
        (staging / unknown).mkdir()
        (staging / unknown / "keep").write_bytes(bytes(1000))
        start()
        time.sleep(7)
        assert folders() == {*items, unknown} and calls() == ["1", "2", "3"]
        assert all(row(i, "status,attempts") == "waiting_for_storage|1" for i in items)
        call("DELETE", f"jobs/{third_job}", None, 200)
        until(lambda: third not in folders(), "cleanup after cancel")

        # Back online the intact result only moves. The damaged one is fetched again,
        # and while that fails its row no longer claims a staged result.
        (root / "broken").touch()
        online()
        until(lambda: row(first) == "completed", "move after restart")
        until(lambda: row(second) == "retry_wait", "second download")
        assert row(second, "staged_sha256") == "", "row still claims a staged result"
        assert row(first, "attempts") == "1" and calls().count("1") == 1
        (root / "broken").unlink()
        sql(f"UPDATE job_items SET next_retry_at=now() WHERE id='{second}'")
        until(lambda: row(second) == "completed", "repeated download")
        until(lambda: folders() == {unknown}, "cleanup after completion")
        assert sql("SELECT count(*) FROM files") == "2" and len(list(library.rglob("*.opus"))) == 2
        print("restart, move, damage and cancel passed", flush=True)

        # Startup removes what a finished item left. The quota holds new downloads back.
        kill()
        (staging / first).mkdir()
        (staging / first / "left").touch()
        before = calls()
        start(YTDM_STAGING_MAX_BYTES="999")
        # The port answers before the queue has recovered.
        until(lambda: folders() == {unknown}, "startup cleanup")
        _, item = submit("13")
        until(lambda: row(item) == "waiting_for_space", "quota")
        assert calls() == before
        (staging / unknown / "keep").write_bytes(b"")
        until(lambda: row(item) == "completed", "download after space returned")
        until(lambda: folders() == {unknown}, "final cleanup")
        assert calls() == sorted([*before, "3"])
        print("startup cleanup and quota passed", flush=True)
        server.terminate()
        assert server.wait(15) == 0
    finally:
        if server and server.poll() is None:
            kill()
        mock.shutdown()
        mock.server_close()


def main():
    with tempfile.TemporaryDirectory(prefix="ytmdl-staging.", dir="/tmp") as work:
        root = Path(work)
        env = dict(LC_ALL="C", PATH=os.environ["PATH"], HOME=work, HTTP_PROXY="http://127.0.0.1:1",
                   HTTPS_PROXY="http://127.0.0.1:1", NO_PROXY="127.0.0.1,localhost")
        pg = Path(sp.check_output(["pg_config", "--bindir"], text=True).strip())
        sp.run([pg / "initdb", "-D", root / "db", "--auth-local=trust", "--auth-host=reject",
                "--no-locale", "-E", "UTF8"], check=True, env=env, stdout=sp.DEVNULL)
        ctl = [pg / "pg_ctl", "-D", root / "db"]
        sp.run([*ctl, "-l", root / "pg.log", "-w", "-o",
                f"-c shared_buffers=12MB -c max_connections=35 -c listen_addresses='' -k {work}", "start"],
               check=True, env=env, stdout=sp.DEVNULL)
        try:
            run(root, env)
        finally:
            sp.run([*ctl, "-m", "immediate", "stop"], check=True, env=env, stdout=sp.DEVNULL)


if __name__ == "__main__":
    main()
