# Test environment of scripts/full-test.py; never published. The versions come
# from the script, which reads them from backend/go.mod and ci.yml.
ARG GO_VERSION
FROM docker.io/library/golang:${GO_VERSION}-trixie

# What the backend job in .github/workflows/ci.yml installs, and what its
# runner already has.
RUN apt-get update -qq \
 && apt-get install -y -qq --no-install-recommends ca-certificates curl ffmpeg git gnupg libchromaprint-tools python3 \
 && install -d /etc/apt/keyrings \
 && curl -fsSL https://www.postgresql.org/media/keys/ACCC4CF8.asc | gpg --dearmor -o /etc/apt/keyrings/postgresql.gpg \
 && echo "deb [signed-by=/etc/apt/keyrings/postgresql.gpg] https://apt.postgresql.org/pub/repos/apt trixie-pgdg main" > /etc/apt/sources.list.d/pgdg.list \
 && apt-get update -qq \
 && apt-get install -y -qq --no-install-recommends postgresql-client-18 \
 && rm -rf /var/lib/apt/lists/*
ENV PATH=/usr/lib/postgresql/18/bin:$PATH

ARG GOVULNCHECK_VERSION
RUN GOBIN=/usr/local/bin go install "golang.org/x/vuln/cmd/govulncheck@${GOVULNCHECK_VERSION}"

# Not root: some tests check that a directory without write permission is refused.
RUN useradd -m -u 1000 ci \
 && install -d -o ci -g ci /src /home/ci/go /home/ci/go/pkg /home/ci/go/pkg/mod /home/ci/.cache /home/ci/.cache/go-build
USER ci
ENV GOPATH=/home/ci/go GOCACHE=/home/ci/.cache/go-build
WORKDIR /src
