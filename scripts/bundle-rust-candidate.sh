#!/usr/bin/env bash
# Assemble verified CI artifacts or locally built parts into a fresh directory.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
parts=${1:-parts}
out=${2:-bundle}
if command -v sha256sum >/dev/null 2>&1; then
  sha=(sha256sum)
else
  sha=(shasum -a 256)
fi
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' rust/Cargo.toml | head -n 1)
for arch in arm64 amd64 macos; do
  dir="$parts/rust-v2-$arch"
  (cd "$dir" && "${sha[@]}" -c SHA256SUMS)
  if [ "$arch" = macos ]; then
    test -s "$dir/ytmdlctl-darwin-amd64"
    test -s "$dir/ytmdlctl-darwin-arm64"
  else
    test -s "$dir/ytmdlctl-linux-$arch"
    test -s "$dir/ytmdl-rust-$version-linux-$arch.tar.gz"
    test -s "$dir/scan-rust-linux-$arch.json"
    test -s "$dir/sbom-rust-linux-$arch.spdx.json"
  fi
done
mkdir "$out"
for arch in arm64 amd64 macos; do
  for entry in "$parts/rust-v2-$arch"/*; do
    if [ "$(basename "$entry")" != SHA256SUMS ]; then
      cp "$entry" "$out/"
    fi
  done
done
COPYFILE_DISABLE=1 tar -czf "$out/local-compose.tar.gz" compose.rust.yaml rust/docker/init.sh rust/docker/README.md rust/docker/proxy-errors/{502.html,503.html,504.html,error.css}
cd "$out"
chmod 755 ytmdlctl-*
"${sha[@]}" -- * > SHA256SUMS
"${sha[@]}" -c SHA256SUMS
