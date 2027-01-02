#!/usr/bin/env python3
"""Runs ytmdlctl against synthetic installations. Nothing real is touched: the
engines are tests/engine.py, GitHub and YTMDL are a server on loopback, and the
PostgreSQL cluster is a temporary one without a network port.

usage: flow.py BINARY [--reference GO_BINARY] [--postgres BIN_DIR] [--only TEXT] [--slow]

With --reference every scenario also runs on the Go ytmdlctl and output, exit
status, changing commands and files must be equal, except where a scenario
names an intended difference.
"""
import argparse
import copy
import fcntl
import glob
import http.server
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor

HERE = os.path.dirname(os.path.abspath(__file__))
MIGRATIONS = os.path.join(HERE, "../../../backend/internal/database/migrations")
REPO = "ghcr.io/der-felix/ytmdl-"
ASSETS = ["release-manifest.json", "SHA256SUMS"] + [
    "ytmdlctl-%s-%s" % (o, a) for o in ("linux", "darwin") for a in ("amd64", "arm64")
]
TOKEN = "0123456789abcdef0123456789abcdef01234567"
COMMIT = "c" * 40
RUNS = {}  # key of a run -> path of its state file


def digest(*parts):
    import hashlib

    return "sha256:" + hashlib.sha256("/".join(parts).encode()).hexdigest()


def image(service, version, spoiled=False):
    index, own = digest(service, version, "index"), digest(service, version, "amd64")
    if spoiled:
        index = own = digest("other")
    return {
        "Id": digest(service, version, "config"),
        "RepoDigests": [REPO + service + "@" + index, REPO + service + "@" + own],
        "Architecture": "amd64",
        "Os": "linux",
    }


def images(version, **options):
    return {REPO + s + ":" + version: image(s, version, **options) for s in ("backend", "frontend")}


# --- The loopback server: /<run>/web is YTMDL, /<run>/github is GitHub -----------


class Server(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, body):
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        _, key, site, path = (self.path + "/").split("/", 3)
        path = path.rstrip("/")
        with open(RUNS[key]) as f:
            state = json.load(f)
        if site == "web":
            return self.web(state, path)
        releases = state["releases"]
        path = path.replace("repos/Der-Felix/ytmdl/releases", "")
        if state.get("github_status"):
            return self.reply(state["github_status"], {})
        if path.startswith("asset/"):
            return self.reply(200, state["files"][path[6:]].encode())
        for release in releases:
            for asset in release["assets"]:
                asset["browser_download_url"] = "http://%s/%s/github/asset/%s" % (
                    self.headers["Host"], key, release["tag_name"])
        if path == "/latest":
            found = [r for r in releases if not r["prerelease"] and not r["draft"]]
        elif path.startswith("/tags/"):
            found = [r for r in releases if r["tag_name"] == path[6:]]
        else:
            return self.reply(200, releases)
        self.reply(200, found[0]) if found else self.reply(404, {})

    def web(self, state, path):
        running = state["running"].get("frontend" if not path else "backend")
        if not running or running in state.get("sick", []):
            return self.reply(502, b"bad gateway")
        if not path:
            return self.reply(200, b"<html>")
        data = {"status": "ok", "checks": {"database": {"ok": True}}}
        data.update(state.get("health", {}))
        if not state.get("hides_version"):
            data["version"] = state.get("reports", {}).get(running, running)
        self.reply(200, {"data": data})


# --- Scenarios -------------------------------------------------------------------


def release(tag, prerelease=False, assets=ASSETS, draft=False):
    return {
        "tag_name": tag, "prerelease": prerelease, "draft": draft,
        "html_url": "https://github.com/Der-Felix/ytmdl/releases/tag/" + tag,
        "assets": [{"name": name} for name in assets],
    }


def manifest_args(version, schema, *extra):
    args = ["manifest-gen", "--version", version, "--schema", str(schema), "-o", "-"]
    for s in ("backend", "frontend"):
        args += ["--%s-digest" % s, digest(s, version, "index")]
        for arch in ("amd64", "arm64"):
            args += ["--%s-platform" % s, "linux/%s=%s" % (arch, digest(s, version, arch))]
    return args + list(extra)


DEV = ["--manifest-version", "4", "--channel", "development", "--source-commit", COMMIT]
ENV = """# synthetic
POSTGRES_PASSWORD="not-a-real-secret"
export YTMDL_VERSION=1.0.0
YTMDL_STORAGE_GUARD_ID=guard-1
OTHER=value # kept
"""


class Scenario:
    def __init__(self, name, args, code=0, has=(), state=None, env=ENV, files=("compose.ghcr.yaml",),
                 record=None, stdin="", process=None, after=None, differs=(), locked=False, may=(),
                 first=(), slow=False, postgres=None, lacks=(), base_url=True):
        self.__dict__.update(locals())


ALL = []


def scenario(*args, **options):
    ALL.append(Scenario(*args, **options))


def record(status, **more):
    found = {
        "state_version": 2, "operation_id": "op_1", "status": status,
        "started_at": "2026-12-31T10:00:00Z", "updated_at": "2026-12-31T10:00:00Z",
        "current_version": "1.0.0", "target_version": "1.1.0", "schema_before": 28,
        "target_schema": 29, "compose_file": "compose.ghcr.yaml", "engine": "docker",
        "backup_path": "backups/before.dump",
        "previous_backend_image": REPO + "backend:1.0.0",
        "previous_backend_image_id": digest("backend", "1.0.0", "config"),
        "previous_frontend_image": REPO + "frontend:1.0.0",
        "previous_frontend_image_id": digest("frontend", "1.0.0", "config"),
        "target_backend_digest": digest("backend", "1.1.0", "index"),
    }
    found.update(more)
    return found


