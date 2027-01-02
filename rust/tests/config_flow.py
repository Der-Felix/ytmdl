"""Compare native configuration and settings with Go in a disposable cluster.

Needs Go, Cargo and the PostgreSQL tools. Nothing contacts a provider or a
configured application database, and the repository is not written to.
"""

from concurrent.futures import ThreadPoolExecutor
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import socket
import subprocess
import tempfile
import time

REPO = Path(__file__).resolve().parents[2]
URL = "postgres://test:synthetic@localhost:5432/test"
# Reads the loaded configuration under its YAML names, including the secrets
# that are only accepted from the environment.
GO_DUMP = """package config
import ("encoding/json";"fmt";"os";"reflect";"testing")
func dumpValue(v reflect.Value) any {
	if v.Kind() != reflect.Struct { return v.Interface() }
	secret := map[string]string{"ClientID":"client_id","ClientSecret":"client_secret","AccessToken":"access_token"}
	out := map[string]any{}
	for i := range v.NumField() {
		name := v.Type().Field(i).Tag.Get("yaml")
		if name == "-" { name = secret[v.Type().Field(i).Name] }
		out[name] = dumpValue(v.Field(i))
	}
	return out
}
func TestConfigFlowDump(t *testing.T) {
	cfg, err := Load(os.Getenv("CONFIG_FLOW_PATH"))
	if err != nil { fmt.Println("\\nCONFIG null"); return }
	raw, err := json.Marshal(dumpValue(reflect.ValueOf(cfg)))
	if err != nil { t.Fatal(err) }
	fmt.Println("\\nCONFIG " + string(raw))
}
"""

