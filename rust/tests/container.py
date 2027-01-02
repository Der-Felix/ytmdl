"""Smoke-test a prebuilt local v2 image with isolated, disposable volumes."""
import gzip
from http.client import HTTPConnection
from http.cookies import SimpleCookie
import json
import os
from pathlib import Path
import re
import secrets
import subprocess as sp
import time

root = Path(__file__).resolve().parents[2]


def run():
    env = dict(os.environ, YTMDL_V2_DB_PASSWORD=secrets.token_hex(32),
               YTMDL_V2_PORT="0", YTMDL_V2_SUBSCRIPTIONS="false")
    project = "ytmdl-test-" + secrets.token_hex(10)

    def compose(*args):
        return sp.check_output(["docker", "compose", "--env-file", "/dev/null", "-p", project,
                                "-f", "compose.rust.yaml", *args], env=env, cwd=root, text=True).strip()

    jar = SimpleCookie()

    def request(path, status, data=None, authenticated=True):
        conn = HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            headers = {"Accept-Encoding": "gzip"}
            if authenticated:
                headers["Cookie"] = "; ".join(m.OutputString(attrs=[]) for m in jar.values())
            if data and "ytmdl_csrf" in jar:
                headers["X-CSRF-Token"] = jar["ytmdl_csrf"].value
            if data:
                headers["Content-Type"] = "application/json"
            conn.request("POST" if data else "GET", path, json.dumps(data) if data else None, headers)
            response = conn.getresponse()
            body = response.read()
            assert response.status == status, (path, response.status)
            for key, value in response.getheaders():
                if key.lower() == "set-cookie" and authenticated:
                    jar.load(value)
            if path.endswith(".wasm"):
                assert response.getheader("Content-Encoding") == "gzip"
                assert response.getheader("Content-Type").startswith("application/wasm")
            return gzip.decompress(body) if response.getheader("Content-Encoding") == "gzip" else body
        finally:
            conn.close()

    def ready():
        for _ in range(90):
            try:
                request("/api/v1/health?scope=essential", 200)
                return
            except (OSError, AssertionError):
                time.sleep(.5)
        raise RuntimeError("container did not become ready")

    try:
        compose("up", "--no-build", "-d")
        port = int(compose("port", "server", "8080").rsplit(":", 1)[1])
        ready()
        assert compose("exec", "-T", "server", "id", "-u") == "10001"
        assert compose("exec", "-T", "db", "psql", "-U", "ytmdl", "-Atc",
                       "select rolsuper from pg_roles where rolname=current_user") == "f"
        prefix = re.search(rb'(/assets/[a-f0-9]+/)start.js', request("/", 200))[1].decode()
        assert request(prefix + "ytmdl_bg.wasm", 200).startswith(b"\0asm")
        request("/api/v1/subscriptions", 401, authenticated=False)
        request("/api/v1/auth/status", 200)
        token = compose("exec", "-T", "server", "cat", "/data/setup-token")
        request("/api/v1/auth/setup", 201, dict(username="tester", password=secrets.token_hex(24),
                                               setup_token=token))
        request("/api/v1/auth/me", 200)
        compose("restart", "server")
        port = int(compose("port", "server", "8080").rsplit(":", 1)[1])
        ready()
        request("/api/v1/auth/me", 200)
        print("Linux container, PostgreSQL, WASM, setup and session after restart passed")
    finally:
        compose("down", "-v", "--timeout", "10")


if __name__ == "__main__":
    run()