def file_has(name, text):
    def check(run):
        with open(os.path.join(run.project, name)) as f:
            content = f.read()
        assert text in content, "%s lacks %r:\n%s" % (name, text, content)
    return check


def state_is(status, *checks, **running):
    def check(run):
        assert run.record()["status"] == status, run.record()
        for service, version in running.items():
            assert run.state()["running"].get(service) == version, run.state()["running"]
        for other in checks:
            other(run)
    return check


def unchanged(run):
    assert not run.changes(), run.changes()
    with open(run.project + "/.env") as f:
        assert f.read() == run.scenario.env


# Usage, flags and the manifest generator need no installation.
COMMANDS = ["version", "status", "check", "update", "backup", "rollback", "recover",
            "setup-token", "reconcile-artists", "merge-artists", "manifest-gen"]
scenario("no command", [], 2, base_url=False)
for words, code in [
    ("--help", 0), ("-h", 0), ("help", 0), ("version", 0), ("version help", 0), ("nope", 2),
    ("--nope status", 2), ("--file", 2), ("maintenance", 2), ("maintenance nope", 2),
    ("maintenance merge-artists", 2), ("recover nope", 2), ("recover help", 0),
    ("recover resume -h", 0), ("recover restore -h", 0), ("recover resume --nope", 2),
    ("merge-artists a", 2), ("merge-artists a a", 2), ("merge-artists --apply --dry-run a b", 2),
    ("reconcile-artists --apply --dry-run", 2), ("update --yes=maybe", 2),
    ("update --channel nightly", 2), ("check --channel nightly", 2), ("manifest-gen", 2),
    ("manifest-gen --version 1.0.0", 2), ("manifest-gen --schema x", 2),
] + [(c + " -h", 0) for c in COMMANDS] + [
    (c + " --nope", 2) for c in COMMANDS if c not in ("version", "recover")
]:
    scenario(words, words.split(), code, base_url=False)
for name, args, code in [
    ("v3", manifest_args("1.1.0", 29, "--required-env", "A, B,"), 0),
    ("v4", manifest_args("1.2.0-rc.1", 29, *DEV), 0),
    ("v4 stable", manifest_args("1.2.0", 29, *(DEV + ["--channel", "stable"])), 0),
    ("prerelease needs v4", manifest_args("1.2.0-rc.1", 29), 1),
    ("bad platform", manifest_args("1.1.0", 29, "--backend-platform", "linux/arm"), 2),
    ("unknown platform", manifest_args("1.1.0", 29, "--backend-platform", "linux/arm=x"), 2),
    ("bad tag", manifest_args("1.1.0", 29, "--tag", "v1.1.1"), 1),
    ("bad minimum", manifest_args("1.1.0", 29, "--min-upgrade", "x"), 1),
    ("schema 0", manifest_args("1.1.0", 0), 1),
    ("file", manifest_args("1.1.0", 29, "-o", "out.json"), 0),
]:
    scenario("manifest " + name, args, code, base_url=False)
for schema in ("8", "9"):
    for extra in ([], ["--update-classification", "schema_forward"], ["--supported-sources", "8"],
                  ["--classification", "schema_neutral"]):
        args = ["manifest-gen", "--version", "1.1.0", "--schema", schema, "-o", "-",
                "--backend-digest", digest("a"), "--frontend-digest", digest("b")]
        scenario("manifest old %s %s" % (schema, extra), args + extra, None, base_url=False)

# status
scenario("status", ["status"], has=["Application:      1.0.0\n", "Storage Guard:    verified",
                                    "(2 active, 3 pending)"],
         state={"active": 2, "pending": 3}, after=unchanged)
scenario("status asks the container", ["status"], has=["Application:      1.0.0\n"],
         state={"hides_version": True})
scenario("status mismatch", ["status"], has=["VERSION MISMATCH"], state={"reports": {"1.0.0": "0.9.0"}})
scenario("status stopped", ["status"], has=["backend unreachable"], state={"running": {"db": "18"}})
scenario("status two files", ["status"], has=["[ambiguous]"], files=("compose.ghcr.yaml", "compose.yaml"))
scenario("status no file", ["status"], 1, files=())
scenario("status escaping file", ["--file", "../x.yaml", "status"], 1)
scenario("status two engines", ["status"], has=["[ambiguous]"], state={"owners": ["docker", "podman"]})
scenario("status podman", ["status"], has=["Engine:           podman"],
         state={"owners": ["podman"]}, files=("compose.ghcr.yaml", "compose.ghcr.podman.yaml"))
scenario("status no engine", ["status"], has=["Engine:           unavailable"],
         state={"absent": ["docker", "podman"]})
scenario("status bad engine", ["--engine", "lxc", "status"], has=["unavailable"])
scenario("status save", ["status", "--save"], has=["Configuration saved"],
         after=file_has(".ytmdl/config.json", '"engine": "docker"'))
scenario("status save ambiguous", ["status", "--save"], 1, files=("compose.ghcr.yaml", "compose.yaml"))
scenario("status recovery", ["status"], has=["RECOVERY REQUIRED: broken"],
         record=record("recovery_required", last_error="broken"))
scenario("status interrupted", ["status"], has=["Interrupted"], record=record("migrating"))
scenario("status locked", ["status"], has=["held by PID 4242"], locked=True)
scenario("status guard", ["status"], has=["mismatch"], state={"guard": "other"})
scenario("status no guard", ["status"], has=["missing"], state={"guard": None})
scenario("status guard off", ["status"], has=["disabled"], env="YTMDL_VERSION=1.0.0\n")
scenario("status degraded", ["status"], has=["(unhealthy)"],
         state={"health": {"status": "degraded", "checks": {"database": {"ok": False}}}})

# check
scenario("check", ["check"], has=["update available", "--target 1.1.0 --dry-run"], after=unchanged)
scenario("check current", ["check"], has=["up to date"], env="YTMDL_VERSION=1.1.0\n", base_url=False)
scenario("check newer", ["check"], has=["nothing is downgraded"], env="YTMDL_VERSION=1.9.0\n",
         base_url=False)
