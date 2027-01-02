#!/usr/bin/env bash
# Build the two unsigned macOS host CLIs on a Mac with both rustup targets.
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "${BASH_SOURCE[0]}")/.."
export YTMDLCTL_VERSION YTMDLCTL_COMMIT YTMDLCTL_DATE
YTMDLCTL_VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' rust/cli/Cargo.toml | head -n 1)"
YTMDLCTL_COMMIT="${COMMIT:-$(git describe --always --dirty --exclude '*')}"
YTMDLCTL_DATE="${BUILD_DATE:-$(date -u +'%Y-%m-%dT%H:%M:%SZ')}"
out="${OUTPUT_DIR:-dist/rust-macos}"
mkdir -p "$out"
for arch in arm64 amd64; do
  case "$arch" in
    arm64) cpu=arm64; target=aarch64-apple-darwin ;;
    amd64) cpu=x86_64; target=x86_64-apple-darwin ;;
  esac
  rustup run stable cargo build --locked --release --manifest-path rust/cli/Cargo.toml \
    --target-dir rust/cli/target --target "$target"
  file="$out/ytmdlctl-darwin-$arch"
  install -m 755 "rust/cli/target/$target/release/ytmdlctl" "$file"
  lipo "$file" -verify_arch "$cpu"
  if [ "$(uname -m)" = "$cpu" ]; then
    "$file" version | grep -Fx "ytmdlctl version: $YTMDLCTL_VERSION"
  fi
done
cd "$out"
shasum -a 256 ytmdlctl-darwin-amd64 ytmdlctl-darwin-arm64 > SHA256SUMS
shasum -a 256 -c SHA256SUMS
