"""Inventory protected Go routes and check Rust refuses anonymous callers."""
from http.client import HTTPConnection
from pathlib import Path
import re
import shutil
import subprocess as sp
import tempfile


def inventory():
    backend = Path("../backend").resolve()
    with tempfile.TemporaryDirectory() as work:
        for name in ("go.mod", "go.sum"):
            shutil.copyfile(backend / name, Path(work) / name)
        (Path(work) / "internal").symlink_to(backend / "internal", target_is_directory=True)
        shutil.copyfile("tests/routes/main.go", Path(work) / "main.go")
        lines = sp.check_output(["go", "run", "."], cwd=work, text=True)
    return sorted(set(tuple(line.split()) for line in lines.splitlines()))


def check(port):
    # Paired mode uses private Go snapshots. Standalone reads its own state.
    skip = {"/health", "/auth/login", "/auth/status", "/auth/setup", "/auth/device",
            "/auth/device/poll", "/jobs/runtime/snapshot", "/jobs/runtime/admission",
            "/subscriptions/runtime/snapshot", "/library/runtime/scan-health"}
    failures = []
    checked = 0
    for method, template in inventory():
        path = template.rstrip("/")
        if path.removeprefix("/api/v1") in skip:
            continue
        path = re.sub(r"\{[^}]+\}", "1", path.replace("{size}", "256"))
        conn = HTTPConnection("127.0.0.1", port, timeout=5)
        conn.request(method, path)
        response = conn.getresponse()
        response.read()
        conn.close()
        if response.status not in (401, 403):
            failures.append((method, template, response.status))
        checked += 1
    assert checked > 150 and not failures, (checked, failures)
    print("Rust denied anonymous access on", checked, "protected Go routes")