scenario("check development", ["check"], has=["1.2.0-rc.2 (prerelease)", COMMIT],
         state={"channel": "development"})
scenario("check override", ["check", "--channel", "stable"], has=["overrides the installation"],
         state={"channel": "development"})
scenario("check odd setting", ["check"], has=["is not a channel"], state={"channel": "nightly"})
scenario("check target", ["check", "--target", "v1.1.0"], has=["Requested release:"])
scenario("check missing target", ["check", "--target", "3.0.0"], 1)
scenario("check prerelease target", ["check", "--target", "1.2.0-rc.2"], 1)
scenario("check incomplete prerelease", ["check", "--target", "1.3.0-rc.1", "--channel", "development"], 1)
scenario("check no manifest", ["check"], has=["unavailable"],
         state={"releases": [release("v1.1.0", assets=[])]})
scenario("check other manifest", ["check"], has=["invalid ("],
         state={"releases": [release("v1.1.1")]})
scenario("check limited", ["check"], 1, state={"github_status": 403}, lacks=["up to date"])
scenario("check no release", ["check"], 1, state={"releases": []})
scenario("check no version", ["check"], env="", has=["0.15.0"], base_url=False)

# update --dry-run
DRY = ["update", "--dry-run"]
scenario("dry run", DRY, has=["READY"], after=unchanged)
scenario("dry run busy", DRY, has=["WARNING"], state={"active": 1})
scenario("dry run prerelease", DRY + ["--channel", "development"], has=["READY", "(prerelease)"])
scenario("dry run blocked", DRY, 1, has=["storage guard", "backend health"],
         state={"guard": "other", "health": {"status": "degraded"}})
scenario("dry run downgrade", DRY, 1, has=["strictly greater"], env=ENV.replace("1.0.0", "1.1.0"),
         state={"running": {"backend": "1.1.0", "frontend": "1.1.0", "db": "18"}})
scenario("dry run mismatch", DRY, 1, has=["version mismatch"], env=ENV.replace("1.0.0", "0.9.0"))
scenario("dry run override", DRY, 1, has=["image reference mismatch"],
         state={"override": {"backend": "example.test/own:1"}})
scenario("dry run locked", DRY, 1, has=["PID 4242"], locked=True)
scenario("dry run interrupted", DRY, 1, has=["interrupted"], record=record("migrating"))
scenario("dry run recovery", DRY, 1, has=["RECOVERY_REQUIRED"], record=record("recovery_required"),
         differs=["stdout", "code"])  # Go calls this READY although its update refuses it
scenario("dry run two files", DRY, 1, files=("compose.ghcr.yaml", "compose.yaml"))
scenario("dry run podman-compose", DRY, 1, has=["not compatible"],
         state={"owners": ["podman"], "podman_compose": True})
scenario("dry run old schema", DRY, 1, has=["no upgrade path"], state={"schema": 7})
scenario("dry run unknown version", DRY, 1, has=["could not be determined"],
         state={"hides_version": True, "fail": {"/app/musicdl": 1}})

# update
UP = ["update", "-y"]
INTERRUPT = ["stdout", "stderr", "changes"]  # depends on which step notices the signal first
DONE = {"backend": "1.1.0", "frontend": "1.1.0"}
BACK = {"backend": "1.0.0", "frontend": "1.0.0"}
scenario("update neutral", UP, has=["update complete"], state={"schema": 29},
         after=state_is("success", file_has(".env", "export YTMDL_VERSION=1.1.0\n"),
                        file_has(".env", "OTHER=value # kept\n"), **DONE))
scenario("update forward", UP, has=["SCHEMA-FORWARD UPDATE (28 -> 29)", "update complete"],
         state={"migrates": {"1.1.0": 29}}, after=state_is("success", **DONE))
scenario("update asks", ["update"], stdin="yes\n", has=["Proceed with update?"],
         state={"schema": 29}, after=state_is("success", **DONE))
scenario("update declined", ["update"], stdin="n\n", has=["Update cancelled."], after=unchanged)
scenario("update no answer", ["update"], has=["Update cancelled."], after=unchanged,
         may=["stdout"])  # Go adds an empty line
scenario("update prerelease", UP + ["--channel", "development"], has=["1.2.0-rc.2"],
         state={"schema": 29}, after=state_is("success", backend="1.2.0-rc.2"))
scenario("update podman", UP, state={"schema": 29, "owners": ["podman"]}, after=state_is("success", **DONE))
scenario("update backup directory", UP + ["--backup-dir", "safe"], state={"schema": 29},
         after=state_is("success", file_has(".ytmdl/update-state.json", '"backup_path": "safe/ytmdl_')))


def state_running_old(run):
    assert run.changes() == ["docker pull backend frontend"]
    assert run.state()["running"]["backend"] == "1.0.0"


