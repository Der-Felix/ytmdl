#!/bin/sh
# The browser tests use only disposable or mocked data and digitally silent audio.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --bin ytmdl-server
(
  cd web
  export PATH="$HOME/.cargo/bin:$PATH"
  rustup run stable cargo fmt --check
  rustup run stable cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings
  rustup run stable cargo test --locked
  ./build.sh
)
for browser in ${WEB_BROWSERS:-chromium firefox webkit}; do
  WEB_BROWSER="$browser" WEB_TEST_SCOPE=full python3 tests/web_flow.py
  WEB_BROWSER="$browser" WEB_TEST_SCOPE=audio python3 tests/web_flow.py
  if [ "$browser" = chromium ]; then
    WEB_BROWSER=chromium WEB_TEST_SCOPE=pages python3 tests/web_flow.py
  fi
done
node --test tests/subscriptions_ui/compare.test.mjs
node tests/subscriptions_ui/run.mjs web/dist --runs=5 --compare=tests/subscriptions_ui/baseline.json
