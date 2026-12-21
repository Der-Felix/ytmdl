# syntax=docker/dockerfile:1

FROM --platform=$BUILDPLATFORM docker.io/library/golang:1.26-alpine@sha256:4d2cf55d41880773be5cf6ad35fbdd53d3555d44e476a7892594482eac973bbe AS builder

WORKDIR /src/backend

COPY backend/go.mod backend/go.sum ./
RUN go mod download

COPY backend/ ./
COPY .release-version /src/.release-version

ARG TARGETOS TARGETARCH
ARG VERSION=""
RUN build_version="${VERSION:-$(cat /src/.release-version)}" && \
    CGO_ENABLED=0 GOOS=${TARGETOS:-linux} GOARCH=${TARGETARCH:-amd64} go build \
      -trimpath \
      -ldflags="-s -w -X main.version=${build_version}" \
      -o /out/musicdl \
      ./cmd/server

FROM docker.io/library/alpine:3.24@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf AS runtime

# yt-dlp comes from PyPI, pinned to one version and its wheel hash, because the
# Alpine package lags behind YouTube's player changes (2026.10.21 can no longer
# solve the player challenges). The Alpine packages below are the ones the
# Alpine yt-dlp package depends on: Python, its optional libraries, the EJS
# challenge solver (yt-dlp-ejs) and Deno as its JavaScript runtime. pip is only
# present for this one install and removed in the same layer. The wheel is pure
# Python, so the same pin serves linux/amd64 and linux/arm64.
# Keep YTDLP_VERSION and YTDLP_SHA256 in step with Containerfile.all-in-one.
ARG YTDLP_VERSION=2026.11.23
ARG YTDLP_SHA256=e9188e0c559905f7ee05acc1ba0b6fb3f310e7565bf6dea5f62b5300e0775e35
# The pinned base gets the security updates Alpine has published since, as in
# frontend/Containerfile and Containerfile.all-in-one.
RUN apk upgrade --no-cache && \
    apk add --no-cache \
      ca-certificates \
      ffmpeg \
      chromaprint \
      attr \
      python3 \
      py3-brotli \
      py3-mutagen \
      py3-pycryptodomex \
      py3-secretstorage \
      py3-websockets \
      deno \
      yt-dlp-ejs \
      yt-dlp-ejs-rt-deno && \
    apk add --no-cache --virtual .yt-dlp-install py3-pip && \
    printf 'yt-dlp==%s --hash=sha256:%s\n' "${YTDLP_VERSION}" "${YTDLP_SHA256}" > /tmp/yt-dlp.txt && \
    pip install --no-cache-dir --disable-pip-version-check --root-user-action=ignore \
      --break-system-packages --no-deps --only-binary=:all: --require-hashes \
      -r /tmp/yt-dlp.txt && \
    rm /tmp/yt-dlp.txt && \
    apk del --no-cache .yt-dlp-install && \
    test "$(/usr/bin/yt-dlp --version)" = "${YTDLP_VERSION}" && \
    addgroup -S -g 10001 musicdl && \
    adduser -S -D -H -u 10001 -G musicdl musicdl && \
    install -d -o root -g root -m 0755 /app && \
    install -d -o musicdl -g musicdl -m 0755 /data /music /tmp/musicdl

COPY --from=builder /out/musicdl /app/musicdl

# MUSICDL_DATABASE_URL has no default on purpose: the backend must be pointed
# at a PostgreSQL server explicitly and refuses to start without one.
ENV MUSICDL_LISTEN_ADDR=0.0.0.0:8080 \
    MUSICDL_LIBRARY=/music \
    MUSICDL_COOKIE_DIR=/data/cookies \
    MUSICDL_CONCURRENT_DOWNLOADS=2 \
    MUSICDL_YTDLP=/usr/bin/yt-dlp \
    MUSICDL_FFMPEG=/usr/bin/ffmpeg \
    MUSICDL_FFPROBE=/usr/bin/ffprobe \
    HOME=/tmp/musicdl \
    XDG_CACHE_HOME=/tmp/musicdl/.cache \
    DENO_DIR=/tmp/musicdl/deno

WORKDIR /app
VOLUME ["/data", "/music"]
EXPOSE 8080
STOPSIGNAL SIGTERM

USER musicdl:musicdl

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD wget -q -O /dev/null 'http://127.0.0.1:8080/api/v1/health?scope=essential' || exit 1

ENTRYPOINT ["/app/musicdl"]