for name, has, options in [
    ("host override", "YTMDL_VERSION is set", {"process": {"YTMDL_VERSION": "1.0.0"}}),
    ("other file", "only for compose.ghcr.yaml", {"files": ("compose.yaml",)}),
    ("two files", "multiple compose files", {"files": ("compose.ghcr.yaml", "compose.yaml")}),
    ("two engines", "explicit --engine", {"state": {"owners": []}}),
    ("guard", "Storage Guard", {"state": {"guard": "other"}}),
    ("mismatch", "version mismatch", {"state": {"reports": {"1.0.0": "0.9.0"}}}),
    ("same version", "not newer", {"state": {"releases": [release("v1.0.0")]}}),
    ("old schema", "no upgrade path", {"state": {"schema": 7}}),
    ("interrupted", "interrupted update", {"record": record("migrating")}),
    ("recovery", "RECOVERY_REQUIRED", {"record": record("recovery_required")}),
    ("locked", "PID 4242", {"locked": True}),
    ("unpinned", "invalid or unpinned", {"env": ENV.replace("1.0.0", "latest")}),
    ("two versions", "multiple active", {"env": ENV + "YTMDL_VERSION=1.0.0\n"}),
    ("no database", "schema discovery failed", {"state": {"fail": {"psql": 2}}}),
    ("own image", "image reference mismatch", {"state": {"override": {"backend": "example.test/own:1"}}}),
    ("previous image gone", "must remain locally", {"state": {"images": {}}}),
    ("pull fails", "pre-pull failed", {"state": {"fail": {"pull": 1}}}),
]:
    # Go repeats the guard status in words.
    scenario("update blocked: " + name, UP, 1, has=[has], may=["stderr"] if name == "guard" else [],
             after=unchanged if name != "pull fails" else state_running_old, **options)
scenario("update foreign image", UP, 1, has=["not associated"],
         state={"schema": 29, "remote": images("1.1.0", spoiled=True)},
         after=lambda run: file_has(".env", "YTMDL_VERSION=1.0.0")(run))
scenario("update empty backup", UP, 1, has=["empty"], state={"schema": 29, "dump": ""})
scenario("update bad backup", UP, 1, has=["validation"], state={"schema": 29, "bad_dump": True})
scenario("update rolls back", UP, 1, has=["rolled back to previous version"],
         state={"schema": 29, "reports": {"1.1.0": "1.1.9"}},
         after=state_is("rolled_back", file_has(".env", "export YTMDL_VERSION=1.0.0\n"), **BACK))
scenario("update rolls back a failed start", UP, 1, has=["rolled back"],
         state={"schema": 29, "fail": {"up -d --no-deps frontend": 1}},
         after=state_is("rolled_back", **BACK))
scenario("update stops after a migration", UP, 1, has=["requires manual recovery", "schema is 29"],
         state={"migrates": {"1.1.0": 29}, "reports": {"1.1.0": "1.1.9"}},
         after=state_is("recovery_required", backend=None))
scenario("update forward fails early", UP, 1, has=["rolled back"],
         state={"fail": {"pg_dump": 1}}, after=state_is("rolled_back", **BACK))
scenario("update schema drift", UP, 1, has=["manual recovery"],
         state={"schema": 29, "migrates": {"1.1.0": 30}}, after=state_is("recovery_required"))
scenario("update interrupted", UP, 1, has=["rolled back"],
         state={"schema": 29, "interrupt": "up -d --no-deps backend"}, may=INTERRUPT,
         after=state_is("rolled_back", **BACK))
scenario("update interrupted in backup", UP, 1, state={"schema": 29, "interrupt": "pg_dump"}, may=INTERRUPT,
         after=lambda run: unchanged_but_dump(run))
scenario("update interrupted while stopped", UP, 1, state={"interrupt": "pg_dump"}, may=INTERRUPT,
         after=state_is("rolled_back", **BACK))
scenario("update never healthy", UP, 1, has=["rolled back"], slow=True, may=["stderr"],
         state={"schema": 29, "sick": ["1.1.0"]}, after=state_is("rolled_back", **BACK))


def unchanged_but_dump(run):
    assert all("pg_dump" in c or "pull" in c for c in run.changes()), run.changes()
    assert run.state()["running"]["backend"] == "1.0.0"
    assert not glob.glob(run.project + "/backups/*"), "a partial backup remains"


# rollback
scenario("rollback", ["rollback", "-y"], has=["Rollback complete"], state={"schema": 29}, first=[UP],
         after=state_is("rolled_back", **BACK))
scenario("rollback declined", ["rollback"], stdin="n\n", state={"schema": 29}, first=[UP],
         after=state_is("success", **DONE))
scenario("rollback after migration", ["rollback", "-y"], 1, has=["requires schema 28"], may=["stderr"],  # Go prints "(err: <nil>)"
         state={"migrates": {"1.1.0": 29}}, first=[UP], after=state_is("success", **DONE))
scenario("rollback nothing", ["rollback", "-y"], 1, after=unchanged)
scenario("rollback prepared", ["rollback", "-y"], has=["PREPARED"], record=record("prepared"),
         after=state_is("rolled_back"))
scenario("rollback recovery", ["rollback", "-y"], 1, record=record("recovery_required"), after=unchanged)
scenario("rollback without images", ["rollback", "-y"], 1, has=["not available locally"],
         record=record("mutating"), state={"images": {}}, after=unchanged)
scenario("rollback interrupted start", ["rollback", "-y"], record=record("mutating"),
         env=ENV.replace("1.0.0", "1.1.0"), after=state_is("rolled_back", **BACK))

# recover
for status in ("success", "recovery_required", "migrating", "rolled_back"):
    for schema in (28, 29, 30):
        scenario("recover status %s %s" % (status, schema), ["recover"], record=record(status),
                 state={"schema": schema}, after=unchanged)
scenario("recover status idle", ["recovery", "status"], has=["No recovery required"])
scenario("recover status no backup", ["recover"], has=["MISSING"], state={"schema": 30},
         record=record("recovery_required", backup_path="backups/gone.dump"))
NEW = {"schema": 29, "images": dict(images("1.0.0"), **images("1.1.0"))}
scenario("recover resume", ["recover", "resume"], has=["Resume successful"], state=NEW,
         env=ENV.replace("1.0.0", "1.1.0"), record=record("recovery_required"),
         after=state_is("success", **DONE))
scenario("recover resume pins the version", ["recover", "resume"], state=NEW,
         record=record("recovery_required"), after=state_is("success", file_has(".env", "=1.1.0")),
         differs=["files"])  # Go leaves the old version in .env
