#!/bin/sh
# Local differential test. Nothing connects to a configured application database.
set -eu
cd "$(dirname "$0")/../.."
work=$(mktemp -d /tmp/ytmdl-replay.XXXXXXXX)
pg=$(pg_config --bindir)
pid=
cleanup() {
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" || true
  fi
  if [ -f "$work/db/postmaster.pid" ]; then
    "$pg/pg_ctl" -D "$work/db" -m fast stop || return
  fi
  rm -rf "$work"
}
trap cleanup EXIT
trap 'exit 1' INT TERM
mkdir -p "$work/home" "$work/library" "$work/staging" "$work/rust/tests"
cp backend/internal/database/repository/trash_payload.sql "$work/"
cp -R rust/app-cases "$work/rust/"
cp rust/tests/provider_flow.py rust/tests/subscription_flow.py rust/tests/jobs_flow.py rust/tests/artwork_flow.py rust/tests/stream_flow.py rust/tests/library_flow.py rust/tests/listening_flow.py rust/tests/collections_flow.py rust/tests/import.sh rust/tests/auth_flow.py rust/tests/original.sh rust/tests/candidate.sh "$work/rust/tests/"
(cd backend && go build -o "$work/original" ./cmd/server && go test -c -o "$work/catalogue" ./internal/api/handlers)
cargo build --locked --manifest-path rust/Cargo.toml
cp rust/target/debug/ytmdl-server "$work/candidate"
cd "$work"
"$pg/initdb" -D db --auth-local=trust --auth-host=reject --no-locale -E UTF8 > init.log
"$pg/pg_ctl" -D db -l "$work/db.log" -o "-c listen_addresses='' -k $work" start
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
mock_port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
isolated() {
  env -i PATH="$PATH" HOME="$work/home" YTMDL_TEST_ROOT="$work" YTMDL_GO_UPSTREAM="127.0.0.1:$port" MOCK_PORT="$mock_port" \
      HTTPS_PROXY=http://127.0.0.1:1 HTTP_PROXY=http://127.0.0.1:1 NO_PROXY=localhost,127.0.0.1 "$@"
}
env -i PATH="$PATH" HOME="$work/home" YTMDL_TEST_ROOT="$work" PORT="$port" \
    HTTPS_PROXY=http://127.0.0.1:1 HTTP_PROXY=http://127.0.0.1:1 ./rust/tests/original.sh &
pid=$!
python3 - "$port" <<'PY'
import http.client, sys, time
for _ in range(150):
    try:
        conn = http.client.HTTPConnection("127.0.0.1", int(sys.argv[1]), timeout=2)
        conn.request("GET", "/api/v1/health?scope=essential")
        if conn.getresponse().status == 200:
            break
    except OSError:
        pass
    finally:
        conn.close()
    time.sleep(0.1)
else:
    sys.exit("isolated Go backend did not become ready")
PY
# The Rust status endpoint explicitly forbids caching a CSRF-bearing response.
# Apply the additional expectation only to this disposable candidate fixture.
sed '/^\[response.headers\]$/a\
cache-control = "no-store"
' rust/app-cases/http/status.toml > status.toml
mv status.toml rust/app-cases/http/status.toml
isolated rust-anything app replay . --build ./rust/tests/candidate.sh --redact
isolated env GO_BASELINE="${GO_BASELINE:-}" python3 rust/tests/auth_flow.py
kill "$pid"
wait "$pid" || true
pid=
isolated sh rust/tests/import.sh
