#!/bin/sh
set -eu
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
mode=${1:-release}
case "$mode" in
release) flag=--release; names=--remove-name-section ;;
debug) flag=; names= ;;
*) echo "usage: ./build.sh [release|debug]" >&2; exit 2 ;;
esac
rustup run "${YTMDL_WEB_TOOLCHAIN:-stable}" cargo build --locked --target wasm32-unknown-unknown $flag
out=$(mktemp -d "$PWD/target/shell.XXXXXX")
trap 'rm -rf "$out"' EXIT
wasm-bindgen $names --target web --no-typescript --out-dir "$out" --out-name ytmdl "target/wasm32-unknown-unknown/$mode/ytmdl_web.wasm"
cp start.js "$out/"
python3 package.py "$out"