scenario("recover resume after a crash", ["recover", "resume"], state=NEW, record=record("verifying"),
         env=ENV.replace("1.0.0", "1.1.0"), after=state_is("success", **DONE),
         differs=["stdout", "stderr", "code", "files", "changes"])  # Go refuses its own advice
scenario("recover resume too early", ["recover", "resume"], 1, has=["not at target version"],
         record=record("recovery_required"), after=unchanged)
scenario("recover resume idle", ["recover", "resume"], 1, after=unchanged)
scenario("recover resume foreign image", ["recover", "resume"], 1, has=["digest mismatch"],
         state=dict(NEW, images=images("1.1.0", spoiled=True)), env=ENV.replace("1.0.0", "1.1.0"),
         record=record("recovery_required"), after=state_is("recovery_required"))
scenario("recover resume interrupted", ["recover", "resume"], 1, env=ENV.replace("1.0.0", "1.1.0"),
         state=dict(NEW, interrupt="up -d"), record=record("recovery_required"),
         after=state_is("recovery_required"), may=INTERRUPT + ["files"])
scenario("recover restore declined", ["recover", "restore"], stdin="no\n", has=["cancelled by operator"],
         record=record("recovery_required"), after=unchanged)
scenario("recover restore idle", ["recover", "restore", "-y"], 1, after=unchanged)
scenario("recover restore no backup", ["recover", "restore", "-y"], 1, after=unchanged,
         record=record("recovery_required", backup_path="backups/gone.dump"))

# backup
scenario("backup", ["backup"], has=["Backup created: backups/ytmdl_v1.0.0_manual_", "PASS"])
scenario("backup elsewhere", ["backup", "--backup-dir", "a/b", "--engine", "podman"],
         state={"owners": ["podman"]}, has=["a/b/ytmdl_v1.0.0"])
scenario("backup locked", ["backup"], 1, has=["PID 4242"], locked=True)
scenario("backup empty", ["backup"], 1, state={"dump": ""})
scenario("backup invalid", ["backup"], 1, state={"bad_dump": True})
scenario("backup fails", ["backup"], 1, state={"fail": {"pg_dump": 1}})
scenario("backup recovery", ["backup"], 1, record=record("recovery_required"))

# setup-token
LOG = 'time=x msg=start setup_token=%s\n{"msg":"start","setup_token":"%s"}\n' % ("f" * 40, TOKEN)
scenario("token", ["setup-token"], has=[TOKEN + "\n"], state={"accounts": 0, "logs": LOG})
scenario("token none", ["setup-token"], 1, state={"accounts": 0, "logs": "nothing\n"})
scenario("token set up", ["setup-token"], 1, has=["already set up"], state={"logs": LOG}, lacks=[TOKEN])
scenario("token stopped", ["setup-token"], 1, state={"running": {"db": "18"}})
scenario("token single image", ["setup-token"], 1, has=["single-image"], state={"running": {"ytmdl": "1.0.0"}})
scenario("token uncounted", ["setup-token"], has=[TOKEN], state={"logs": LOG, "fail": {"psql": 1}})
scenario("token not started", ["setup-token"], 1, state={"accounts": 0, "started": "0001-01-01T00:00:00Z"})

# Artists, against a real but temporary PostgreSQL with the real migrations.
SEED = """
INSERT INTO artists (id, name, provider, source_id, image_url, created_at, updated_at) VALUES
 ('a-real', 'Echo', 'deezer', '42', '', '2026-01-01Z', '2026-01-01Z'),
 ('a-syn', 'ECHO', 'deezer', 'artist:echo', 'https://example.test/it''s.jpg', '2026-01-02Z', '2026-01-02Z'),
 ('b-one', 'John', 'deezer', '1', '', '2026-01-01Z', '2026-01-01Z'),
 ('b-two', 'John', 'deezer', '2', '', '2026-01-01Z', '2026-01-01Z'),
 ('c-one', 'Solo', 'deezer', '3', '', '2026-01-01Z', '2026-01-01Z'),
 ('c-two', 'So''lo $$', 'spotify', 'artist:solo', '', '2026-01-01Z', '2026-01-01Z');
INSERT INTO releases (id, artist_id, title, provider, source_id, created_at, updated_at) VALUES
 ('r1', 'a-syn', 'One', 'deezer', 'r1', now(), now()), ('r2', 'a-real', 'Two', 'deezer', 'r2', now(), now());
INSERT INTO tracks (id, release_id, artist_id, title, identity_key, created_at, updated_at) VALUES
 ('t1', 'r1', 'a-syn', 'A', 'k1', now(), now()), ('t2', 'r1', 'a-syn', 'B', 'k2', now(), now()),
 ('t3', 'r2', 'c-two', 'C', 'k3', now(), now());
INSERT INTO artist_sources (id, artist_id, provider, source_id, is_primary, created_at, updated_at) VALUES
 ('s1', 'a-real', 'deezer', '42', true, now(), now()), ('s2', 'a-syn', 'deezer', 'artist:echo', true, now(), now());
"""


def left(*ids, **options):
    def check(run):
        found = run.sql("SELECT string_agg(id, ' ' ORDER BY id) FROM artists")
        assert found == " ".join(ids), found
        for query, answer in options.get("also", ()):
            assert run.sql(query) == answer, (query, run.sql(query))
        assert run.state()["running"].get("backend") == "1.0.0"
    return check


SIX = ["a-real", "a-syn", "b-one", "b-two", "c-one", "c-two"]
scenario("reconcile preview", ["reconcile-artists", "-v"], postgres=SEED, after=left(*SIX),
         has=["Proved duplicate:     1 clusters (1 duplicate rows)", "2 distinct IDs"])
scenario("reconcile directly", ["reconcile-artists", "--db-url", "{url}"], postgres=SEED,
         has=["Proved duplicate:     1 clusters"], after=left(*SIX))
