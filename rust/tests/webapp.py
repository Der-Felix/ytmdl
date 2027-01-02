"""Black-box checks of the web application routes with a synthetic frontend build."""
import gzip
import http.client
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT = Path(__file__).resolve().parents[1]
BINARY = ROOT / "target/debug/ytmdl-server"
INDEX = b"<!doctype html><title>YTMDL</title><div id=root></div>"
BUNDLE = b"console.log('ytmdl bundle');\n" * 200
SCRIPT = "/assets/index-Ab12Cd34.js"
IMMUTABLE = "public, max-age=31536000, immutable"
REVALIDATE = "no-cache, must-revalidate"


class Origin(BaseHTTPRequestHandler):
    """Stands in for Go and answers only what the web application must not."""

    def log_message(self, *_):
        pass

    def do_GET(self):
        self.send_response(418)
        self.send_header("Content-Length", "6")
        self.end_headers()
        self.wfile.write(b"origin")


def unused_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


class WebApp(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.base = Path(tmp.name).resolve()
        cls.web = cls.base / "web"
        for name, data in {
            "index.html": INDEX,
            SCRIPT[1:]: BUNDLE,
            SCRIPT[1:] + ".gz": gzip.compress(BUNDLE),
            "assets/index-Ef56.css": b"body{color:red}",
            "assets/core-1.wasm.gz": gzip.compress(bytes.fromhex("0061736d01000000")),
            "assets/core-1.wasm": b"\0asm\1\0\0\0",
            "assets/empty.txt": b"",
            "assets/.hidden": b"hidden",
            "favicon.svg": b"<svg xmlns='http://www.w3.org/2000/svg'/>",
            "with space.txt": b"space",
            "nested/readme.txt": b"nested",
            ".env": b"SECRET=1",
        }.items():
            path = cls.web / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)
        (cls.base / "outside.txt").write_bytes(b"outside-secret")
        (cls.web / "link.txt").symlink_to(cls.base / "outside.txt")
        (cls.web / "assets/link.txt").symlink_to("../../outside.txt")
        os.mkfifo(cls.web / "assets/pipe.txt")
        os.utime(cls.web / "nested/readme.txt", (0, 0))

        origin = ThreadingHTTPServer(("127.0.0.1", 0), Origin)
        threading.Thread(target=origin.serve_forever, daemon=True).start()
        cls.addClassCleanup(origin.server_close)
        cls.addClassCleanup(origin.shutdown)
        cls.port = unused_port()
        cls.env = dict(
            PATH=os.environ["PATH"],
            YTMDL_GO_UPSTREAM=f"127.0.0.1:{origin.server_port}",
            YTMDL_RUST_LISTEN=f"127.0.0.1:{cls.port}",
            YTMDL_PROBE_DATABASE_URL="postgresql://127.0.0.1:1/test?sslmode=disable",
            YTMDL_RUST_WEB_ROOT=str(cls.web),
        )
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

    def get(self, path, method="GET", **headers):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            c.request(method, path, headers={k.replace("_", "-"): v for k, v in headers.items()})
            r = c.getresponse()
            return r.status, r.headers, r.read()
        finally:
            c.close()

    def assert_secure(self, headers):
        nginx = (ROOT.parent / "frontend/nginx.conf").read_text()
        policy = re.search(r'map \$uri \$ytmdl_csp \{\s*default "([^"]*)"', nginx).group(1)
        self.assertIn("'wasm-unsafe-eval'", policy)
        self.assertEqual(headers.get_all("Content-Security-Policy"), [policy])
        self.assertEqual(headers.get_all("X-Frame-Options"), ["SAMEORIGIN"])
        self.assertEqual(headers.get_all("X-Content-Type-Options"), ["nosniff"])
        self.assertRegex(headers["X-Request-ID"], r"^[0-9a-f]{16}$")

    def test_shell_for_client_routes(self):
        for path in ["/", "/index.html", "/library/artists/42", "/settings?tab=system",
                     "/nested", "/nested/", "/missing.js", "/apiary"]:
            with self.subTest(path):
                status, headers, body = self.get(path)
                self.assertEqual((status, body), (200, INDEX))
                self.assertEqual(headers["Content-Type"], "text/html; charset=utf-8")
                self.assertEqual(headers["Cache-Control"], REVALIDATE)
                self.assertTrue(headers["ETag"] and headers["Last-Modified"])
                self.assert_secure(headers)

    def test_files(self):
        for path, mime, cache, body in [
            (SCRIPT, "text/javascript; charset=utf-8", IMMUTABLE, BUNDLE),
            ("/assets/index-Ef56.css", "text/css; charset=utf-8", IMMUTABLE, b"body{color:red}"),
            ("/assets/core-1.wasm", "application/wasm", IMMUTABLE, b"\0asm\1\0\0\0"),
            ("/assets/empty.txt", "text/plain; charset=utf-8", IMMUTABLE, b""),
            ("/favicon.svg", "image/svg+xml", REVALIDATE, (self.web / "favicon.svg").read_bytes()),
            ("/with%20space.txt", "text/plain; charset=utf-8", REVALIDATE, b"space"),
        ]:
            with self.subTest(path):
                status, headers, got = self.get(path)
                self.assertEqual((status, got), (200, body))
                self.assertEqual((headers["Content-Type"], headers["Cache-Control"]), (mime, cache))
                self.assert_secure(headers)

    def test_refused_paths(self):
        for path in ["/assets", "/assets/", "/assets/missing.js", "/assets/x/y.js", SCRIPT + ".gz",
                     "/assets/.hidden", "/assets/link.txt", "/assets/pipe.txt", "/.env", "/%2eenv",
                     "/.git/config", "/..%5coutside.txt", "/a%00b"]:
            with self.subTest(path):
                status, headers, body = self.get(path)
                self.assertEqual((status, body), (404, b"404 page not found\n"))
                self.assertIsNone(headers["Cache-Control"])
                self.assert_secure(headers)

    def test_no_escape(self):
        for path in ["/../outside.txt", "/assets/../../outside.txt", "/%2e%2e/outside.txt",
                     "/nested/..%2f..%2foutside.txt", "/link.txt", "//outside.txt"]:
            with self.subTest(path):
                self.assertEqual(self.get(path)[2], INDEX)

    def test_api_never_gets_the_shell(self):
        for path in ["/api", "/api/v1/unknown", "/%61pi/v1/unknown", "/assets/../api/v1/unknown"]:
            with self.subTest(path):
                self.assertNotIn(INDEX, self.get(path)[2])
        self.assertEqual(self.get("/api/v1/unknown")[2], b"origin")

    def test_wasm_gzip(self):
        status, headers, body = self.get("/assets/core-1.wasm", Accept_Encoding="gzip")
        self.assertEqual(status, 200)
        self.assertEqual(headers["Content-Type"], "application/wasm")
        self.assertEqual(headers["Content-Encoding"], "gzip")
        self.assertEqual(gzip.decompress(body), bytes.fromhex("0061736d01000000"))

    def test_gzip(self):
        _, plain, body = self.get(SCRIPT)
        self.assertEqual((body, plain["Content-Encoding"], plain["Vary"]), (BUNDLE, None, "Accept-Encoding"))
        _, packed, body = self.get(SCRIPT, Accept_Encoding="br, gzip;q=0.8")
        self.assertEqual((gzip.decompress(body), packed["Content-Encoding"]), (BUNDLE, "gzip"))
        self.assertEqual((packed["Vary"], packed["Cache-Control"]), ("Accept-Encoding", IMMUTABLE))
        self.assertEqual(packed["Content-Type"], "text/javascript; charset=utf-8")
        self.assertNotEqual(packed["ETag"], plain["ETag"])
        self.assertIsNone(self.get(SCRIPT, Accept_Encoding="gzip;q=0, *")[1]["Content-Encoding"])
        _, headers, _ = self.get("/assets/index-Ef56.css", Accept_Encoding="gzip")
        self.assertEqual((headers["Content-Encoding"], headers["Vary"]), (None, None))

    def test_conditions(self):
        _, first, _ = self.get(SCRIPT)
        tag, date = first["ETag"], first["Last-Modified"]
        past = "Mon, 01 Jan 2001 00:00:00 GMT"
        for want, headers in [
            (304, {"If_None_Match": tag}),
            (304, {"If_None_Match": '"x", W/' + tag}),
            (304, {"If_None_Match": "*"}),
            (304, {"If_Modified_Since": date}),
            (200, {"If_Modified_Since": past}),
            (200, {"If_None_Match": '"x"', "If_Modified_Since": date}),
            (200, {"If_None_Match": tag, "Accept_Encoding": "gzip"}),
            (200, {"If_Match": tag}),
            (412, {"If_Match": '"x"'}),
            (412, {"If_Match": "W/" + tag}),
            (412, {"If_Unmodified_Since": past}),
        ]:
            with self.subTest(headers):
                status, got, body = self.get(SCRIPT, **headers)
                self.assertEqual(status, want)
                if want != 200:
                    self.assertEqual(body, b"")
                self.assert_secure(got)
        for method in ["GET", "HEAD"]:
            status, headers, _ = self.get(SCRIPT, method, If_None_Match=tag)
            self.assertEqual(status, 304)
            self.assertIn(headers["Content-Length"], [None, str(len(BUNDLE))])
        # Files without a usable time are never revalidated by date.
        status, headers, _ = self.get("/nested/readme.txt", If_Modified_Since=date)
        self.assertEqual((status, headers["Last-Modified"]), (200, None))

    def test_ranges_and_head(self):
        size = len(BUNDLE)
        _, first, _ = self.get(SCRIPT)
        for raw, status, body, content_range in [
            ("bytes=0-6", 206, BUNDLE[:7], f"bytes 0-6/{size}"),
            ("bytes=-5", 206, BUNDLE[-5:], f"bytes {size - 5}-{size - 1}/{size}"),
            (f"bytes={size - 2}-999999", 206, BUNDLE[-2:], f"bytes {size - 2}-{size - 1}/{size}"),
            ("bytes=0-1,4-5", 200, BUNDLE, None),
            ("bytes=999999-", 416, b"invalid range\n", f"bytes */{size}"),
        ]:
            with self.subTest(raw):
                got = self.get(SCRIPT, Range=raw)
                self.assertEqual((got[0], got[2], got[1]["Content-Range"]), (status, body, content_range))
        self.assertIsNone(got[1]["Cache-Control"])
        self.assertEqual(self.get(SCRIPT, Range="bytes=0-6", If_Range=first["ETag"])[0], 206)
        self.assertEqual(self.get(SCRIPT, Range="bytes=0-6", If_Range=first["Last-Modified"])[0], 206)
        self.assertEqual(self.get(SCRIPT, Range="bytes=0-6", If_Range='"old"')[0], 200)
        status, headers, body = self.get(SCRIPT, "HEAD")
        self.assertEqual((status, headers["Content-Length"], body), (200, str(size), b""))

    def test_read_only(self):
        for method in ["POST", "PUT", "DELETE"]:
            status, headers, _ = self.get("/", method)
            self.assertEqual((status, headers["Allow"]), (405, "GET, HEAD"))
            self.assert_secure(headers)

    def test_invalid_roots(self):
        empty = self.base / "no-assets"
        empty.mkdir()
        (empty / "index.html").write_bytes(INDEX)
        blank = self.base / "blank"
        (blank / "assets").mkdir(parents=True)
        (blank / "index.html").touch()
        for root in ["", "web", self.base / "missing", self.base, empty, blank]:
            with self.subTest(root):
                p = subprocess.run([BINARY], env=dict(self.env, YTMDL_RUST_WEB_ROOT=str(root)),
                                   capture_output=True, timeout=5)
                self.assertNotEqual(p.returncode, 0)
                self.assertIn(b"web root", p.stderr)
                self.assertNotIn(str(self.base).encode(), p.stderr)


if __name__ == "__main__":
    unittest.main()
