#!/usr/bin/env python3
"""Exercise release images with a disposable database and isolated backend.

Two layouts are covered: the backend and frontend images (--backend and
--frontend), and the single image that serves the web application itself
(--all-in-one). Both are held to the same web contract: the application shell
with its cache and security headers, immutable assets, the API's own JSON
errors, upload limits and cookie persistence across restart and recreation.
"""

import argparse
import gzip
import hashlib
import http.cookiejar
import importlib.util
import json
from pathlib import Path
import re
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.request


spec = importlib.util.spec_from_file_location("installation", Path(__file__).resolve().parent / "install.py")
install = importlib.util.module_from_spec(spec)
spec.loader.exec_module(install)


class SmokeFailure(Exception):
    pass


def check(condition, message):
    if not condition:
        raise SmokeFailure(message)


def nginx_policies():
    # The two Content-Security-Policies as frontend/nginx.conf states them;
    # the backend's tests hold the single image to the same text.
    conf = (Path(__file__).resolve().parent.parent / "frontend" / "nginx.conf").read_text()
    block = re.search(r"map \$uri \$ytmdl_csp \{(.*?)\n\}", conf, re.S).group(1)
    entries = dict(re.findall(r'^\s*(\S+)\s+"([^"]*)";', block, re.M))
    return entries["default"], entries["~^/api/"]


DOCUMENT_POLICY, API_POLICY = nginx_policies()
SECURITY_HEADERS = {
    "X-Frame-Options": "SAMEORIGIN",
    "X-Content-Type-Options": "nosniff",
}
SHELL_CACHE = "no-cache, must-revalidate"
ASSET_CACHE = "public, max-age=31536000, immutable"
# yt-dlp/yt-dlp#18123: older releases cannot solve YouTube's player challenges.
MIN_YTDLP = (2026, 11, 23)