scenario("reconcile directly refused", ["reconcile-artists", "--apply", "-y", "--db-url", "{url}"], 1,
         postgres=SEED, has=["not permitted"], after=left(*SIX))
scenario("reconcile", ["maintenance", "reconcile-artists", "--apply", "-y"], postgres=SEED,
         has=["Deleted duplicate rows: 1", "releases:  1\n", "tracks:    2\n", "SUCCESS"],
         differs=["stdout"],  # Go cannot read the counts of a real psql and reports 0
         after=left("a-real", *SIX[2:], also=[
             ("SELECT image_url FROM artists WHERE id = 'a-real'", "https://example.test/it's.jpg"),
             ("SELECT count(*) FROM tracks WHERE artist_id = 'a-real'", "2"),
             ("SELECT count(*) FROM releases WHERE artist_id = 'a-real'", "2"),
             ("SELECT string_agg(id || is_primary, ' ' ORDER BY id) FROM artist_sources"
              " WHERE artist_id = 'a-real'", "s1true s2false")]))
scenario("reconcile declined", ["reconcile-artists", "--apply"], postgres=SEED, after=left(*SIX),
         has=["0 modifications"])
scenario("reconcile busy", ["reconcile-artists", "--apply", "-y"], 1, state={"active": 1},
         has=["1 active jobs"], after=unchanged)
scenario("reconcile backup fails", ["reconcile-artists", "--apply", "-y"], 1, has=["0 database writes"],
         state={"fail": {"pg_dump": 1}}, after=lambda run: state_running(run))
scenario("reconcile interrupted update", ["reconcile-artists"], 1, record=record("migrating"))
scenario("merge preview", ["merge-artists", "c-one", "c-two"], postgres=SEED, after=left(*SIX),
         has=["PREVIEW COMPLETE"])
scenario("merge directly", ["merge-artists", "--db-url", "{url}", "c-one", "c-two"], postgres=SEED,
         has=["PREVIEW COMPLETE"], after=left(*SIX))
scenario("merge", ["merge-artists", "--apply", "-y", "c-one", "c-two"], postgres=SEED,
         has=["Merged Duplicates:    1", "Tracks:    1\n", "SUCCESS"], differs=["stdout"], after=left(*SIX[:5]))
scenario("merge distinct", ["merge-artists", "--apply", "-y", "b-one", "b-two"], 1, postgres=SEED,
         has=["safety rejection"], after=left(*SIX))
scenario("merge missing", ["merge-artists", "--apply", "-y", "c-one", "x' OR '1'='1"], 1, postgres=SEED,
         has=["not found"], after=left(*SIX))
scenario("merge fails", ["merge-artists", "--apply", "-y", "c-one", "c-two"], 1, after=left(*SIX),
         postgres=SEED + "CREATE FUNCTION no() RETURNS trigger LANGUAGE plpgsql AS "
         "$$ BEGIN RAISE 'synthetic'; END $$; CREATE TRIGGER no BEFORE DELETE ON artists EXECUTE FUNCTION no();")


def state_running(run):
    assert run.state()["running"]["backend"] == "1.0.0"


def restored(run):
    assert run.record()["status"] == "recovered"
    assert run.sql("SELECT max(version) FROM schema_migrations") == "28"
    assert run.sql("SELECT count(*) FROM artists") == "6"
    assert run.sql("SELECT count(*) FROM pg_database WHERE datname LIKE 'ytmdl_quar_%'") == "1"
    assert run.sql("SELECT count(*) FROM pg_database WHERE datname LIKE 'ytmdl_rec_tmp_%'") == "0"
    assert run.state()["running"]["backend"] == "1.0.0"


def not_restored(run):
    assert run.record()["status"] == "recovery_required"
    assert run.sql("SELECT max(version) FROM schema_migrations") == "29"
    assert run.sql("SELECT count(*) FROM pg_database WHERE datname LIKE 'ytmdl_rec_tmp_%'") == "0"


MIGRATED = "DELETE FROM artists; INSERT INTO schema_migrations VALUES (29, 'x', now());"
scenario("recover restore", ["recover", "restore", "-y"], postgres=(SEED, MIGRATED), after=restored,
         env=ENV.replace("1.0.0", "1.1.0"), has=["DATABASE RECOVERY COMPLETE"],
         record=record("recovery_required"))
scenario("recover restore wrong backup", ["recover", "restore", "-y"], 1, postgres=(SEED, MIGRATED),
         env=ENV.replace("1.0.0", "1.1.0"), has=["expected 27"], after=not_restored,
         record=record("recovery_required", schema_before=27))
scenario("recover restore broken backup", ["recover", "restore", "-y"], 1, postgres=MIGRATED,
         env=ENV.replace("1.0.0", "1.1.0"), has=["pg_restore failed"], after=not_restored,
         record=record("recovery_required"))


# --- Running ----------------------------------------------------------------------

CHANGING = re.compile(
    r"^(docker|podman) .*?(?= (?:up|stop|pull|exec) )( (?:up|stop|pull) .*| exec -T db (?:pg_dump|pg_restore).*"
    r"| exec -T db psql .*(?:BEGIN;|CREATE |ALTER |DROP ).*)", re.S)


