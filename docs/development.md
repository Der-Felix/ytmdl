# Development Guide

This document describes how to set up, build, test, and contribute to YTMDL locally.

## GitHub-only Development Model

Development and integration take place exclusively at
[Der-Felix/ytmdl on GitHub](https://github.com/Der-Felix/ytmdl). Create a feature
branch from the latest `dev` and submit a PR to `dev`. Wait for the final commit's
GitHub CI and follow applicable branch protection before merging. `main` is the
reviewed stable branch; promotion, release tags and production deployment need
separate scope and approval. Do not push private history, internal configuration,
credentials or local overrides. See [CONTRIBUTING](https://github.com/Der-Felix/ytmdl/blob/dev/CONTRIBUTING.md).

The non-publishing `.github/workflows/ci.yml` checks frontend tests/lint/build
and backend formatting/vet/build/tests/race tests with isolated PostgreSQL 18.
A development PR does not invoke the release or documentation deployment jobs.

## Prerequisites

- **Go:** the version required by `backend/go.mod` (currently 1.26.12)
- **Node.js / Bun:** Bun 1.1+ (or Node 20+ with npm)
- **Container Runtime:** Podman or Docker with Compose
- **PostgreSQL:** 18 server and client tools (for running integration tests)
- **CLI Tools:** `ffmpeg`, `ffprobe`, `yt-dlp`

## Local Development Setup

### 1. Backend

The Go backend code is located in the `backend/` directory.

```sh
cd backend

# Format and analyze code
gofmt -w .
go vet ./...

# Build server binary
go build -o server ./cmd/server
```

#### Running Backend Tests

Backend tests include both unit tests and PostgreSQL integration tests. If `MUSICDL_TEST_DATABASE_URL` is set, integration tests run automatically with an isolated schema per test package:

```sh
# Optional: Spin up a local PostgreSQL test container
podman run -d --rm --name ytmdl-pgtest \
  -e POSTGRES_USER=ytmdl -e POSTGRES_PASSWORD=testpw -e POSTGRES_DB=ytmdl_test \
  -p 127.0.0.1:55432:5432 docker.io/library/postgres:18-alpine

# Run tests
export MUSICDL_TEST_DATABASE_URL='postgres://ytmdl:testpw@127.0.0.1:55432/ytmdl_test?sslmode=disable'
go test -count=1 ./...

# Race condition detection
go test -race ./...
```

### Dependencies: Dependabot and govulncheck

**govulncheck** reports known vulnerabilities in the Go modules and the
standard library that the backend actually calls. CI runs it as the job
`govulncheck` whenever the backend job runs, and `govulncheck.yml` runs the same
scan every Monday from the default branch, so a new advisory is noticed without
a pull request. It fails only on vulnerabilities in code that is reached;
findings in imported but uncalled code are listed and do not fail. Run it
locally with the version pinned in both workflows:

```sh
cd backend
go run golang.org/x/vuln/cmd/govulncheck@v1.11.0 ./...
```

A standard library finding is fixed by raising the patch version in the `go`
line of `backend/go.mod` (CI, release and upgrade qualification install exactly
that version) and the `golang:1.26-alpine` digest in `Containerfile` and
`Containerfile.all-in-one` to a build of the same or a newer patch release. A
module finding is fixed with `go get <module>@<smallest fixed version>` and
`go mod tidy`.

**Dependabot** (`.github/dependabot.yml`) checks once a week, on Mondays, and
opens grouped pull requests against `dev`: Go modules, the Bun projects
(`frontend`, `docs`, `scripts/browser`), the GitHub Actions, the base images of
the three Containerfiles (digest updates; new Go, Alpine and nginx minor
versions are raised by hand) and the PostgreSQL image in the Compose files
(major 18 only). It does not see yt-dlp, which the Containerfiles install from
PyPI with a pinned version and wheel hash; raise `YTDLP_VERSION` and
`YTDLP_SHA256` by hand in both files together. Security updates ignore
`target-branch`: GitHub opens them against the default branch (`main`), so
bring such a change into `dev` as well. The Apple package has no external
dependencies and is not configured.

### 2. Frontend

The frontend is a single-page application built with React, TypeScript, Vite, Tailwind CSS, and Base UI located in `frontend/`.

```sh
cd frontend

# Install dependencies
bun install

# Run development server with live reload (proxies /api to backend:8080)
bun run dev

# Run unit and component tests
bun test

# Type check
bunx tsc -b

# Lint with Oxlint
bun run lint

# Production build
bun run build
```

### 3. The full test run

`scripts/full-test.py` runs everything CI checks for the web app and the backend
in one go. Run it once before you open a pull request; while you work, the
single commands above are faster.

```sh
python3 scripts/full-test.py                  # picks the container engine that is running
python3 scripts/full-test.py --engine podman  # or name it: docker, podman
```

On Windows the command is usually `python` or `py` instead of `python3`.

It needs Python 3.9 or newer, Git, Bun and a running Docker or Podman (with
`catatonit`, which Podman packages usually bring along for `--init`). Go,
PostgreSQL and FFmpeg are not needed on your machine.

| Part | Where | What has to be true |
| --- | --- | --- |
| `bun-install`, `lint` | your machine | the command succeeds |
| `bun-test` | your machine | every test file ran, no test skipped |
| `frontend-build` | your machine | a new `dist/index.html` was written |
| `gofmt`, `go-vet`, `go-build`, `govulncheck` | container | the command succeeds, no file is unformatted |
| `go-test` | container | with the race detector: every package with tests passed, no unexpected skip |
| `test-installation`, `release-metadata` | container | the checks succeed, no test skipped |

**Only a complete run is green.** Every part has to report success itself. If
one never started, for example because the container does not come up or Go is
too old, the run ends with `NOT RUN: <part>`, `FULL TEST RUN FAILED` and exit
code 1. The same goes for a Go package without a result and for a test that
skips itself: without a database, the integration tests would otherwise skip
and their packages would still say `ok`. Tests that skip by design are listed
with their reason in `ALLOWED_SKIPS`; a new one has to be added there.

The backend runs on a snapshot of your working copy, uncommitted and new files
included, ignored files not. The container uses exactly the Go version from
`backend/go.mod` and the govulncheck version from `ci.yml`, so it follows when
those are raised. PostgreSQL 18 is started next to it with a random password and
no published port, and is removed afterwards, also after Ctrl+C. The frontend
parts work in your checkout: they update `frontend/node_modules` and write
`frontend/dist` anew. Your own databases, music
directories and settings are never touched.

The first run builds the test image and downloads the Go modules. Later runs
reuse the image `localhost/ytmdl-full-test` and the volumes
`ytmdl-full-test-mod` and `ytmdl-full-test-build`; remove them to free the space.

Start only one run at a time and leave the machine alone meanwhile. Several tests
check short time limits and can fail when the processor is busy.

The run does not replace CI: the offline browser check, the release browser flow
and the Apple jobs only run there.

### 4. Measuring response times

YTMDL is built for libraries of up to 250,000 tracks, 30,000 releases and 2,500
artists. At that size a list or a search should take less than 100 ms of server
time. `TestLibraryResponseTimes` builds a synthetic library, sends the requests of
the library pages to the real handlers and prints median, slowest time and answer
size of each as a table:

```sh
cd backend
MUSICDL_LIBRARY_SCALE=1 go test -count=1 -v -run TestLibraryResponseTimes ./internal/api/handlers
```

It needs `MUSICDL_TEST_DATABASE_URL` like the other database tests.
`MUSICDL_LIBRARY_SCALE` is the fraction of the target size. At 1 or above, and
without the race detector, the test fails when a request takes longer than 100 ms,
unless the request is marked as known to be too slow. Without the variable it
builds 10,000 tracks, checks only that every request is answered, and takes a few
seconds.

The library always has the same rows (`dbtest.SeedLibrary`): artists of very
different sizes, guest artists, corrected metadata, placements on further
releases, names with accents, digits, articles and other scripts, and releases
without tracks. Times depend on the machine, so compare only runs on the same one,
and put the table from before and after into the pull request of a change that
touches lists, search or covers. Covers are read from the local disk, uploaded
ones from the database; a network share is slower.

Triggers keep the library index and the list of changes up to date, so they run
with every import. `TestLibraryTriggerCost` in `./internal/database/repository`
imports albums into the same library with and without them and prints the time per
track. Run it the same way when you change a trigger.

## Running Full Stack Locally via Compose

To test the entire stack as a cohesive deployment:

```sh
# In repository root
cp .env.example .env
podman compose up -d --build
# or: docker compose up -d --build
```

Access the web interface at `http://localhost:8080`.
## Release container smoke test

After building the backend and frontend images, run the release smoke test with
Python 3 and Docker (or add `--engine podman`):

```sh
python3 scripts/smoke-release-containers.py \
  --backend ytmdl-backend:release-smoke \
  --frontend ytmdl-frontend:release-smoke \
  --version 1.15.0-rc.2

# The single image (Containerfile.all-in-one, built from the repository root)
docker build -f Containerfile.all-in-one -t ytmdl:release-smoke .
python3 scripts/smoke-release-containers.py --all-in-one ytmdl:release-smoke --version 1.15.0-rc.2
```

The test creates uniquely named networks, disposable PostgreSQL 18,
volumes and containers. Backend and database use an internal network without
internet access; the frontend (or the single image) also joins an ingress network to publish its test
port on host loopback under both Docker and Podman. It checks the web contract
shared by nginx and the backend's own web serving (application shell and client
routes with `no-cache`, immutable and gzip-encoded assets, a missing asset as
404, the security headers on static and API responses, unknown API paths
answered by the API), first-run setup, the default-disabled combined
fallback, exact 25 MiB multipart uploads through both route aliases, oversized
file/request rejection, and cookie content, permissions and authentication after
backend restart and recreation. It uses synthetic cookies, sends no provider
requests, and removes its own containers, volumes and networks when finished.

The release workflow runs this test before publishing. Its manual verify-only
mode also builds both container architectures, compiles the host CLI binaries,
and validates the manifest without publishing artifacts:

```sh
gh workflow run release.yml --repo Der-Felix/ytmdl --ref dev -f verify_only=true
```

## v1 Release Qualification

`scripts/test-installation.py` checks private configuration, refusal of existing
files and the reproducible package whitelist. `scripts/qualify-compose.py` uses
the packaged Compose stack, an isolated synthetic catalogue and a real FLAC tone
to exercise setup, search, acquisition, PostgreSQL backup/restore and recreation.
It runs with Docker and rootless Podman. The browser qualification covers Chromium
setup/search/acquisition/playback and ordinary-user role denial, plus Firefox
login and playback. It does not measure real provider throughput.

A release tag push first pushes the multi-arch images under a run-unique
`candidate-<version>-<run>-<attempt>` tag, never under the version. Against
those candidates, by digest, the workflow scans both image architectures,
records SBOMs and runtime tool versions, exercises ARM64 runtime under QEMU, and
performs a real upgrade from every version in `scripts/upgrade-sources.json` for
both engines and both storage guard modes (`qualify-upgrade.py --stage-target`
pulls the candidates by digest and tags them locally as the target version;
`ytmdlctl` still verifies both digests against the manifest and GHCR). Chromium and Firefox
also qualify explicit offline copies, failed/canceled renewal, byte bounds, real
local playback and offline restart. Only then does it create the draft release,
give the qualified index digests the version tag (`docker buildx imagetools
create`, which keeps the digests the manifest pins), publish the checked draft
and promote the same digests to `latest`, `X.Y` and `X` (each only when the
release is the newest stable one it covers; release candidates move none of
them). The single image `ghcr.io/der-felix/ytmdl` goes through the same path:
candidate push, scans of both architectures, a smoke test of the native build,
of the pushed amd64 manifest and of arm64 under QEMU, promotion and cleanup. It
is not in `release-manifest.json`, which describes the two-image layout
`ytmdlctl` manages. Release assets include
`qualification.json`, full scan reports and SPDX inventories; every asset is
covered by `SHA256SUMS`.

The workflow is split into jobs so that the slow parts run side by side:

```text
version ──┬─ tests ─────────────────────────────────────┐
          └─ images ─┬─ candidate-checks (4 legs) ──────┤
                     └─ upgrade (one leg per source) ───┴─ publish ─ cleanup
```

`images` builds, smoke-tests and qualifies the local builds, pushes the
candidates and writes the release manifest. The candidate checks (scan, ARM64
of both layouts, the pushed amd64 single image) and the upgrade legs
(`qualify-upgrades.yml`, one runner per source version running Docker and then
Podman) start together after it. `publish` is the gate: it runs only when every
job and every leg succeeded, checks that again from the job results, and
requires a result file from each source's leg, for this attempt and this
manifest, before it writes `qualification.json` (which lists the qualified
`managed_upgrade_sources`). Nothing gets a version tag, and no draft release
exists, before `publish`. `cleanup` deletes the candidates of every run that
did not publish and of every rehearsal.

Release preparation adds the previous release to `scripts/upgrade-sources.json`,
the only list of upgrade sources; `release.yml` and `upgrade-qualification.yml`
both read it. A failed release run must be re-run with **Re-run all jobs**: the
failed attempt has already deleted its candidates, so "Re-run failed jobs" is
refused by every job after `images` (they compare the attempt that pushed the
candidates with their own).

Published version tags are immutable: the workflow refuses to start, and refuses
to promote, if `ytmdl-backend:<version>`, `ytmdl-frontend:<version>` or
`ytmdl:<version>` already exists. A run that fails before the promotion step leaves only `candidate-*`
tags (and possibly a draft release), so the version is not used up: delete a
leftover draft, then push the tag again or re-run all jobs of the workflow. A run that fails
after the promotion has published the version tag; that version is then used up
and the fix is released as the next version. A failed run and a
rehearsal delete their own `candidate-*` package versions at the end
(`scripts/delete-candidate-images.sh`). The script deletes an image only if all
its tags are `candidate-*` or `rehearsal-*`, never one that a version tag or
`latest` also names. If that step itself fails, delete the leftovers from the
GHCR package pages under the same rule.

Manual verify-only runs publish no images or releases and report the tag-only
gates as unqualified. A rehearsal runs the whole image path without a release
and without any version tag:

```sh
gh workflow run release.yml --repo Der-Felix/ytmdl --ref <branch> \
  -f verify_only=false -f rehearse=true
```

It pushes `candidate-*` images, qualifies them, upgrades included, and tags them
`rehearsal-<run>-<attempt>`, and deletes those package versions again at the end.
`upgrade-qualification.yml` can re-qualify the candidates of a failed release
run with `-f candidate=candidate-<version>-<run>-<attempt> -f target=<version>`
(only while they still exist: the failed run's cleanup deletes them). Without
`-f sources=...` it qualifies every version in `scripts/upgrade-sources.json`,
with the same parallel legs as the release.