# (YAML or None, environment). Both loaders must agree on the outcome.
LOADS = [
    (None, {}),
    (None, {"MUSICDL_DATABASE_URL": None}),
    ("", {}),
    ("server:\nlibrary: ~\ndownloads:\n  concurrent:\n", {}),
    ("server: {trusted_proxies: ~}", {}),
    ("server: {trusted_proxies: [10.0.0.0/8, fe80::1]}", {}),
    ("server: {trusted_proxies: [10.0.0.0/40]}", {}),
    ("server: {trusted_proxies: 10.0.0.1}", {}),
    ("- a\n- b\n", {}),
    ("server: text", {}),
    ("server: [1", {}),
    ("library: {path: a, path: b}", {}),
    ("surprise: {a: 1}\nserver: {surprise: 2}", {}),
    ("x: &d {enabled: false, burst: 7}\nproviders: {youtube: {<<: *d, burst: 9}}", {}),
    (
        "library: {path: ../a/./b//c/, embed_cover: no, write_cover_file: Off, lyrics_enabled: FALSE}\n"
        "server: {web_dir: ' web ', address: 8080}\ndownloads: {temp_dir: /../tmp/x/..}\n"
        "media_sessions: {cookie_dir: ' ./a/../cookies/ '}\nproviders: {spotify: {market: NO}}",
        {},
    ),
    ("library: {embed_cover: maybe}", {}),
    ("library: {embed_cover: 1}", {}),
    ("downloads: {concurrent: 0x0a, staging_max_bytes: 1_000_000, max_retries: 3.7}", {}),
    ("downloads: {staging_max_bytes: 0755, staging_min_free_bytes: 0b101}", {}),
    ("downloads: {staging_max_bytes: many}", {}),
    ("matching: {min_score: 55.5, duration_tolerance_ms: 0}", {}),
    ("matching: {min_score: 1e1}", {}),
    ("server: {idle_timeout: 5}", {}),
    ("server: {idle_timeout: 1h2m3.5s, write_timeout: '0', read_timeout: 250ms}", {}),
    ("server: {idle_timeout: soon}", {}),
    ("providers: {spotify: {client_id: a, client_secret: b}, genius: {access_token: c}}", {}),
    (
        "database: {url: postgres://yaml@localhost/a}\ndownloads: {concurrent: 9}",
        {"MUSICDL_CONCURRENT_DOWNLOADS": "4"},
    ),
    ("database: {url: ' postgresql://yaml@localhost/a '}", {"MUSICDL_DATABASE_URL": None}),
    (None, {"MUSICDL_DATABASE_URL": "mysql://localhost/a"}),
    (None, {"MUSICDL_DATABASE_URL": "postgres:///a"}),
    (None, {"MUSICDL_DATABASE_URL": "nonsense"}),
    (None, {"MUSICDL_DATABASE": "/old.db"}),
    (None, {"YTDM_DATABASE_PATH": "/old.db"}),
    (None, {"MUSICDL_DATABASE": "  "}),
    (None, {"YTDM_MAX_CONCURRENT_DOWNLOADS": "x", "MUSICDL_CONCURRENT_DOWNLOADS": "8"}),
    (None, {"YTDM_MAX_CONCURRENT_DOWNLOADS": "x"}),
    (None, {"YTDM_MAX_CONCURRENT_DOWNLOADS": "+5"}),
    (None, {"YTDM_HSTS_MAX_AGE": "x", "MUSICDL_HSTS_MAX_AGE": "300"}),
    (None, {"MUSICDL_HSTS_MAX_AGE": "31536000000"}),
    (None, {"YTDM_COOKIE_SECURE": "F", "MUSICDL_COOKIE_SECURE": "T"}),
    (None, {"MUSICDL_COOKIE_SECURE": "yes"}),
    (None, {"MUSICDL_TRUSTED_PROXIES": " , ", "YTDM_TRUSTED_PROXIES": "10.0.0.1, ::1/64,"}),
    (None, {"MUSICDL_TRUSTED_PROXIES": "proxy.invalid"}),
    (None, {"MUSICDL_UPDATE_CHECK_INTERVAL": "1s", "MUSICDL_UPDATE_REPOSITORY": "a/b.c-d_e"}),
    (None, {"MUSICDL_UPDATE_REPOSITORY": "a/b/c"}),
    (None, {"MUSICDL_UPDATE_REPOSITORY": "a/b/c", "MUSICDL_UPDATE_CHECKS_ENABLED": "0"}),
    ("update: {repository: ''}", {}),
    (None, {"MUSICDL_YTDLP_PLAYER_CLIENTS": "android,web+x"}),
    (None, {"MUSICDL_YTDLP_PLAYER_CLIENTS": "android; x"}),
    (None, {"YTDM_SPOTIFY_CLIENT_ID": "synthetic"}),
    (None, {"YTDM_SPOTIFY_CLIENT_ID": "synthetic", "YTDM_SPOTIFY_CLIENT_SECRET": "synthetic"}),
    (None, {"GENIUS_ACCESS_TOKEN": "a", "MUSICDL_GENIUS_ACCESS_TOKEN": "b", "YTDM_GENIUS_ACCESS_TOKEN": "c"}),
    (None, {"YTDM_LOG_LEVEL": " WARN ", "YTDM_LOG_FORMAT": "Text", "YTDM_DEFAULT_MEDIA_PROVIDER": "YouTube"}),
    (None, {"YTDM_LOG_LEVEL": "loud"}),
    (None, {"YTDM_MATCH_MIN_SCORE": "100.1"}),
    (None, {"YTDM_MATCH_MIN_SCORE": "0"}),
    (None, {"MUSICDL_DB_MAX_CONNS": "1"}),
    (None, {"MUSICDL_DB_MAX_CONNS": "65"}),
    (None, {"MUSICDL_DB_STARTUP_TIMEOUT": "0"}),
    (None, {"MUSICDL_DB_CONNECT_TIMEOUT": "1d"}),
    (None, {"YTDM_SERVER_SHUTDOWN_TIMEOUT": "0s"}),
    (None, {"YTDM_SERVER_MAX_REQUEST_BYTES": "1023"}),
    (None, {"MUSICDL_SUBSCRIPTION_CHECK_INTERVAL": "25h"}),
    (None, {"MUSICDL_SUBSCRIPTION_SYNC_INTERVAL": "59s"}),
    (None, {"MUSICDL_SUBSCRIPTION_BATCH_SIZE": "201"}),
    (None, {"MUSICDL_DEEZER_REQUESTS_PER_SECOND": "11"}),
    (None, {"MUSICDL_DEEZER_REQUESTS_PER_SECOND": "11", "YTDM_DEEZER_ENABLED": "false"}),
    (None, {"MUSICDL_DEEZER_MAX_RETRY_BACKOFF": "61s"}),
    (None, {"MUSICDL_DEEZER_RETRY_BACKOFF": "9s"}),
    (None, {"YTDM_YOUTUBE_REQUESTS_PER_SECOND": "-1"}),
    (None, {"MUSICDL_SESSION_BURST": "21"}),
    (None, {"MUSICDL_GLOBAL_REQUESTS_PER_SECOND": "0"}),
    (None, {"MUSICDL_MAX_WAITING_JOBS_PER_USER": "1001"}),
]


