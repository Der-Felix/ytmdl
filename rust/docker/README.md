# Local Rust stack

Run from the repository root with Docker Compose and a private shell. This
creates a new PostgreSQL 18 database, library, staging area and application
state. It does not import an existing installation. Keep the environment
file outside the checkout and reuse it across restarts.

```sh
umask 077
config=$(mktemp "$HOME/.ytmdl-v2.XXXXXXXX")
printf 'YTMDL_V2_DB_PASSWORD=%s\n' "$(openssl rand -hex 32)" > "$config"
docker compose --env-file "$config" -f compose.rust.yaml up --build -d
```

Open <http://127.0.0.1:18080/>. For initial setup, copy the token directly
to the clipboard on macOS and paste it into the setup form. Clear the
clipboard after use. The server rejects setup once an account exists.

```sh
docker compose --env-file "$config" -f compose.rust.yaml exec -T server cat /data/setup-token | pbcopy
```

Use the same Compose command with `down` to stop the stack. Keep the
volumes and the private file. The database password initializes the role
on first launch only. Docker administrators can inspect container
environment variables. The application role is a non-superuser that owns
its database. No database port is published. Only the server binds to
host loopback. Keep this configuration local. Public installations require
a separate deployment review, HTTPS and secure cookies.

## Verification

Run `python3 rust/tests/container.py` with the local image already built.
It creates a random Compose project, checks a fresh schema, an authenticated
session across restart and compressed WASM delivery, then deletes only the
test project's volumes. Set `YTMDL_V2_IMAGE` to exercise another local tag.

For a separate concurrency test run `cargo build --locked --release` in
`rust/`, then `SOAK_SECONDS=300 python3 tests/soak.py`. PostgreSQL tools
must be on PATH. Seven readers page through 1,000 subscriptions while one
writer toggles twenty entries at a time. The test checks the final state
and reports read latency and resident memory. Use longer durations for
extended observation. All data is synthetic.

## Release archives

The Rust release workflow prepares Linux images and host CLIs, unsigned
macOS host CLIs and a local Compose archive. The checksums detect damaged
files. They do not authenticate the publisher. Use only a trusted build.
On Linux, run `sha256sum -c SHA256SUMS` before extracting the Compose
archive. On macOS, use `shasum -a 256 -c SHA256SUMS`. Restore execute
permission on the extracted host CLI if your archive tool removed it.

Use an empty directory for the extracted Compose files. Run `docker load
--input` with the matching Linux image archive, set `YTMDL_V2_IMAGE` to
the tag printed by Docker, and run the local setup above with `--no-build`
in place of `--build`. PostgreSQL is pulled separately. The v1 installer,
release manifest and automatic upgrade channel remain separate. Never
point the local test installation at the v1 volumes.

## Gateway error pages for Nginx

When the server is down, the browser cannot download the web player. To
serve the German fallback pages independently, copy the four files from
`rust/docker/proxy-errors/` to `/srv/ytmdl-errors/` on the proxy. The pages
need no JavaScript, upstream assets or third-party fonts.

Add these locations to the existing HTTPS server block. Keep the existing
proxy settings for the API, streams and assets. In the location that proxies
web navigation, enable interception and add the three error mappings below.
Keep these mappings out of API locations so JSON responses stay intact.
The example assumes a local Compose instance on port 18080.

```nginx
location = /_ytmdl_error/error.css {
    alias /srv/ytmdl-errors/error.css;
    default_type text/css;
}
location ^~ /_ytmdl_error/ {
    internal;
    alias /srv/ytmdl-errors/;
    default_type text/html;
    add_header Cache-Control "no-store" always;
    add_header Content-Security-Policy "default-src 'none'; style-src 'self'; frame-ancestors 'none'" always;
}
location /api/ { proxy_pass http://127.0.0.1:18080; }
location /assets/ { proxy_pass http://127.0.0.1:18080; }
location / {
    proxy_pass http://127.0.0.1:18080;
    proxy_intercept_errors on;
    error_page 502 /_ytmdl_error/502.html;
    error_page 503 /_ytmdl_error/503.html;
    error_page 504 /_ytmdl_error/504.html;
}
```

Retain your forwarded headers, streaming timeouts and TLS security headers
when adapting these locations. Check the configuration with `nginx -t`
before reloading. Each fallback preserves the original HTTP status.

Run `rust/tests/proxy-errors.sh` from the repository root to check the
example in an isolated Nginx container. The test simulates an upstream
disconnect, maintenance and a gateway timeout. It checks that API responses
keep their original body and direct access to the error documents is blocked.
