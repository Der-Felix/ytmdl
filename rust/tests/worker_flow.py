"""Standalone Rust HTTP -> Postgres -> mock source -> verified silent file."""
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import subprocess as sp
import tempfile
from threading import Thread
import time

from media_flow import free_port, prepare, signed_in
from provider_flow import Provider


def run(root, env):
    binary = Path("target/debug/ytmdl-server").resolve(strict=True)
    port = free_port()
    for folder in ("library", "staging"):
        (root / folder).mkdir()
    sp.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo",
            "-t", "15", "-c:a", "libopus", str(root / "silent.webm")], check=True, env=env)
    tool = root / "fixture"
    tool.write_text("""#!/bin/sh
set -eu
root=$(dirname "$0")
case "$*" in
  *"playlist:channel_id -- https://www.youtube.com/@fixture"|*"playlist:channel_id -- https://www.youtube.com/c/fixture"|*"playlist:channel_id -- https://www.youtube.com/user/fixture") test -z "${YTMDL_AUTH_DATABASE_URL:-}"; echo UCfixture; exit 0;;
  *"playlist:channel_id -- https://www.youtube.com/@invalid") echo NA; exit 0;;
  *"playlist:channel_id -- https://www.youtube.com/@unavailable") exit 7;;
  *--version*) exit 0;;
  *--cookies*) ;;
  *) exit 9;;
esac
test -z "${YTMDL_AUTH_DATABASE_URL:-}"
case "$*" in
  *--no-simulate*) echo transfer >> "$root/calls"; cp "$root/silent.webm" source.webm;;
  *--dump-json*) echo '{"id":"fixture0001","title":"Example - First","artist":"Example","track":"First","duration":15,"webpage_url":"https://www.youtube.com/watch?v=fixture0001","formats":[{"format_id":"251","acodec":"opus","vcodec":"none","abr":110,"ext":"webm"}]}' ;;
  *) exit 8;;
esac
""")
    tool.chmod(0o700)
    def sql(statement):
        return sp.check_output(["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(root),
                                "-d", "postgres", "-c", statement], env=env).decode().strip()

    mock = ThreadingHTTPServer(("127.0.0.1", 0), Provider)
    Thread(target=mock.serve_forever, daemon=True).start()
    config = dict(env, **prepare(root), MUSICDL_YTDLP=str(tool), YTMDL_RUST_FPCALC="/usr/bin/false",
                  YTMDL_RUST_LRCLIB=f"http://127.0.0.1:{mock.server_port}/",
                  YTMDL_RUST_STANDALONE="1", YTMDL_RUST_MIGRATE="1",
                  YTMDL_RUST_JOB_CONTROLS="1", YTMDL_RUST_WORKER="1",
                  YTMDL_AUTH_DATABASE_URL=f"postgresql://localhost/postgres?host={root}&sslmode=disable",
                  YTMDL_RUST_LISTEN=f"127.0.0.1:{port}",
                  YTMDL_RUST_DEEZER=f"http://127.0.0.1:{mock.server_port}",
                  YTMDL_LIBRARY_ROOT=str(root / "library"), YTMDL_STAGING_ROOT=str(root / "staging"))
    (root / "worker.yml").write_text("""
library:
  path: ./library
  lyrics_enabled: true
downloads:
  staging_dir: ./staging
providers:
  spotify:
    enabled: false
  youtube:
    enabled: false
  soundcloud:
    enabled: false
update:
  enabled: false
""")
    config["YTDM_DEEZER_API_BASE_URL"] = config.pop("YTMDL_RUST_DEEZER")
    config["YTDM_YTMUSIC_BASE_URL"] = config["YTDM_DEEZER_API_BASE_URL"]
    for key in ("YTMDL_RUST_STANDALONE", "YTMDL_RUST_JOB_CONTROLS", "YTMDL_RUST_WORKER",
                "YTMDL_LIBRARY_ROOT", "YTMDL_STAGING_ROOT", "YTMDL_RUST_MEDIA"):
        del config[key]
    # Reject nested storage, including a future cookie folder under an alias.
    (root / "alias").symlink_to(root / "library", target_is_directory=True)
    for override in ({"YTMDL_RUST_WEB_ROOT": str(root)},
                     {"YTMDL_RUST_MEDIA_COOKIES": str(root / "alias" / "new")},
                     {"YTMDL_RUST_WEB_ROOT": str(root / "library")}):
        failed = sp.run([binary, "serve", "--config", "worker.yml"], env=config | override,
                        cwd=root, capture_output=True, timeout=5)
        assert failed.returncode and b"separate" in failed.stderr, "unsafe roots accepted"
    proc = sp.Popen([binary, "serve", "--config", "worker.yml"], env=config, cwd=root)
    try:
        for _ in range(300):
            assert proc.poll() is None, "server exited"
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                break
            except OSError:
                time.sleep(.05)
        from routes import check
        check(port)
        jar = signed_in(sql)
        headers = {"Cookie": "; ".join(f"{k}={v}" for k, v in jar.items()),
                   "X-CSRF-Token": jar["ytmdl_csrf"], "Content-Type": "application/json"}

        for path in ("@fixture", "c/fixture", "user/fixture"):
            conn = HTTPConnection("127.0.0.1", port, timeout=5)
            conn.request("GET", "/api/v1/resolve?url=youtube.com/" + path + "%3Fignored=1", headers=headers)
            response = conn.getresponse()
            assert response.status == 200, response.status
            assert json.loads(response.read())["data"]["id"] == "UCfixture"
            conn.close()

        for path, code in (("@invalid", "ARTIST_NOT_FOUND"), ("@unavailable", "PROVIDER_UNAVAILABLE"),
                           ("user/bad%2520name", "INVALID_REQUEST")):
            conn = HTTPConnection("127.0.0.1", port, timeout=5)
            conn.request("GET", "/api/v1/resolve?url=youtube.com/" + path, headers=headers)
            response = conn.getresponse()
            assert json.loads(response.read())["error"]["code"] == code, response.status
            conn.close()

        def submit(track_id):
            connection = HTTPConnection("127.0.0.1", port, timeout=5)
            connection.request("POST", "/api/v1/downloads/track",
                               json.dumps(dict(track_id=track_id, release_id="7")), headers)
            response = connection.getresponse()
            data = json.loads(response.read())
            connection.close()
            assert response.status == 202, (response.status, data.get("error", {}).get("code"))
            return data["data"]["id"]

        def wait(key, expected):
            for _ in range(180):
                result = sql(f"SELECT status,completed,skipped,failed,error_code FROM jobs WHERE id='{key}'")
                if result.startswith(("completed|","failed|","cancelled|")):
                    break
                time.sleep(.1)
            assert result.startswith(expected), (result, sql(f"SELECT status,error_code FROM job_items WHERE job_id='{key}'"))

        connection = HTTPConnection("127.0.0.1", port, timeout=5)
        connection.request("POST", "/api/v1/jobs/provider-pause/probe", "{}", headers)
        response = connection.getresponse()
        assert response.status == 200 and json.loads(response.read())["data"]["pause_ended"] is False
        connection.close()
        wait(submit("11"), "completed|1|0|0")
        wait(submit("11"), "completed|0|1|0")
        wait(submit("999"), "failed|")
        assert sql("SELECT count(*) FROM files") == "1"
        assert sql("SELECT title FROM tracks") == "First"
        assert (root / "calls").read_text().splitlines() == ["transfer"]
        assert not list((root / "staging").iterdir())
        assert len(list((root / "library").rglob("*.opus"))) == 1
        print("Standalone job, session, silent transfer, tagging, placement, dedup and wrong ID rejection passed")
    finally:
        proc.terminate()
        proc.wait(timeout=15)
        mock.shutdown()
        mock.server_close()
    assert proc.returncode == 0


def isolated(run):
    with tempfile.TemporaryDirectory(prefix="ytmdl-worker.", dir="/tmp") as work:
        root = Path(work)
        env = dict(LC_ALL="C", PATH=os.environ["PATH"], HOME=work, HTTP_PROXY="http://127.0.0.1:1",
                   HTTPS_PROXY="http://127.0.0.1:1", NO_PROXY="127.0.0.1,localhost")
        pg = Path(sp.check_output(["pg_config", "--bindir"], text=True).strip())
        sp.run([pg / "initdb", "-D", root / "db", "--auth-local=trust", "--auth-host=reject",
                "--no-locale", "-E", "UTF8"], check=True, env=env, stdout=sp.DEVNULL)
        ctl = [pg / "pg_ctl", "-D", root / "db"]
        sp.run([*ctl, "-l", root / "pg.log", "-o", f"-c shared_buffers=12MB -c max_connections=35 -c listen_addresses='' -k {work}", "start"],
               check=True, env=env, stdout=sp.DEVNULL)
        try:
            run(root, env)
        finally:
            sp.run([*ctl, "-m", "fast", "stop"], check=True, env=env, stdout=sp.DEVNULL)


if __name__ == "__main__":
    isolated(run)