def smoke(args):
    all_in_one = args.all_in_one is not None
    prefix = "ytmdl-smoke-" + secrets.token_hex(6)
    network = prefix + "-net"
    ingress = prefix + "-ingress"
    echo_network = prefix + "-echo"
    volumes = [prefix + suffix for suffix in ("-db", "-data", "-music")]
    containers = [prefix + suffix for suffix in ("-db", "-backend", "-frontend")]
    database, backend, frontend = containers
    if all_in_one:
        # One container is backend and web server at once.
        containers = containers[:2]
        frontend = backend

    def engine(*command, required=True):
        result = subprocess.run(
            [args.engine, *command], capture_output=True, text=True, timeout=180
        )
        if required:
            check(result.returncode == 0, "Container operation failed: " + command[0])
        return result.stdout.strip()

    def wait_for(probe, message):
        deadline = time.monotonic() + 180
        while time.monotonic() < deadline:
            if probe():
                return
            time.sleep(2)
        raise SmokeFailure(message)

    jar = http.cookiejar.CookieJar()
    client = urllib.request.build_opener(
        urllib.request.ProxyHandler({}), urllib.request.HTTPCookieProcessor(jar)
    )
    base = ""

    def request(path, method="GET", body=None, content_type="application/json"):
        headers = {}
        if body is not None:
            headers["Content-Type"] = content_type
        token = next((c.value for c in jar if c.name == "ytmdl_csrf"), None)
        if token:
            headers["X-CSRF-Token"] = token
        req = urllib.request.Request(base + path, body, headers, method=method)
        try:
            with client.open(req, timeout=60) as response:
                status, raw = response.status, response.read()
        except urllib.error.HTTPError as error:
            status, raw = error.code, error.read()
        try:
            payload = json.loads(raw)
        except ValueError:
            payload = {}
        return status, payload

    def json_request(path, body):
        return request(path, "POST", json.dumps(body).encode())

    def fetch(path, headers=None):
        req = urllib.request.Request(base + path, headers=headers or {})
        try:
            with client.open(req, timeout=60) as response:
                return response.status, response.headers, response.read()
        except urllib.error.HTTPError as error:
            return error.code, error.headers, error.read()

    def rejected(path, body, content_type, statuses):
        # nginx reads an oversized body before it answers. The backend
        # answers at once and may close the connection while the client is
        # still sending; a closed connection is a rejection as well.
        try:
            status, _ = request(path, "POST", body, content_type)
        except OSError:
            return all_in_one
        return status in statuses

    def check_ytdlp():
        # The first yt-dlp that solves YouTube's current player challenges.
        # Older builds leave logged-in media sessions without audio formats,
        # so a stale or half-installed yt-dlp fails here, not in production.
        version = engine("exec", backend, "yt-dlp", "--version")
        check(re.fullmatch(r"\d{4}\.\d{2}\.\d{2}(\.\d+)?", version) is not None,
              "yt-dlp did not report a release version.")
        check(tuple(int(part) for part in version.split(".")[:3]) >= MIN_YTDLP,
              "yt-dlp " + version + " is older than " + ".".join(map(str, MIN_YTDLP)) + ".")
        # Without a URL, yt-dlp prints its verbose header and stops before any
        # request: no provider is contacted.
        result = subprocess.run(
            [args.engine, "exec", backend, "yt-dlp", "--ignore-config", "--verbose"],
            capture_output=True, text=True, timeout=180,
        )
        header = result.stdout + result.stderr
        runtimes = re.search(r"^\[debug\] JS runtimes: (.*)$", header, re.M)
        check(runtimes is not None and re.search(r"(?:^|, )deno-\d[\w.]*(?:,|$)", runtimes.group(1)),
              "yt-dlp reports no supported Deno JavaScript runtime.")
        libraries = re.search(r"^\[debug\] Optional libraries: (.*)$", header, re.M)
        check(libraries is not None and re.search(r"(?:^|, )yt_dlp_ejs-\d", libraries.group(1)),
              "yt-dlp does not load the EJS challenge solver (yt_dlp_ejs).")

    def check_security_headers(headers, what, policy=DOCUMENT_POLICY):
        # Exactly one of each: a second policy would be enforced as well.
        for name, value in {**SECURITY_HEADERS, "Content-Security-Policy": policy}.items():
            check(headers.get_all(name) == [value], what + " must carry exactly one " + name + ": " + value)
        check(not headers.get_all("Strict-Transport-Security"),
              what + " carries Strict-Transport-Security without HTTPS or configuration.")

    def check_web_contract():
        status, headers, shell = fetch("/")
        check(status == 200 and b'id="root"' in shell, "/ does not serve the application shell.")
        check(headers.get("Content-Type", "").startswith("text/html"), "The shell is not served as HTML.")
        check(headers.get("Cache-Control") == SHELL_CACHE, "The shell must be revalidated on every load.")
        check_security_headers(headers, "The shell")

        status, headers, body = fetch("/library/artists/smoke-route")
        check(status == 200 and body == shell, "A client-side route does not fall back to the shell.")
        check(headers.get("Cache-Control") == SHELL_CACHE, "The fallback shell must be revalidated.")

        match = re.search(rb'/assets/[A-Za-z0-9._-]+\.js', shell)
        check(match is not None, "The shell names no script bundle.")
        asset = match.group(0).decode()
        status, headers, plain = fetch(asset)
        check(status == 200 and plain, "The script bundle is not served.")
        check(headers.get("Cache-Control") == ASSET_CACHE, "Assets must be cached as immutable.")
        check("javascript" in headers.get("Content-Type", ""), "The script bundle has the wrong type.")
        check_security_headers(headers, "An asset")
        status, headers, packed = fetch(asset, {"Accept-Encoding": "gzip"})
        check(status == 200 and headers.get("Content-Encoding") == "gzip", "The script bundle is not sent gzip encoded.")
        check(gzip.decompress(packed) == plain, "The gzip encoded bundle differs from the plain one.")

        status, headers, body = fetch("/assets/smoke-missing-0000.js")
        check(status == 404 and b'id="root"' not in body, "A missing asset must be a 404, not the shell.")
        check_security_headers(headers, "A missing asset")

        status, headers, body = fetch("/offline-sw.js")
        check(status == 200 and b"ytmdl-offline-shell-" in body, "The offline service worker is not served.")
        check(args.version.encode() not in body, "The public service worker names the release version.")
        check_security_headers(headers, "The service worker")

        # Without a session the health answer is the overall status and
        # whether the database answers, nothing more.
        status, headers, body = fetch("/api/v1/health?scope=essential")
        data = json.loads(body)["data"]
        check(status == 200 and data.get("status") == "ok", "The API health is not served.")
        check(sorted(data) == ["checks", "status"] and list(data["checks"]) == ["database"]
              and data["checks"]["database"] == {"ok": True},
              "The health answer tells a stranger more than its status and the database check.")
        check(headers.get("Cache-Control") == "no-store", "The health answer may be cached.")
        check_security_headers(headers, "The API", API_POLICY)

        status, headers, body = fetch("/api/smoke-unknown")
        check(400 <= status < 500, "An unknown API path must be a client error.")
        check(headers.get("Content-Type", "").startswith("application/json") and "error" in json.loads(body),
              "An unknown API path must be answered by the API, not the shell.")
        check_security_headers(headers, "An API error", API_POLICY)

    def healthy():
        try:
            status, payload = request("/api/v1/health?scope=essential")
            return status == 200 and payload.get("data", {}).get("status") == "ok"
        except (OSError, urllib.error.URLError):
            return False

    def check_version():
        # Health names the version only with a session; the binary prints it
        # and exits without touching configuration or database.
        check(engine("exec", backend, "/app/musicdl", "-version") == args.version,
              "The backend does not report the expected version.")

    def multipart(data):
        boundary = "ytmdl-smoke-boundary"
        body = (
            b"--" + boundary.encode() + b"\r\n"
            b'Content-Disposition: form-data; name="file"; filename="cookies.txt"\r\n'
            b"Content-Type: text/plain\r\n\r\n" + data
            + b"\r\n--" + boundary.encode() + b"--\r\n"
        )
        return body, "multipart/form-data; boundary=" + boundary

    def check_forwarded_headers():
        # What the frontend tells the backend about the browser, observed at a
        # stand-in backend that answers with the headers it received. The test
        # itself plays the operator's reverse proxy: it sends the forwarded
        # headers such a proxy would add.
        echo = prefix + "-echo-backend"
        engine("network", "create", "--internal", echo_network)
        containers.append(echo)
        engine(
            "run", "-d", "--name", echo, "--network", echo_network, "--network-alias", "backend",
            "-e", "ECHO_CONF=server { listen 8080; location / { default_type text/plain; "
                  'return 200 "$http_x_forwarded_for|$http_x_forwarded_proto"; } }',
            args.frontend, "sh", "-c",
            'printf "%s" "$ECHO_CONF" > /etc/nginx/conf.d/default.conf && exec nginx -g "daemon off;"',
        )

        def seen_through(name, trusted):
            container = prefix + "-" + name
            containers.append(container)
            engine(
                "run", "-d", "--name", container, "--network", ingress,
                "-e", "NGINX_TRUSTED_PROXIES=" + trusted, "-e", "NGINX_HSTS_MAX_AGE=300",
                "-p", "127.0.0.1::8080", args.frontend,
            )
            engine("network", "connect", echo_network, container)
            port = engine("port", container, "8080/tcp").splitlines()[0].rsplit(":", 1)[1]
            check(port.isdigit(), "Published port could not be determined.")
            seen = []

            def probe():
                req = urllib.request.Request(
                    "http://127.0.0.1:" + port + "/api/echo",
                    headers={"X-Forwarded-For": "198.51.100.7", "X-Forwarded-Proto": "https"},
                )
                try:
                    with client.open(req, timeout=15) as response:
                        seen[:] = [response.read().decode(), response.headers.get_all("Strict-Transport-Security") or []]
                        return response.status == 200
                except (OSError, urllib.error.URLError):
                    return False

            wait_for(probe, "The frontend did not reach the stand-in backend.")
            return seen[0].split("|") + [seen[1]]

        address, scheme, hsts = seen_through("frontend-proxied", "0.0.0.0/0")
        check(address == "198.51.100.7" and scheme == "https",
              "A trusted proxy's forwarded address and scheme did not reach the backend.")
        check(hsts == ["max-age=300"], "HTTPS through a trusted proxy must get exactly one Strict-Transport-Security.")
        address, scheme, hsts = seen_through("frontend-direct", "")
        check(address != "198.51.100.7" and "," not in address and scheme == "http",
              "Forwarded headers from an untrusted peer reached the backend.")
        check(hsts == [], "An untrusted peer's X-Forwarded-Proto must not earn Strict-Transport-Security.")

    try:
        engine("network", "create", "--internal", network)
        # Docker suppresses published ports on internal networks. Only the
        # frontend joins this second network; the backend and DB stay isolated.
        engine("network", "create", ingress)
        for volume in volumes:
            engine("volume", "create", volume)
        # Synthetic credentials exist only for the lifetime of this stack.
        password = secrets.token_hex(24)
        engine(
            "run", "-d", "--name", database, "--network", network,
            "--network-alias", "db", "-e", "POSTGRES_DB=ytmdl_smoke",
            "-e", "POSTGRES_USER=ytmdl", "-e", "POSTGRES_PASSWORD=" + password,
            "-v", volumes[0] + ":/var/lib/postgresql", "docker.io/library/postgres:18-alpine",
        )
        wait_for(
            lambda: subprocess.run(
                [args.engine, "exec", database, "pg_isready", "-U", "ytmdl", "-d", "ytmdl_smoke"],
                capture_output=True, timeout=15,
            ).returncode == 0,
            "Disposable PostgreSQL did not become ready.",
        )
        if all_in_one:
            # The single container is published itself: it starts on the
            # ingress network and joins the isolated one for the database.
            backend_command = (
                "run", "-d", "--name", backend, "--network", ingress,
                "-e", "MUSICDL_DATABASE_URL=postgres://ytmdl:" + password + "@db:5432/ytmdl_smoke?sslmode=disable",
                "-v", volumes[1] + ":/data", "-v", volumes[2] + ":/music",
                "-p", "127.0.0.1::8080", args.all_in_one,
            )
        else:
            backend_command = (
                "run", "-d", "--name", backend, "--network", network,
                "--network-alias", "backend",
                "-e", "MUSICDL_DATABASE_URL=postgres://ytmdl:" + password + "@db:5432/ytmdl_smoke?sslmode=disable",
                "-v", volumes[1] + ":/data", "-v", volumes[2] + ":/music", args.backend,
            )

        def start_backend():
            nonlocal base
            engine(*backend_command)
            if all_in_one:
                engine("network", "connect", network, backend)
                base = published_base()

        def published_base():
            port = engine("port", frontend, "8080/tcp").splitlines()[0].rsplit(":", 1)[1]
            check(port.isdigit(), "Published port could not be determined.")
            return "http://127.0.0.1:" + port

        start_backend()
        if not all_in_one:
            engine(
                "run", "-d", "--name", frontend, "--network", ingress,
                "-p", "127.0.0.1::8080", args.frontend,
            )
            engine("network", "connect", network, frontend)
            base = published_base()
            # The stack above runs without a trusted proxy. The configuration
            # must also load with one, and a list that is not made of addresses
            # must stop the container instead of being dropped silently.
            engine(
                "run", "--rm", "-e", "NGINX_TRUSTED_PROXIES=192.0.2.10, 10.0.0.0/8,fd00::/8",
                args.frontend, "nginx", "-t",
            )
            bad = subprocess.run(
                [args.engine, "run", "--rm", "-e", "NGINX_TRUSTED_PROXIES=192.0.2.10;include /etc/passwd",
                 args.frontend, "nginx", "-t"],
                capture_output=True, text=True, timeout=180,
            )
            check(bad.returncode != 0, "A malformed NGINX_TRUSTED_PROXIES list was accepted.")
            print("PASS: the frontend accepts a trusted proxy list and refuses a malformed one", flush=True)
            check_forwarded_headers()
            print("PASS: forwarded address and scheme reach the backend from a trusted proxy only", flush=True)
        wait_for(healthy, "Stack did not serve the expected healthy release.")
        check_version()
        engine("exec", backend, "fpcalc", "-version")
        check(engine("exec", backend, "id", "-u") == "10001", "The backend does not run as UID 10001.")
        print("PASS: release images start with Chromaprint and serve the expected version", flush=True)

        check_ytdlp()
        print("PASS: yt-dlp " + ".".join(map(str, MIN_YTDLP)) + " or newer with Deno and the EJS solver",
              flush=True)

        check_web_contract()
        print("PASS: shell, assets, security headers and API errors match the web contract", flush=True)

        request("/api/v1/auth/status")
        setup = {"username": "release-smoke", "display_name": "Release Smoke", "password": secrets.token_urlsafe(32)}
        status, payload = json_request("/api/v1/auth/setup", setup)
        check(status == 403 and payload.get("error", {}).get("code") == "SETUP_TOKEN_INVALID",
              "Setup without the setup token was not refused.")
        setup_token = install.setup_token(engine("logs", backend))
        check(setup_token is not None, "The backend logged no setup token.")
        status, _ = json_request("/api/v1/auth/setup", dict(setup, setup_token=setup_token))
        check(status == 201, "Administrator setup failed.")
        print("PASS: setup needs the setup token from the backend log", flush=True)
        status, payload = request("/api/v1/settings")
        check(status == 200 and payload["data"]["combined_audio_fallback"] is False,
              "Combined-stream fallback must default to disabled.")

        size = 25 * 1024 * 1024
        header = b"# Netscape HTTP Cookie File\n.example.invalid\tTRUE\t/\tFALSE\t2147483647\tsmoke\tfixture\n"
        # Short comment lines fill the file to the exact accepted boundary.
        remaining = size - len(header)
        comment = b"#" + b"x" * 1022 + b"\n"
        tail = remaining % len(comment)
        cookies = header + comment * (remaining // len(comment))
        if tail:
            cookies += b"\n" if tail == 1 else b"#" + b"x" * (tail - 2) + b"\n"
        digest = hashlib.sha256(cookies).hexdigest()
        ids = []
        for route in ("/api/v1/media-sessions", "/api/v1/admin/media-sessions"):
            status, payload = json_request(route, {"name": "Release smoke", "enabled": False})
            check(status == 201, "Media-session creation failed.")
            session_id = payload["data"]["id"]
            check(bool(re.fullmatch(r"[a-zA-Z0-9_-]+", session_id)), "Invalid fixture session id.")
            ids.append(session_id)
            body, content_type = multipart(cookies)
            status, payload = request(route + "/" + session_id + "/cookies", "POST", body, content_type)
            check(status == 200 and payload["data"]["session"]["has_credentials"],
                  "Exact 25 MiB multipart cookie upload failed.")
            body, content_type = multipart(cookies + b"\n")
            status, payload = request(route + "/" + session_id + "/cookies", "POST", body, content_type)
            check(status == 400 and payload.get("error", {}).get("code") == "INVALID_REQUEST",
                  "A cookie file above 25 MiB was not rejected by the API.")
        print("PASS: both upload aliases accept 25 MiB and reject larger files", flush=True)

        status, payload = request("/api/v1/health")
        check(status == 200 and payload["data"].get("version") == args.version
              and "features" in payload["data"] and "uptime_seconds" in payload["data"],
              "Signed in, the health answer must carry version, uptime and features.")

        check(rejected("/api/v1/media-sessions", b" " * (1024 * 1024 + 1), "application/json", (400,)),
              "Ordinary API requests must retain their 1 MiB body limit.")
        body, content_type = multipart(cookies + b"\n" * (1024 * 1024))
        # nginx answers 413 itself; without it, the API's own 26 MiB limit
        # answers 400.
        check(rejected("/api/v1/media-sessions/" + ids[0] + "/cookies", body, content_type,
                       (400,) if all_in_one else (413,)),
              "Request bodies above 26 MiB must be rejected.")

        def check_persistence():
            for session_id in ids:
                filename = "/data/cookies/" + session_id + ".cookies.txt"
                stored = engine("exec", backend, "sha256sum", filename).split()[0]
                permissions = engine("exec", backend, "stat", "-c", "%a", filename)
                check(stored == digest and permissions == "600", "Stored cookie content or permissions changed.")
                status, payload = request("/api/v1/media-sessions/" + session_id)
                check(status == 200 and payload["data"]["has_credentials"], "Cookie metadata was not preserved.")

        check_persistence()
        engine("restart", "--time", "40", backend)
        if all_in_one:
            # A restart may publish the container on another host port.
            base = published_base()
        wait_for(healthy, "Backend restart did not recover.")
        check_persistence()
        engine("stop", "--time", "40", backend)
        engine("rm", backend)
        start_backend()
        wait_for(healthy, "Backend recreation did not recover.")
        check_persistence()
        check(install.setup_token(engine("logs", backend)) is None, "A set-up instance logged a setup token.")
        print("PASS: cookies and authentication survive restart and recreation", flush=True)
    finally:
        # Only this invocation's randomly named resources are removed.
        for container in reversed(containers):
            engine("rm", "-f", container, required=False)
        for volume in volumes:
            engine("volume", "rm", volume, required=False)
        engine("network", "rm", echo_network, required=False)
        engine("network", "rm", ingress, required=False)
        engine("network", "rm", network, required=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", choices=("docker", "podman"), default="docker")
    parser.add_argument("--backend")
    parser.add_argument("--frontend")
    parser.add_argument("--all-in-one", help="the single image that serves the web application itself")
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    if (args.all_in_one is None) == (args.backend is None or args.frontend is None):
        parser.error("give either --backend and --frontend, or --all-in-one")
    if args.all_in_one is not None and (args.backend or args.frontend):
        parser.error("--all-in-one replaces --backend and --frontend")
    try:
        smoke(args)
    except SmokeFailure as error:
        print("FAIL: " + str(error), file=sys.stderr)
        return 1
    except (OSError, ValueError, KeyError, subprocess.TimeoutExpired):
        # No URLs, credentials, response bodies or container output in diagnostics.
        print("FAIL: isolated release container smoke test", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
