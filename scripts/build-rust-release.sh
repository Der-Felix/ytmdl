#!/usr/bin/env bash
#
# build-rust-release.sh [amd64] [arm64]
# Builds the Rust v2 release files from Containerfile.rust: one image archive
# (server and web application) and the static ytmdlctl per Linux architecture,
# plus SHA256SUMS. One run produces one complete set and replaces the previous
# one. Nothing is pushed, tagged remotely or published. The Go release
# (build-release-artifacts.sh) is separate.
#
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

if [ "$#" -eq 0 ]; then
  set -- amd64 arm64
fi
for arch in "$@"; do
  case "${arch}" in
    amd64|arm64) ;;
    *) echo "usage: $0 [amd64] [arm64]" >&2; exit 2 ;;
  esac
done

package_version() { sed -n 's/^version = "\(.*\)"$/\1/p' "$1" | head -n 1; }
VERSION="$(package_version rust/Cargo.toml)"
for manifest in rust/cli/Cargo.toml rust/web/Cargo.toml; do
  if [ -z "${VERSION}" ] || [ "$(package_version "${manifest}")" != "${VERSION}" ]; then
    echo "Error: ${manifest} and rust/Cargo.toml name different versions" >&2
    exit 1
  fi
done

# --dirty marks builds that contain uncommitted changes to tracked files.
COMMIT="${COMMIT:-$(git describe --always --dirty --exclude '*')}"
BUILD_DATE="${BUILD_DATE:-$(date -u +"%Y-%m-%dT%H:%M:%SZ")}"
OUTPUT_DIR="${OUTPUT_DIR:-dist/rust}"

mkdir -p "${OUTPUT_DIR}"
rm -f "${OUTPUT_DIR}"/ytmdlctl-linux-* "${OUTPUT_DIR}"/ytmdl-rust-*.tar.gz "${OUTPUT_DIR}/SHA256SUMS"

container=""
trap 'if [ -n "${container}" ]; then docker rm "${container}" >/dev/null; fi' EXIT

for arch in "$@"; do
  image="ytmdl-rust:${VERSION}-${arch}"
  cli="${OUTPUT_DIR}/ytmdlctl-linux-${arch}"
  echo "==> ${image} (${COMMIT})"
  # Without provenance the archive holds one plain image that podman loads too.
  docker build --platform "linux/${arch}" --provenance=false --file Containerfile.rust \
    --build-arg "VERSION=${VERSION}" \
    --build-arg "COMMIT=${COMMIT}" \
    --build-arg "BUILD_DATE=${BUILD_DATE}" \
    --label "org.opencontainers.image.source=https://github.com/Der-Felix/ytmdl" \
    --label "org.opencontainers.image.licenses=Apache-2.0" \
    --label "org.opencontainers.image.version=${VERSION}" \
    --label "org.opencontainers.image.revision=${COMMIT}" \
    --tag "${image}" .

  server_version="$(docker run --rm --platform "linux/${arch}" "${image}" --version)"
  if [ "${server_version}" != "${VERSION}" ]; then
    echo "Error: the server reports ${server_version}, expected ${VERSION}" >&2
    exit 1
  fi
  cli_version="$(docker run --rm --platform "linux/${arch}" --entrypoint ytmdlctl "${image}" version)"
  for expected in "ytmdlctl version: ${VERSION}" "platform:        linux/${arch}"; do
    if ! grep -Fxq "${expected}" <<<"${cli_version}"; then
      echo "Error: ytmdlctl does not report '${expected}'" >&2
      exit 1
    fi
  done

  container="$(docker create --platform "linux/${arch}" "${image}")"
  docker cp "${container}:/usr/local/bin/ytmdlctl" "${cli}"
  docker rm "${container}" >/dev/null
  container=""
  chmod 0755 "${cli}"
  docker save "${image}" | gzip -n > "${OUTPUT_DIR}/ytmdl-rust-${VERSION}-linux-${arch}.tar.gz"
done

cd "${OUTPUT_DIR}"
if command -v sha256sum >/dev/null 2>&1; then
  sha=(sha256sum)
else
  sha=(shasum -a 256)
fi
"${sha[@]}" ytmdlctl-linux-* ytmdl-rust-*.tar.gz > SHA256SUMS
"${sha[@]}" -c SHA256SUMS
