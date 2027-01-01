"""Media session administration with synthetic cookies and a mock yt-dlp.

Run directly for a disposable PostgreSQL cluster and server:
    YTMDL_TEST_SERVER=target/debug/ytmdl-server [YTMDL_TEST_GO=original] \
        python3 tests/media_flow.py
With YTMDL_TEST_GO the same requests go to the Go server and the answers must match.
"""

import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import subprocess
import tempfile
import threading
import time

SECRET = "fixture-secret"
BASE = "/api/v1/admin/media-sessions"
TOOL = r"""#!/bin/sh
# No network. The synthetic cookie value selects the answer.
[ "$1" = --version ] && { echo 2026.01.01; exit 0; }
here=${0%/*}
while [ $# -gt 0 ]; do
  [ "$1" = --cookies ] && file=$2
  [ "$1" = -- ] && target=$2
  shift
done
[ -n "$file" ] && [ "$target" = "ytsearch1:Rick Astley Never Gonna Give You Up" ] || exit 9
[ -z "$YTMDL_AUTH_DATABASE_URL" ] || echo leak >>"$here/leak"
echo run >>"$here/runs"
fail() { echo "ERROR: [youtube] x: $1 fixture-secret $file" >&2; exit 1; }
case $(cat "$file") in
  *case-slow*) touch "$here/busy"; sleep 2 ;;
  *case-bot*) fail "Sign in to confirm you're not a bot" ;;
  *case-auth*) fail "The cookies are expired" ;;
  *case-session*) fail "The session has been rate-limited" ;;
  *case-provider*) fail "HTTP Error 429: Too Many Requests" ;;
  *case-silent*) echo '{"id":"x","formats":[{"acodec":"none","vcodec":"none"}]}'; exit 0 ;;
  *case-empty*) exit 0 ;;
esac
echo '[fixture] not json'
echo '{"id":"x","formats":[{"format_id":"1","acodec":null,"vcodec":"none"}]}'
"""


def cookies(case, account=None):
    head = "# Netscape HTTP Cookie File\n"
    if account:
        head += f"# YTMDL-Account: {account}\n"
    return (
        head + f".example.test\tTRUE\t/\tTRUE\t2147483647\tSID\t{SECRET}-case-{case}\n"
    ).encode()


def prepare(root):
    """Creates the mock tool and an external cookie file. Returns the environment."""
    home = Path(root) / "media"
    home.mkdir(mode=0o700)
    tool = home / "tool"
    tool.write_text(TOOL)
    tool.chmod(0o700)
    (home / "external").write_bytes(cookies("good"))
    return {
        "YTMDL_RUST_MEDIA": "1",
        "YTMDL_RUST_MEDIA_COOKIES": str(home / "cookies"),
        "YTMDL_RUST_MEDIA_COOKIE_FILE": str(home / "external"),
        "YTMDL_RUST_MEDIA_YTDLP": str(tool),
    }


def form(parts):
    out = b""
    for name, filename, data in parts:
        file = f'; filename="{filename}"' if filename else ""
        out += f'--b\r\nContent-Disposition: form-data; name="{name}"{file}\r\n\r\n'.encode()
        out += data + b"\r\n"
    return out + b"--b--\r\n", "multipart/form-data; boundary=b"


