"""Black-box checks with a local synthetic upstream and no database credentials."""
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

BINARY = Path(__file__).resolve().parents[1] / "target/debug/ytmdl-server"


class Origin(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        if self.path == "/events":
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            self.wfile.write(b"data: start\n\n")
            self.wfile.flush()
            self.server.release.wait(15)
            return
        self.send_response(206 if self.path != "/audio" or self.headers.get("Range") == "bytes=0-2" else 416)
        self.send_header("Set-Cookie", "a=one")
        self.send_header("Set-Cookie", "b=two")
        self.send_header("Connection", "X-Local")
        self.send_header("X-Local", "ignored")
        self.send_header("Content-Range", "bytes 0-2/5")
        self.end_headers()
        self.wfile.write(b"abc")

    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps([self.path, body.decode(), dict(
            (k.lower(), v) for k, v in self.headers.items())]).encode())


def unused_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class Entry(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.origin = ThreadingHTTPServer(("127.0.0.1", 0), Origin)
        cls.origin.release = threading.Event()
        threading.Thread(target=cls.origin.serve_forever, daemon=True).start()
        cls.addClassCleanup(cls.origin.server_close)
        cls.addClassCleanup(cls.origin.shutdown)
        cls.port = unused_port()
        cls.env = dict(PATH=os.environ["PATH"],
            YTMDL_GO_UPSTREAM=f"127.0.0.1:{cls.origin.server_port}",
            YTMDL_RUST_LISTEN=f"127.0.0.1:{cls.port}",
            YTMDL_PROBE_DATABASE_URL="postgresql://127.0.0.1:1/test?sslmode=disable")
        proc = subprocess.Popen([BINARY], env=cls.env)
        cls.addClassCleanup(proc.wait, 5)
        cls.addClassCleanup(proc.terminate)
        for _ in range(100):
            if proc.poll() is not None:
                raise RuntimeError("Rust process exited")
            try:
                socket.create_connection(("127.0.0.1", cls.port), timeout=1).close()
                return
            except OSError:
                time.sleep(0.05)
        raise TimeoutError("Rust listener")

    def request(self, path, headers=None, body=None):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=7)
        self.addCleanup(c.close)
        c.request("POST" if body else "GET", path, body=body, headers=headers or {})
        r = c.getresponse()
        self.addCleanup(r.close)
        return r

    def test_version_without_config(self):
        for arg in ("version", "-version", "--version"):
            self.assertEqual(subprocess.check_output([BINARY, arg], env={}).strip(),
                             os.getenv("YTMDL_BUILD_VERSION", "dev").encode())

    def test_loop_is_rejected(self):
        env = dict(self.env, YTMDL_RUST_LISTEN=self.env["YTMDL_GO_UPSTREAM"])
        p = subprocess.run([BINARY], env=env, capture_output=True, timeout=3)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn(b"upstream", p.stderr)

    def test_container_binding_requires_explicit_standalone(self):
        for standalone, flag, address in [
            ("0", "1", "0.0.0.0:8080"),
            ("1", "1", "0.0.0.0:8081"),
            ("0", "0", "0.0.0.0:8080"),
        ]:
            env = dict(self.env, YTMDL_RUST_STANDALONE=standalone,
                       YTMDL_CONTAINER_LISTEN=flag, YTMDL_RUST_LISTEN=address)
            result = subprocess.run([BINARY], env=env, capture_output=True, timeout=3)
            self.assertNotEqual(result.returncode, 0)
            self.assertRegex(result.stderr, b"listener|loopback")

    def test_post(self):
        path = "/api/v1/test%20item?q=a%2Bb&n=2"
        r = self.request(path, {"Connection":"X-Local", "X-Local":"ignored",
            "X-Forwarded-For":"192.0.2.1", "Cookie":"test=ok", "X-CSRF-Token":"demo"}, "payload")
        url, data, headers = json.load(r)
        self.assertEqual((url, data), (path, "payload"))
        self.assertEqual(headers["x-forwarded-for"], "127.0.0.1")
        self.assertEqual(headers["cookie"], "test=ok")
        self.assertEqual(headers["x-csrf-token"], "demo")
        self.assertNotIn("x-local", headers)

    def test_range_and_repeated_headers(self):
        r = self.request("/audio", {"Range":"bytes=0-2"})
        self.assertEqual((r.status, r.read()), (206, b"abc"))
        self.assertEqual(r.headers.get_all("Set-Cookie"), ["a=one", "b=two"])
        self.assertEqual(r.headers["Content-Range"], "bytes 0-2/5")
        self.assertNotIn("X-Local", r.headers)

    def test_stream_before_origin_closes(self):
        self.addCleanup(self.origin.release.set)
        r = self.request("/events")
        self.assertEqual(r.readline(), b"data: start\n")

    def test_signed_out_subscriptions(self):
        for path in ["/api/v1/subscriptions", "/api/v1/subscriptions/?limit=500"]:
            r = self.request(path)
            self.assertEqual(r.status, 401)
            self.assertRegex(r.headers["X-Request-ID"], r"^[0-9a-f]{16}$")
            self.assertEqual(json.load(r)["error"], {
                "code": "UNAUTHENTICATED",
                "message": "Authentifizierung erforderlich.",
                "request_id": r.headers["X-Request-ID"],
            })
        for headers in [{"Cookie": "test=ok"}, {"Authorization": "test"}]:
            self.assertEqual(self.request("/api/v1/subscriptions", headers).status, 206)
        self.assertEqual(self.request("/api/v1/subscriptions", body="test").status, 200)

    def test_unavailable_database(self):
        r = self.request("/api/v1/health?scope=essential")
        self.assertEqual(r.status, 503)
        self.assertEqual(json.load(r), {"data":{"checks":{"database":{"ok":False}},"status":"unavailable"}})

    def test_private_and_legacy_checks_stay_with_go(self):
        for headers in [{"Cookie":"test=ok"}, {"User-Agent":"ytmdlctl/1.14"}, {"Authorization":"test"}]:
            r = self.request("/api/v1/health?scope=essential", headers)
            self.assertEqual(r.status, 206)


if __name__ == "__main__":
    unittest.main()