def load_cases(go_source):
    """Every environment name Go knows gets a case of its own, in every pair."""
    calls = re.findall(r'^\s*(str|num64|num|flt|boolean|dur)\("(\w+)", &c\.([\w.]+)\)', go_source, re.M)
    kinds = {key: kind for kind, key, _ in calls}
    assert len(kinds) > 130, len(kinds)
    samples = dict(str=("/synthetic/one", "/synthetic/two"), num=("2", "3"), num64=("2048", "4096"),
                   flt=("1.25", "1.5"), boolean=("true", "false"), dur=("61s", "62s"))
    fields = {}
    for _, key, field in calls:
        fields.setdefault(field, [])
        if key not in fields[field]:
            fields[field].append(key)
    cases = []
    # A few sections only validate together with these overrides.
    relaxed = {"MUSICDL_UPDATE_CHECKS_ENABLED": "false"}
    for keys in fields.values():
        first, second = samples[kinds[keys[0]]]
        if keys[0] in ("YTDM_LOG_LEVEL", "YTDM_LOG_FORMAT", "MUSICDL_DATABASE_URL"):
            continue
        for key in keys:
            for value in (first, second):
                cases.append((None, relaxed | {key: value}))
            for other in keys:
                if other != key:
                    cases.append((None, relaxed | {key: first, other: second}))
            if kinds[key] != "str":
                cases.append((None, {key: "broken"}))
    return cases


def normal(value):
    if isinstance(value, dict):
        if set(value) == {"secs", "nanos"}:
            return value["secs"] * 10**9 + value["nanos"]
        return {k: normal(v) or ([] if k == "trusted_proxies" else normal(v)) for k, v in value.items()}
    return value