def check(port, sql, jar, home):
    """Runs every scenario and returns a normalized transcript."""
    home = Path(home)
    store = home / "cookies"
    log, known, raw_answers = [], {}, []

    def call(method, path="", status=200, body=None, kind=None, csrf=True, note=True):
        headers = {"Cookie": "; ".join(f"{k}={v}" for k, v in jar.items())}
        if csrf:
            headers["X-CSRF-Token"] = jar["ytmdl_csrf"]
        if isinstance(body, dict):
            body, kind = json.dumps(body).encode(), "application/json"
        if kind:
            headers["Content-Type"] = kind
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        try:
            try:
                conn.request(method, BASE + path, body, headers)
            except (BrokenPipeError, ConnectionResetError):
                pass  # A refused upload may be answered before it was sent.
            res = conn.getresponse()
            raw = res.read()
        finally:
            conn.close()
        raw_answers.append(raw)
        got = json.loads(raw) if raw else {}
        answer = got.get("data", got.get("error", {}).get("code"))
        assert res.status == status, (method, path, status, res.status, answer)
        if note:
            log.append((method, status, normal(answer)))
        return answer

    def normal(value):
        if isinstance(value, dict):
            return {
                k: normal(v if k != "id" else known.setdefault(v, f"id{len(known)}"))
                for k, v in value.items()
            }
        if isinstance(value, list):
            return [normal(v) for v in value]
        if isinstance(value, str) and re.match(r"\d{4}-\d\d-\d\dT[\d:.]+(Z|[+-]\d\d:\d\d)$", value):
            return "time"  # Go shows live times in its local zone.
        return value

    def create(name, case=None):
        made = call("POST", "", 201, {"name": name})
        if case:
            upload = call("POST", f"/{made['id']}/cookies", 200, cookies(case))
            assert upload["probe"] is None and upload["session"]["has_credentials"]
            assert upload["session"]["health_status"] == "unknown"
        return "/" + made["id"]

    def row(path, columns):
        value = sql(f"SELECT {columns} FROM media_sessions WHERE id='{path[1:]}'")
        return value.decode() if isinstance(value, bytes) else value

    def leftovers():
        return [f.name for f in store.iterdir() if f.name.startswith(".")]

    # Validation and protection of the routes.
    call("POST", "", 403, {"name": "x"}, csrf=False)
    for bad in [
        {"name": "  "},
        {"name": "x", "provider_family": "spotify"},
        {"name": "x", "account": "a\nb"},
        {"name": "x", "cookie_ref": "/etc/passwd"},
    ]:
        call("POST", "", 400, bad)
    call("GET", "/00000000-0000-4000-8000-000000000000", 404)
    made = call(
        "POST",
        "/",
        201,
        {"name": " Main ", "account": " a@example.test ", "provider_family": "youtube"},
    )
    assert made["name"] == "Main" and made["account"] == "a@example.test"
    assert not made["has_credentials"] and made["health_status"] == "unknown"
    main = "/" + made["id"]
    assert call("GET", main) == made
    call("POST", main + "/probe", 400)

    # First upload, then replacement only after a passed probe.
    for bad in [b"", b"# empty\n", b"a\tb\n", cookies("good") + b"\0"]:
        call("POST", main + "/cookies", 400, bad)
    call("POST", main + "/cookies", 400, *form([("account", None, b"x")]))
    first = call(
        "POST", main + "/cookies", 200, cookies("good", "file@example.test")
    )
    assert first["session"]["account"] == "file@example.test"
    file = store / f"{main[1:]}.cookies.txt"
    assert file.read_bytes() == cookies("good", "file@example.test")
    assert file.stat().st_mode & 0o777 == 0o600
    assert store.stat().st_mode & 0o777 == 0o700
    assert row(main, "cookie_ref") == "managed://cookies/" + main[1:]
    before = file.read_bytes()
    # Session pacing starts one process every two seconds.
    for case in ("bot", "silent", "empty"):
        answer = call("POST", main + "/cookies", 502, cookies(case))
        assert answer == "SESSION_AUTH_FAILED"
        assert file.read_bytes() == before and not leftovers()
        if case == "bot":
            # The rejected file must not be charged to the stored credentials.
            assert row(main, "health_status") == "unknown"
    sql(
        "UPDATE media_sessions SET health_status='auth_failed',consecutive_failures=3,"
        f"last_failure_at=now(),last_failure_reason='[X] login' WHERE id='{main[1:]}'"
    )
    fields = [
        ("account", None, b""),
        ("other", "c.txt", cookies("bot")),
        ("cookie_file", "b.txt", cookies("good")),
    ]
    second = call("POST", main + "/cookies", 200, *form(fields))
    assert second["probe"]["status"] == "healthy" and second["probe"]["metadata_ok"]
    view = second["session"]
    assert view["account"] == "" and view["health_status"] == "unknown"
    assert view["last_failure_reason"] == "Session authentication expired or failed"
    assert file.read_bytes() == cookies("good") and not leftovers()
    assert row(main, "consecutive_failures,health_status") == "0|unknown"

    # Explicit probes. Only failures of the session itself change its health.
    passed = create("Passed", "good")
    answer = call("POST", passed + "/probe")
    assert answer["probe"]["status"] == "healthy"
    assert answer["session"]["last_probe_ok"]
    assert answer["session"]["health_status"] == "unknown"
    call("POST", passed + "/probe", 429)
    for case, status, health, hours in [
        ("bot", "bot_challenge", "bot_challenge", 24),
        ("auth", "auth_failed", "auth_failed", None),
        ("session", "rate_limited", "rate_limited", 1 / 60),
        ("silent", "unknown", "unknown", None),
    ]:
        path = create(case.title(), case)
        answer = call("POST", path + "/probe")
        assert answer["probe"]["status"] == status, case
        view = answer["session"]
        assert view["health_status"] == health and view["last_probe_failure"]
        assert row(path, "health_status") == health
        cooldown = row(path, "extract(epoch FROM cooldown_until-now())/3600")
        assert bool(cooldown) == (hours is not None)
        if hours:
            assert abs(float(cooldown) - hours) < 0.01
    assert answer["probe"]["failure_category"] == "NO_USABLE_AUDIO_FORMATS"

    # Nothing may replace or remove a cookie file while a process uses it.
    slow = create("Slow", "slow")
    worker = threading.Thread(
        target=call, args=("POST", slow + "/probe"), kwargs={"note": False}
    )
    worker.start()
    while not (home / "busy").exists():
        time.sleep(0.01)
    assert call("GET", slow)["in_use"]
    call("POST", slow + "/cookies", 409, cookies("good"))
    call("DELETE", slow, 409)
    worker.join()
    assert not call("GET", slow, note=False)["in_use"]

    # Metadata, external file and removal.
    for bad in [{"name": ""}, {"health_status": "healthy"}, {"account": "x" * 255}]:
        call("PATCH", slow, 400, bad)
    changed = call("PATCH", slow, 200, {"name": "älter", "enabled": False})
    assert changed["name"] == "älter" and not changed["enabled"]
    legacy = "/legacy%3Adefault_cookiefile"
    external = (home / "external").read_bytes()
    plain = "/legacy:default_cookiefile"
    assert call("GET", plain)["has_credentials"]
    call("POST", plain + "/probe")
    call("PATCH", plain, 400, {"name": "x"})
    call("DELETE", plain, 400)
    call("POST", plain + "/cookies", 400, cookies("good"))
    assert (home / "external").read_bytes() == external
    listed = call("GET")
    assert [s["name"] for s in listed][-1] == "älter" and len(listed) == 8
    call("DELETE", main, 204)
    call("DELETE", main, 404)
    assert not file.exists() and row(main, "1") == ""

    # Size limits.
    line = b"#" + b"x" * 4094 + b"\n"
    full = cookies("good")
    full += line * ((25 * 2**20 - len(full)) // len(line))
    full += b"#" * (25 * 2**20 - len(full))
    big = create("Large")
    call("POST", big + "/cookies", 400, full + b"#")
    call("POST", big + "/cookies", 400, *form([("file", "a", full + b"#")]))
    call("POST", big + "/cookies", 400, *form([("file", "a", full + line * 300)]))
    call("POST", big + "/cookies", 200, *form([("file", "a", full)]))

    # A provider-wide limit pauses the family but leaves the session's health alone.
    limited = create("Limited", "provider")
    answer = call("POST", limited + "/probe")
    assert answer["probe"]["failure_category"] == "PROVIDER_RATE_LIMITED"
    assert answer["session"]["health_status"] == "unknown"

    for raw in raw_answers:
        for private in (SECRET.encode(), str(home).encode(), b"managed://"):
            assert private not in raw
    reasons = sql("SELECT string_agg(last_failure_reason,' ') FROM media_sessions")
    return log, call, legacy, reasons


def native(check_result, home, sql):
    """Guarantees of the Rust service beyond the Go behavior."""
    _, call, legacy, reasons = check_result
    assert SECRET.encode() not in reasons and str(home).encode() not in reasons
    assert not (Path(home) / "leak").exists(), "the tool saw the database address"
    # The web client escapes the colon of the external session.
    assert call("GET", legacy, note=False)["name"] == "Legacy Cookie File"
    print("media session administration, probes, cooldowns and cookie files passed")


def signed_in(sql):
    token, csrf = secrets.token_hex(32), secrets.token_hex(32)
    digest = hashlib.sha256(token.encode()).hexdigest()
    sql(f"""INSERT INTO users(id,username,display_name,password_hash,role,enabled,created_at,updated_at)
        VALUES ('media','media','Media','x','admin',true,now(),now());
        INSERT INTO sessions(id,user_id,token_hash,user_agent,ip_address,created_at,expires_at,last_seen_at)
        VALUES ('media','media','{digest}','','127.0.0.1',now(),now()+interval '1 day',now())""")
    return {"ytmdl_session": token, "ytmdl_csrf": csrf}


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def main():
    server = str(Path(os.environ["YTMDL_TEST_SERVER"]).resolve(strict=True))
    original = os.environ.get("YTMDL_TEST_GO")
    work = Path(tempfile.mkdtemp(prefix="ytmdl-media.", dir="/tmp"))
    tools = Path(subprocess.check_output(["pg_config", "--bindir"], text=True).strip())
    processes = []
    quiet = dict(stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    clean = {
        "PATH": os.environ["PATH"],
        "HOME": str(work),
        "HTTP_PROXY": "http://127.0.0.1:1",
        "HTTPS_PROXY": "http://127.0.0.1:1",
        "NO_PROXY": "127.0.0.1,localhost",
    }

    def query(db):
        def run(statement):
            command = ["psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", str(work)]
            return subprocess.check_output(
                [*command, "-d", db, "-c", statement], env=clean
            ).strip()

        return run

    def start(command, env, port, log):
        with open(work / log, "wb") as out:
            process = subprocess.Popen(
                command, env={**clean, **env}, cwd=work, stdout=out, stderr=out
            )
        processes.append(process)
        for _ in range(300):
            assert process.poll() is None, (work / log).read_text()[-2000:]
            try:
                socket.create_connection(("127.0.0.1", port), timeout=1).close()
                return process
            except OSError:
                time.sleep(0.05)
        raise AssertionError(f"{log} did not become ready")

    def url(db):
        return f"postgresql://localhost/{db}?host={work}&sslmode=disable"

    results = {}

    def native_run():
        root = work / "native"
        root.mkdir()
        query("postgres")("CREATE DATABASE native")
        subprocess.run(
            [server, "migrate-local"],
            env={**clean, "YTMDL_DB_SOCKET": str(work), "YTMDL_DB_NAME": "native"},
            check=True,
            **quiet,
        )
        sql, port = query("native"), free_port()
        jar = signed_in(sql)
        env = {
            **prepare(root),
            "YTMDL_RUST_LISTEN": f"127.0.0.1:{port}",
            "YTMDL_GO_UPSTREAM": "127.0.0.1:1",
            "YTMDL_PROBE_DATABASE_URL": url("native"),
            "YTMDL_AUTH_DATABASE_URL": url("native"),
        }
        start([server], env, port, "native.log")
        result = check(port, sql, jar, root / "media")
        native(result, root / "media", sql)
        results["native"] = result[0]

    def original_run():
        root = work / "original"
        root.mkdir()
        query("postgres")("CREATE DATABASE original")
        home, port = root / "media", free_port()
        prepare(root)
        for name in ("library", "staging"):
            (root / name).mkdir()
        env = {
            "MUSICDL_LISTEN_ADDR": f"127.0.0.1:{port}",
            "MUSICDL_DATABASE_URL": url("original"),
            "MUSICDL_LIBRARY": str(root / "library"),
            "MUSICDL_STAGING_DIR": str(root / "staging"),
            "MUSICDL_COOKIE_DIR": str(home / "cookies"),
            "MUSICDL_COOKIE_FILE": str(home / "external"),
            "MUSICDL_YTDLP": str(home / "tool"),
            "MUSICDL_UPDATE_CHECKS_ENABLED": "false",
        }
        start([str(Path(original).resolve())], env, port, "original.log")
        sql = query("original")
        results["original"] = check(port, sql, signed_in(sql), home)[0]

    try:
        subprocess.run(
            [tools / "initdb", "-D", work / "db", "--auth-local=trust"]
            + ["--auth-host=reject", "--no-locale", "-E", "UTF8"],
            check=True,
            **quiet,
        )
        options = f"-c listen_addresses='' -k {work}"
        subprocess.run(
            [tools / "pg_ctl", "-D", work / "db", "-l", work / "db.log"]
            + ["-o", options, "start"],
            check=True,
            **quiet,
        )
        errors = []

        def guarded(job):
            try:
                job()
            except BaseException as error:
                errors.append(error)

        jobs = [native_run] + ([original_run] if original else [])
        threads = [threading.Thread(target=guarded, args=(job,)) for job in jobs]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        if errors:
            raise errors[0]
        if original:
            assert len(results["native"]) == len(results["original"])
            for ours, theirs in zip(results["native"], results["original"]):
                assert ours == theirs, f"\nRust {ours}\nGo   {theirs}"
            print(f"{len(results['native'])} answers match the Go server")
    finally:
        for process in processes:
            process.terminate()
            process.wait(20)
        subprocess.run(
            [tools / "pg_ctl", "-D", work / "db", "-m", "fast", "stop"], **quiet
        )
        shutil.rmtree(work)


if __name__ == "__main__":
    main()