class Cluster:
    """A temporary PostgreSQL that listens on a socket in its own directory only."""

    def __init__(self, bin_dir, root):
        self.bin, self.host = bin_dir, root + "/s"
        self.data = root + "/data"
        os.mkdir(self.host)
        self.tool("initdb", "-D", self.data, "-U", "ytmdl", "-A", "trust", "-N", "-E", "UTF8", "--locale=C")
        self.tool("pg_ctl", "-D", self.data, "-l", root + "/log", "-w", "-o",
                  "-c listen_addresses='' -c fsync=off -c client_min_messages=warning -k " + self.host, "start")
        self.sql("postgres", "CREATE DATABASE template_ytmdl")
        for path in sorted(glob.glob(MIGRATIONS + "/*.sql"))[:28]:
            with open(path) as f:
                self.sql("template_ytmdl", f.read())
        self.sql("template_ytmdl", "CREATE TABLE IF NOT EXISTS schema_migrations (version integer PRIMARY KEY,"
                 " name text NOT NULL, applied_at timestamptz NOT NULL);"
                 "INSERT INTO schema_migrations SELECT n, 'synthetic', now() FROM generate_series(1, 28) n")

    def tool(self, name, *args, **options):
        done = subprocess.run([self.bin + "/" + name] + list(args), stdout=subprocess.PIPE, text=True,
                              stderr=None if name != "pg_ctl" else subprocess.DEVNULL, **options) \
            if name != "pg_ctl" else subprocess.run([self.bin + "/" + name] + list(args),
                                                    stdout=subprocess.DEVNULL)
        assert done.returncode == 0, name + " failed"
        return done.stdout

    def sql(self, database, text):
        return self.tool("psql", "-X", "-q", "-h", self.host, "-U", "ytmdl", "-d", database, "-tA",
                         "-v", "ON_ERROR_STOP=1", "-f", "-", input=text).strip()

    def fresh(self, seed):
        names = self.sql("postgres", "SELECT datname FROM pg_database WHERE datname LIKE 'ytmdl%'")
        for name in names.split():
            self.sql("postgres", 'DROP DATABASE "%s" WITH (FORCE)' % name)
        self.sql("postgres", "CREATE DATABASE ytmdl TEMPLATE template_ytmdl")
        self.sql("ytmdl", seed)

    def stop(self):
        self.tool("pg_ctl", "-D", self.data, "-m", "immediate", "stop")


class Run:
    def __init__(self, scenario, side, binary, root, port, cluster, manifests):
        self.scenario, self.cluster = scenario, cluster
        self.key = "%s%d" % (side, ALL.index(scenario))
        self.dir = os.path.join(root, self.key)
        self.project = self.dir + "/project"
        os.makedirs(self.project + "/backups")
        self.state_path = RUNS[self.key] = self.dir + "/state.json"
        self.web = "http://127.0.0.1:%d/%s" % (port, self.key)
        state = {
            "running": {"backend": "1.0.0", "frontend": "1.0.0", "db": "18"},
            "schema": 28, "guard": "guard-1", "images": images("1.0.0"),
            "remote": dict(images("1.1.0"), **images("1.2.0-rc.2")), "manifests": {},
            "files": manifests,
            "releases": [release("v1.1.0"), release("v1.2.0-rc.1", True), release("v1.2.0-rc.2", True),
                         release("v1.3.0-rc.1", True, ASSETS[:2])],
        }
        state.update(copy.deepcopy(scenario.state or {}))
        if scenario.postgres:
            seeds = scenario.postgres if isinstance(scenario.postgres, tuple) else (scenario.postgres,)
            cluster.fresh(seeds[0])
            state["pg"] = {"bin": cluster.bin, "host": cluster.host}
            if len(seeds) > 1:
                cluster.tool("pg_dump", "-h", cluster.host, "-U", "ytmdl", "-Fc", "-f",
                             self.project + "/backups/before.dump", "ytmdl")
                cluster.sql("ytmdl", seeds[1])
        if not os.path.exists(self.project + "/backups/before.dump") and scenario.record:
            self.write("backups/before.dump", "synthetic")
        with open(self.state_path, "w") as f:
            json.dump(state, f)
        self.write(".env", scenario.env)
        for name in scenario.files:
            self.write(name, "services: {}\n")
        if scenario.record:
            self.write(".ytmdl/update-state.json", json.dumps(scenario.record))
        if scenario.locked:
            self.write(".ytmdl/update.lock", "pid=4242\nstarted_at=2027-01-01T01:02:03Z\n")
            self.lock = open(self.project + "/.ytmdl/update.lock")
            fcntl.flock(self.lock, fcntl.LOCK_EX)
        for args in scenario.first:
            done = self.call(binary, args)
            assert done.returncode == 0, done.stdout + done.stderr
            self.forget()
        done = self.call(binary, scenario.args, scenario.stdin, scenario.process)
        self.code, self.stdout, self.stderr = done.returncode, done.stdout, done.stderr

    def write(self, name, text):
        path = os.path.join(self.project, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)

    def forget(self):
        state = self.state()
        state["log"] = []
        with open(self.state_path, "w") as f:
            json.dump(state, f)

    def call(self, binary, args, stdin="", process=None):
        bin_dir = self.dir + "/../bin"
        env = {"PATH": bin_dir + ":/usr/bin:/bin", "HOME": self.dir, "MOCK_STATE": self.state_path,
               "YTMDL_TEST_GITHUB_URL": self.web + "/github", "PWD": self.project}
        env.update(process or {})
        if self.scenario.postgres:
            url = "postgres://ytmdl@localhost/ytmdl?host=" + self.cluster.host.replace("/", "%2F")
            args = [a.replace("{url}", url) for a in args]
        prefix = ["--base-url", self.web + "/web"] if self.scenario.base_url else []
        return subprocess.run([binary] + prefix + args, cwd=self.project, env=env, input=stdin, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=200)

    def state(self):
        with open(self.state_path) as f:
            return json.load(f)

    def record(self):
        with open(self.project + "/.ytmdl/update-state.json") as f:
            return json.load(f)

    def sql(self, query):
        return self.cluster.sql("ytmdl", query)

    def changes(self):
        found = (CHANGING.match(" ".join(call)) for call in self.state().get("log", []))
        return [m.group(1) + m.group(2) for m in found if m]

    def check(self):
        s = self.scenario
        text = self.stdout + self.stderr
        assert s.code is None or self.code == s.code, "exit status %d" % self.code
        for part in s.has:
            assert part in text, "output lacks %r" % part
        for part in tuple(s.lacks) + ("not-a-real-secret", "panicked"):
            assert part not in text, "output holds %r" % part
        if s.after:
            s.after(self)

    def normal(self, text):
        for pattern, name in [
            (re.escape(os.path.realpath(self.dir)), "<dir>"), (re.escape(self.dir), "<dir>"),
            (re.escape(self.web), "<web>"), (r"op_[0-9a-f]{16}", "<op>"), (r"\(\d+\.\d+ Ki?B", "(<size>"), (r"\d{8}_\d{6}", "<time>"),
            (r"ytmdl_rec_tmp_[0-9a-f]+", "<temp>"), (r"\$m[0-9a-f]{32}\$", "<tag>"),
            (r"2027-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?", "<time>"),
        ]:
            text = re.sub(pattern, name, text)
        return text

    def seen(self):
        files = {}
        for base, _, names in os.walk(self.project):
            for name in names:
                path = os.path.join(base, name)
                with open(path, errors="replace") as f:
                    content = f.read()
                if name.endswith(".dump") and content.startswith("PGDMP"):
                    content = "a dump"
                if name == "update.lock":
                    content = ""
                if name.endswith(".json"):
                    content = json.loads(content)
                    content.pop("last_error", None)  # worded more precisely
                    content = json.dumps(content, sort_keys=True)
                mode = oct(os.stat(path).st_mode & 0o777)
                files[self.normal(os.path.relpath(path, self.project))] = mode + " " + self.normal(content)
        changes = [" ".join(re.sub(r"psql .*BEGIN;.*", "psql <merge>", self.normal(c), flags=re.S).split())
                   for c in self.changes()]
        return {"code": self.code, "stdout": self.normal(self.stdout), "stderr": self.normal(self.stderr),
                "changes": changes, "files": files}