def check_loads(work, go_dump, rust_dump, base):
    folder = work / "loads"
    (folder / "nested").mkdir(parents=True)

    def run(command, case):
        number, (text, env) = case
        full = {k: v for k, v in (base | {"MUSICDL_DATABASE_URL": URL} | env).items() if v is not None}
        if text is not None:
            path = folder / f"{number}.yaml"
            path.write_text(text)
            full["CONFIG_FLOW_PATH"] = str(path)
        done = subprocess.run(command, env=full, cwd=folder / "nested", capture_output=True, text=True, timeout=30)
        rows = [line[7:] for line in done.stdout.splitlines() if line.startswith("CONFIG ")]
        assert len(rows) == 1, (env, done.returncode)
        return normal(json.loads(rows[0]))

    go = [go_dump, "-test.run", "^TestConfigFlowDump$", "-test.v"]
    rust = [rust_dump, "config::tests::dump", "--exact", "--ignored", "--nocapture"]
    cases = LOADS + load_cases((REPO / "backend/internal/config/config.go").read_text())
    with ThreadPoolExecutor(6) as pool:
        pairs = pool.map(lambda c: (c[1], run(go, c), run(rust, c)), enumerate(cases))
        accepted = 0
        for case, want, got in pairs:
            assert want == got, (case, want and {
                k: (v, got and got[k]) for k, v in want.items() if not got or v != got[k]
            })
            accepted += want is not None
    # Values without a usable meaning are refused here although Go starts with them.
    strict = [
        (None, {"YTDM_TOOL_TIMEOUT": "-1s"}),
        (None, {"YTDM_MATCH_MIN_SCORE": "NaN"}),
        (None, {"YTDM_YOUTUBE_REQUESTS_PER_SECOND": "inf"}),
    ]
    for number, case in enumerate(strict, len(cases)):
        assert run(rust, (number, case)) is None, case
    missing = base | {"MUSICDL_DATABASE_URL": URL, "CONFIG_FLOW_PATH": str(folder / "missing.yaml")}
    done = subprocess.run(rust, env=missing, cwd=folder, capture_output=True, text=True, timeout=30)
    assert "CONFIG null" in done.stdout
    print(f"{len(cases)} configuration cases match Go ({accepted} accepted)")


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Server:
    """One binary on one database, with the jar of a seeded account."""

    def __init__(self, work, name, database, env, native):
        self.port = free_port()
        self.log = open(work / f"{name}-{database}.log", "wb")
        url = f"postgresql://localhost/{database}?host={work}&sslmode=disable"
        env = env | {"MUSICDL_DATABASE_URL": url, "MUSICDL_STAGING_DIR": str(work / f"staging-{database}"),
                      "MUSICDL_LISTEN_ADDR": f"127.0.0.1:{self.port}"}
        if native:
            env |= {
                "YTMDL_RUST_STANDALONE": "1",
                "YTMDL_RUST_MIGRATE": "1",
                "YTMDL_AUTH_DATABASE_URL": url,
                "YTMDL_RUST_LISTEN": f"127.0.0.1:{self.port}",
                "YTMDL_SETUP_TOKEN_FILE": str(work / "setup"),
            }
        self.process = subprocess.Popen([work / name], env=env, cwd=work / "run", stdout=self.log, stderr=self.log)

    def __enter__(self):
        for _ in range(600):
            assert self.process.poll() is None, "server stopped during startup"
            try:
                socket.create_connection(("127.0.0.1", self.port), 1).close()
                return self
            except OSError:
                time.sleep(0.05)
        raise AssertionError("server did not start")

    def __exit__(self, *_):
        self.process.send_signal(signal.SIGTERM)
        try:
            self.process.wait(15)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.log.close()

    def send(self, jar, method="GET", body=None, path="settings", csrf=True):
        headers = {"Cookie": "; ".join(f"{k}={v}" for k, v in jar.items())}
        if csrf and "ytmdl_csrf" in jar:
            headers["X-CSRF-Token"] = jar["ytmdl_csrf"]
        if body is not None:
            headers["Content-Type"] = "application/json"
            body = json.dumps(body)
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=15)
        try:
            c.request(method, "/api/v1/" + path, body, headers)
            r = c.getresponse()
            data = json.loads(r.read())
            for value in r.headers.get_all("Set-Cookie", []):
                name, _, value = value.partition(";")[0].partition("=")
                jar.setdefault(name, value)
            return r.status, data.get("data", data.get("error", {}).get("code"))
        finally:
            c.close()


