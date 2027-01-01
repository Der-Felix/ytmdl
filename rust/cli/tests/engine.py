#!/usr/bin/env python3
"""Stands in for docker and podman. Runs no container: it reads and changes
the JSON state of one test scenario, named by MOCK_STATE."""
import json
import os
import sys

REPO = "ghcr.io/der-felix/ytmdl-"
PATH = os.environ["MOCK_STATE"]
NAME = os.path.basename(sys.argv[0])


def load():
    with open(PATH) as f:
        return json.load(f)


state = load()


def save():
    temp = PATH + ".new"
    with open(temp, "w") as f:
        json.dump(state, f)
    os.replace(temp, PATH)


def finish(text="", code=0, error=""):
    sys.stdout.write(text if not text or text.endswith("\n") else text + "\n")
    sys.stderr.write(error)
    sys.stdout.flush()
    sys.exit(code)


def version():
    """The version Compose would put into the image tags."""
    if os.environ.get("YTMDL_VERSION"):
        return os.environ["YTMDL_VERSION"]
    with open(".env") as f:
        for line in f:
            if line.startswith("YTMDL_VERSION="):
                return line.split("=", 1)[1].strip()
    finish(error="YTMDL_VERSION must be set in .env\n", code=1)


def reference(service):
    return state.get("override", {}).get(service, REPO + service + ":" + state["running"][service])


def database(args):
    tool = args[0]
    if "pg" in state:
        os.environ.update(PGHOST=state["pg"]["host"], PGPORT="5432")
        tool = os.path.join(state["pg"]["bin"], args[0])
        sys.stdout.flush()
        os.execv(tool, [tool] + args[1:])
    if tool == "pg_dump":
        finish(state.get("dump", "synthetic dump"))
    if tool == "pg_restore":
        finish("list", 1 if state.get("bad_dump") else 0)
    sql = args[-1]
    for part, answer in state.get("sql", {}).items():
        if part in sql:
            finish(answer)
    answers = [
        ("FROM schema_migrations", state["schema"]),
        ("updates.channel", state.get("channel", "")),
        ("FROM users", state.get("accounts", 1)),
        ("status IN ('downloading'", state.get("active", 0)),
        ("status NOT IN", state.get("pending", 0)),
        ("pg_stat_activity", 0),
    ]
    for part, answer in answers:
        if part in sql:
            finish(str(answer))
    finish(error="unexpected SQL\n", code=1)


def compose(args):
    while args[0] == "-f":
        args = args[2:]
    command, args = args[0], args[1:]
    running = state["running"]
    if command == "version":
        if state.get("podman_compose"):
            finish("podman-compose version 1.5.0")
        finish("Docker Compose version v2.40.0")
    if command == "port":
        finish(state["port"]) if state.get("port") else finish(code=1)
    if command == "config":
        services = {s: {"image": REPO + s + ":" + version()} for s in ("backend", "frontend")}
        for service, image in state.get("override", {}).items():
            services[service]["image"] = image
        finish(json.dumps({"name": "ytmdl", "services": services}))
    if command == "pull":
        for image, found in state["remote"].items():
            state["images"][image] = found
        save()
        finish()
    if command == "stop":
        for service in args:
            running.pop(service, None)
        save()
        finish()
    if command == "up":
        services = [a for a in args if not a.startswith("-")]
        for service in services:
            running[service] = version()
            if service == "backend" and running[service] in state.get("migrates", {}):
                state["schema"] = state["migrates"][running[service]]
        save()
        finish()
    if command == "ps":
        if args[:1] == ["-q"]:
            wanted = args[1:] or sorted(running)
            finish("\n".join("cid-" + s for s in wanted if s in running))
        if args[:2] == ["--format", "json"]:
            rows = [
                {"Service": s, "State": "running", "Health": "healthy"} for s in sorted(running)
            ]
            finish("\n".join(map(json.dumps, rows)))
        finish("\n".join(sorted(running)))
    if command == "exec":
        service, args = args[1], args[2:]
        if service not in running:
            finish(error="service is not running\n", code=1)
        if service == "db":
            database(args)
        if args == ["/app/musicdl", "-version"]:
            finish(state.get("reports", {}).get(running["backend"], running["backend"]))
        if args[0] == "sh" and "/music/.ytmdl-storage-id" in args[2]:
            expected, actual = sys.stdin.readline().strip(), state.get("guard")
            finish(code=2 if actual is None else 0 if actual == expected else 3)
    finish(error="unexpected compose command\n", code=64)


def main(args):
    line = " ".join(args)
    state.setdefault("log", []).append([NAME] + args)
    interrupt = state.get("interrupt")
    if interrupt and interrupt in line:
        del state["interrupt"]
        save()
        os.kill(os.getppid(), 2)
    save()
    for part, code in state.get("fail", {}).items():
        if part in line:
            finish(error="synthetic failure\n", code=code)
    if NAME in state.get("absent", []):
        finish(error="not installed\n", code=127)
    if NAME not in state.get("owners", ["docker"]) and " ps " in line + " ":
        finish()
    if args[0] == "compose":
        compose(args[1:])
    if args[:2] == ["image", "inspect"]:
        image = state["images"].get(args[2])
        finish(json.dumps([image])) if image else finish(error="No such image\n", code=1)
    if args[:2] == ["manifest", "inspect"]:
        found = state["manifests"].get(args[2].split("@")[1])
        finish(json.dumps(found)) if found else finish(code=1)
    if args[0] == "version":
        finish(json.dumps({"Server": {"Os": "linux", "Arch": "amd64"}}))
    if args[0] == "inspect" and args[1] == "--format":
        finish(state.get("started", "2027-01-01T00:00:00.5Z"))
    if args[0] == "inspect":
        image = reference(args[1].replace("cid-", ""))
        identity = state["images"].get(image, {}).get("Id", "")
        finish(json.dumps([{"Image": identity, "Config": {"Image": image}}]))
    if args[0] == "logs":
        finish(error=state.get("logs", ""))
    finish(error="unexpected command\n", code=64)


main(sys.argv[1:])