def main():
    options = argparse.ArgumentParser()
    options.add_argument("binary")
    options.add_argument("--reference")
    options.add_argument("--postgres", help="directory with initdb, psql, pg_dump and pg_restore")
    options.add_argument("--only", default="")
    options.add_argument("--slow", action="store_true")
    options = options.parse_args()
    sides = [("r", os.path.abspath(options.binary))]
    if options.reference:
        sides.append(("g", os.path.abspath(options.reference)))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Server)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    root = tempfile.mkdtemp(prefix="yc-", dir="/tmp")
    clusters = {}
    try:
        os.mkdir(root + "/bin")
        with open(HERE + "/engine.py") as f:
            engine = "#!%s -IS\n" % os.path.realpath(sys.executable) + f.read().split("\n", 1)[1]
        for name in ("docker", "podman"):
            with open(root + "/bin/" + name, "w") as f:
                f.write(engine)
            os.chmod(root + "/bin/" + name, 0o755)
        manifests = {}
        for args in (manifest_args("1.0.0", 29), manifest_args("1.1.0", 29), manifest_args("1.2.0-rc.2", 29, *DEV)):
            made = subprocess.run([sides[0][1]] + args, stdout=subprocess.PIPE, text=True)
            assert made.returncode == 0, "manifest-gen failed"
            manifests["v" + args[2]] = made.stdout
        manifests["v1.1.1"] = manifests["v1.1.0"]
        chosen = [s for s in ALL if options.only in s.name and (options.slow or not s.slow)]
        skipped = [s for s in chosen if s.postgres and not options.postgres]
        chosen = [s for s in chosen if s not in skipped]
        port, failures, results = server.server_address[1], [], {}

        took = {}

        def run(scenario, side, binary):
            start = time.time()
            try:
                result = Run(scenario, side, binary, root, port, clusters.get(side), manifests)
                if side == "r":
                    result.check()
                # The next scenario reuses the database, so look now.
                results[scenario.name, side] = result.seen()
            except Exception as e:
                failures.append((scenario, "%s: %s" % (side, e)))
                if "result" in locals():
                    failures.append((scenario, result.stdout + result.stderr))
            took[scenario.name, side] = time.time() - start

        def run_postgres(side, binary):
            os.mkdir(root + "/pg" + side)
            clusters[side] = Cluster(options.postgres, root + "/pg" + side)
            for s in [s for s in chosen if s.postgres]:
                run(s, side, binary)

        with ThreadPoolExecutor(min(8, os.cpu_count() or 4)) as pool:
            jobs = []
            if any(s.postgres for s in chosen):
                jobs += [pool.submit(run_postgres, *side) for side in sides]
            jobs += [pool.submit(run, s, *side) for s in sorted(chosen, key=lambda s: not s.slow)
                     if not s.postgres for side in sides]
            for job in jobs:
                job.result()
        for s in chosen:
            ours, theirs = results.get((s.name, "r")), results.get((s.name, "g"))
            if not (ours and theirs):
                continue
            different = [k for k in ours if ours[k] != theirs[k]]
            for k in different:
                if k not in s.differs and k not in s.may:
                    failures.append((s, "%s differs\n--- Go\n%s\n--- Rust\n%s" % (k, theirs[k], ours[k])))
            for k in s.differs:
                if k not in different:
                    failures.append((s, "%s no longer differs" % k))
        for s, text in failures:
            print("FAIL %s: %s\n" % (s.name, text))
        print("slowest:", sorted(((round(t), *k) for k, t in took.items()), reverse=True)[:8])
        print("%d scenarios, %d failures, compared with Go: %s, skipped without --postgres: %d, slow left out: %d" % (
            len(chosen), len({s.name for s, _ in failures}), "yes" if options.reference else "no", len(skipped),
            0 if options.slow else sum(s.slow for s in ALL)))
        return bool(failures)
    finally:
        for cluster in clusters.values():
            cluster.stop()
        server.shutdown()
        shutil.rmtree(root)


if __name__ == "__main__":
    sys.exit(main())