ACCOUNT = "INSERT INTO media_sessions(provider_family,name,cookie_ref,enabled,health_status,cooldown_until) VALUES "
# (name, settings rows, environment, extra SQL)
STATES = [
    ("plain", {}, {}, ""),
    ("fixed", {"downloads.max_workers": "3"}, {"TZ": "Europe/Berlin"}, ""),
    ("four", {"downloads.max_workers": " 4 "}, {"TZ": ""}, ""),
    (
        "damaged",
        {
            "downloads.max_workers": "99", "downloads.max_waiting_jobs_per_user": "-1",
            "downloads.skip_existing": "maybe", "downloads.schedule_start": "25:00",
            "matching.min_score": "0", "subscriptions.default_priority": "someday",
            "subscriptions.default_release_filter": "[", "library.embed_cover": " F ",
        },
        {"TZ": "Invalid/Zone", "YTDM_MATCH_MIN_SCORE": "0"},
        "",
    ),
    (
        "changed",
        {
            "downloads.max_workers": "7", "downloads.auto_workers": "false", "downloads.rate_limit": "5M",
            "downloads.schedule_enabled": "1", "downloads.schedule_start": "01:30", "downloads.schedule_end": "04:00",
            "downloads.schedule_timezone": "UTC", "matching.min_score": "81.5", "library.complete_releases": "false",
            "library.lyrics_genius_enabled": "false", "subscriptions.default_priority": "high",
            "subscriptions.default_release_filter": '{"albums":true,"live":true}',
            "subscriptions.include_appearances": "false", "subscriptions.default_auto_download": "true",
        },
        {
            "TZ": "UTC", "MUSICDL_CONCURRENT_DOWNLOADS": "5", "MUSICDL_GENIUS_ENABLED": "1",
            "GENIUS_ACCESS_TOKEN": "synthetic", "YTDM_ALLOW_TRANSCODE": "1", "YTDM_COMBINED_AUDIO_FALLBACK": "1",
            "MUSICDL_LIBRARY_WRITE_COVER_FILE": "0", "YTDM_MATCH_DURATION_TOLERANCE_MS": "1234",
            "MUSICDL_MAX_WAITING_JOBS_PER_USER": "0", "YTDM_SKIP_EXISTING": "0",
        },
        "",
    ),
    (
        "accounts", {}, {"MUSICDL_SESSION_MAX_LEASES": "3"},
        ACCOUNT + "('youtube','a','a',true,'healthy',NULL),('youtube','b','b',true,'healthy',NULL),"
        "('youtube','c','c',true,'auth_failed',NULL),('youtube','d','d',false,'healthy',NULL),"
        "('soundcloud','e','e',true,'healthy',NULL),('youtube','f','f',true,'rate_limited',now()+interval '1 day'),"
        "('youtube','g','g',true,'cooldown',now()-interval '1 day')",
    ),
    ("resting", {"downloads.max_workers": "9"}, {}, ACCOUNT + "('youtube','a','a',true,'auth_failed',NULL)"),
    ("cookie", {"downloads.max_workers": "9"}, {"MUSICDL_COOKIE_FILE": "synthetic-cookie"}, ""),
]

INVALID = [
    {}, {"rate_limit": None}, {"unknown": 1}, {"schedule_start": "24:00"}, {"schedule_timezone": "Invalid/Zone"},
    {"rate_limit": "1KiB"}, {"max_workers": 0}, {"max_workers": 17}, {"max_workers": 2.5}, {"max_workers": "2"},
    {"max_waiting_jobs_per_user": 1001}, {"subscription_default_release_filter": {}}, {"match_min_score": 0},
    {"match_min_score": 101}, {"subscription_default_priority": "someday"}, {"embed_cover": "true"},
    {"schedule_enabled": True, "schedule_start": "08:00", "schedule_end": "08:00"}, [1],
]
VALID = [
    {"max_workers": 3}, {"auto_workers": False}, {"rate_limit": " 2M ", "skip_existing": None},
    {"schedule_enabled": True, "schedule_start": " 23:00 ", "schedule_end": "01:00", "schedule_timezone": "Europe/Berlin"},
    {"schedule_start": "02:00"}, {"schedule_timezone": ""}, {"match_min_score": 95.5},
    {"subscription_default_priority": "urgent", "subscription_default_release_filter": {"albums": True}},
    {"max_waiting_jobs_per_user": 0, "subscription_default_auto_download": True, "subscription_include_appearances": False},
    {"complete_releases": False, "skip_existing": False, "embed_cover": False, "write_cover_file": False},
    {"lyrics_enabled": False, "lyrics_write_sidecar": False, "lyrics_genius_enabled": True},
]


