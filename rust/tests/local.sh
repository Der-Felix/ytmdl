#!/bin/sh
# Run the full local server migration check without contacting a running instance.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
(cd ../backend && YTMDL_TEST_GROUPER="$PWD/../rust/target/debug/ytmdl-server" go test -count=1 ./internal/discography)
(cd ../backend && YTMDL_TEST_CONVERTER="$PWD/../rust/target/debug/ytmdl-server" go test -count=1 -run "^TestRustConverter$" ./internal/downloader)
python3 tests/entry.py
python3 tests/webapp.py
tests/compare.sh
tests/replay.sh
python3 tests/config_flow.py
python3 tests/providers_flow.py
python3 tests/subscriptions_providers.py
YTMDL_TEST_SERVER="$PWD/target/debug/ytmdl-server" python3 tests/media_flow.py
python3 tests/dispatch_flow.py
python3 tests/placement_flow.py
python3 tests/worker_extras.py
python3 tests/lyrics_providers.py
python3 tests/worker_flow.py
python3 tests/cover_providers.py
python3 tests/staging_flow.py
python3 tests/mix_cache.py
python3 tests/mixes_flow.py