def check_settings(work, base):
    pg = Path(subprocess.check_output(["pg_config", "--bindir"], text=True).strip())
    version = subprocess.check_output([pg / "pg_config", "--version"], text=True).split()[1]
    assert int(version.split(".")[0]) >= 18, "put the PostgreSQL 18 tools first in PATH"
    quiet = dict(check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    subprocess.run([pg / "initdb", "-D", work / "db", "--auth-local=trust", "--auth-host=reject",
                    "--no-locale", "-E", "UTF8", "--no-sync"], **quiet)
    subprocess.run([pg / "pg_ctl", "-D", work / "db", "-l", work / "db.log", "-w",
                    "-o", f"-c listen_addresses='' -c fsync=off -c max_connections=300 -k {work}", "start"], **quiet)

    def sql(database, statement):
        return subprocess.check_output(
            [pg / "psql", "-XAtq", "-v", "ON_ERROR_STOP=1", "-h", work, "-d", database, "-c", statement], text=True
        ).strip()

    def rows(database):
        return json.loads(sql(database, "SELECT coalesce(json_object_agg(key,value),'{}') FROM settings "
                                        "WHERE key ~ '^(downloads|library|matching|subscriptions)[.]'"))

    try:
        for folder in ("run", "library"):
            (work / folder).mkdir()
        (work / "run/synthetic-cookie").write_text("# synthetic\n")
        token = secrets.token_hex(20)
        (work / "setup").write_text(token)
        (work / "setup").chmod(0o600)
        env = base | {
            "MUSICDL_LIBRARY": str(work / "library"), "MUSICDL_COOKIE_DIR": str(work / "cookies"),
            "MUSICDL_UPDATE_CHECKS_ENABLED": "false", "MUSICDL_SUBSCRIPTIONS_ENABLED": "false",
            "MUSICDL_YTDLP": "/usr/bin/false",
            "HTTPS_PROXY": "http://127.0.0.1:1", "HTTP_PROXY": "http://127.0.0.1:1",
        }
        sql("postgres", "CREATE DATABASE seed")
        admin, reader, raw = {}, {}, secrets.token_hex(32)
        with Server(work, "candidate", "seed", env, True) as rust:
            login = dict(username="tester", password=secrets.token_urlsafe(24), setup_token=token)
            rust.send(admin, path="auth/status")
            assert rust.send(admin, "POST", login, "auth/setup")[0] == 201
            admin.pop("ytmdl_csrf")
            rust.send(admin, path="auth/me")
            assert rust.send({})[0] == 401
        reader["ytmdl_session"] = raw
        sql("seed", "INSERT INTO users(id,username,display_name,role,enabled,password_hash,created_at,updated_at) "
            "SELECT 'reader','reader','Reader','user',true,password_hash,now(),now() FROM users;"
            "INSERT INTO sessions(id,user_id,token_hash,created_at,last_seen_at,expires_at) VALUES "
            f"('reader','reader','{hashlib.sha256(raw.encode()).hexdigest()}',now(),now(),now()+interval '1 day')")
        # Cloning needs an idle template, so create every database first.
        for name, stored, _, extra in STATES:
            sql("postgres", f"CREATE DATABASE {name} TEMPLATE seed")
            for key, value in stored.items():
                sql(name, f"INSERT INTO settings(key,value,updated_at) VALUES ('{key}','{value}',now())")
            if extra:
                sql(name, extra)
        for name in ("put_go", "put_rust"):
            sql("postgres", f"CREATE DATABASE {name} TEMPLATE seed")

        def state(case):
            name, _, extra, _ = case
            with Server(work, "candidate", name, env | extra, True) as rust:
                got = rust.send(dict(reader))
            with Server(work, "original", name, env | extra, False) as go:
                want = go.send(dict(reader))
            assert got == want and got[0] == 200, (name, {
                k: (v, got[1][k]) for k, v in want[1].items() if got[1].get(k) != v
            })
            assert list(got[1]) == list(want[1]), "field order"
            return got[1]

        def updates():
            with Server(work, "candidate", "put_rust", env, True) as rust, \
                    Server(work, "original", "put_go", env, False) as go:
                for server in (rust, go):
                    assert server.send(dict(reader), "PUT", {"max_workers": 2})[0] == 403
                    assert server.send(dict(admin), "PUT", {"max_workers": 2}, csrf=False)[0] == 403
                before = rows("put_rust")
                for patch in INVALID:
                    if patch != {"unknown": 1}:
                        assert go.send(dict(admin), "PUT", patch)[0] == 400, patch
                    assert rust.send(dict(admin), "PUT", patch)[0] == 400, patch
                mixed = {"max_workers": 15, "match_min_score": 0}
                assert rust.send(dict(admin), "PUT", mixed)[0] == 400
                assert rows("put_rust") == before == {}
                for patch in VALID:
                    got, want = (s.send(dict(admin), "PUT", patch) for s in (rust, go))
                    assert got == want and got[0] == 200, (patch, got, want)
                    assert rust.send(dict(reader)) == got
                # The stored filter text may differ in spacing only.
                stored = [rows(name) for name in ("put_rust", "put_go")]
                for values in stored:
                    key = "subscriptions.default_release_filter"
                    values[key] = json.loads(values[key])
                assert stored[0] == stored[1]

                # A failing row rolls the whole request back.
                sql("put_rust", "CREATE FUNCTION refuse() RETURNS trigger LANGUAGE plpgsql AS "
                    "$$BEGIN RAISE EXCEPTION 'synthetic'; END$$; CREATE TRIGGER refuse BEFORE INSERT ON settings "
                    "FOR EACH ROW WHEN (NEW.key='library.embed_cover') EXECUTE FUNCTION refuse()")
                before = rows("put_rust")
                failed = rust.send(dict(admin), "PUT", {"max_workers": 11, "embed_cover": True})
                assert failed[0] == 500
                assert rows("put_rust") == before

                # Two halves of an empty window cannot both be accepted.
                for attempt in range(10):
                    both = {"schedule_enabled": True, "schedule_start": "01:00", "schedule_end": "03:00"}
                    assert rust.send(dict(admin), "PUT", both)[0] == 200
                    with ThreadPoolExecutor(2) as pool:
                        codes = pool.map(lambda p: rust.send(dict(admin), "PUT", p)[0],
                                         [{"schedule_start": "02:00"}, {"schedule_end": "02:00"}])
                        assert sorted(codes) == [200, 400]

        with ThreadPoolExecutor(5) as pool:
            put = pool.submit(updates)
            states = dict(zip((s[0] for s in STATES), pool.map(state, STATES)))
            put.result()
        workers = {name: s["effective_workers"] for name, s in states.items()}
        assert (workers["accounts"], workers["resting"], workers["cookie"]) == (7, 2, 2), workers
        print(f"{len(STATES)} effective settings states and {len(VALID) + len(INVALID)} updates match Go")
        print("settings atomicity, rollback and concurrent schedule updates passed")
    finally:
        subprocess.run([pg / "pg_ctl", "-D", work / "db", "-m", "immediate", "-w", "stop"], **quiet)


def main():
    # A short path: PostgreSQL sockets allow about 100 characters.
    work = Path(tempfile.mkdtemp(prefix="ytmdl-config.", dir="/tmp")).resolve()
    try:
        (work / "dump_test.go").write_text(GO_DUMP)
        target = REPO / "backend/internal/config/config_flow_dump_test.go"
        (work / "overlay.json").write_text(json.dumps({"Replace": {str(target): str(work / "dump_test.go")}}))

        def go_build(*command):
            subprocess.run(["go", *command], cwd=REPO / "backend", check=True)

        def cargo():
            manifest = ["--locked", "--manifest-path", str(REPO / "rust/Cargo.toml"), "--message-format=json"]
            found = {}
            for command in (["build"], ["test", "--no-run", "--bin", "ytmdl-server"]):
                output = subprocess.run(["cargo", *command, *manifest], check=True, stdout=subprocess.PIPE, text=True)
                for message in map(json.loads, output.stdout.splitlines()):
                    if message.get("executable") and message["target"]["name"] == "ytmdl-server":
                        found[command[0]] = message["executable"]
            shutil.copy2(found["build"], work / "candidate")
            shutil.copy2(found["test"], work / "rust-dump")

        with ThreadPoolExecutor() as pool:
            for job in [
                pool.submit(go_build, "test", "-c", "-overlay", str(work / "overlay.json"),
                            "-o", str(work / "go-dump"), "./internal/config"),
                pool.submit(go_build, "build", "-o", str(work / "original"), "./cmd/server"),
                pool.submit(cargo),
            ]:
                job.result()
        (work / "home").mkdir()
        base = {"PATH": os.environ["PATH"], "HOME": str(work / "home")}
        check_loads(work, work / "go-dump", work / "rust-dump", base)
        check_settings(work, base)
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
