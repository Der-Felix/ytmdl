# Getting Started with YTMDL

**YTMDL** is a self-hosted music management platform that combines automated music downloading, discography tracking, library organization, and an in-browser web player.

## How It Fits Together

YTMDL 2 runs as one server next to PostgreSQL. The Rust server contains the API,
the download workers and the web player, which runs in the browser as WebAssembly.

```text
Browser ──> server :18080 ──> PostgreSQL 18
               │
               ├── /staging (scratch)
               ├── /music   (library)
               └── /data    (setup token and server state)
```

![YTMDL home page](/screenshots/listen.png)

## Upgrade from 2.0.0

Stop YTMDL and back up PostgreSQL, the configuration and the persistent volumes.
Verify and load the 2.0.1 image as shown below. Keep the existing Compose project,
volumes and password. Change only `YTMDL_V2_IMAGE` in your saved configuration to
`ytmdl-rust:2.0.1-amd64` or `ytmdl-rust:2.0.1-arm64` and run the Compose command
below with that file. Skip the fresh install steps that generate a new password.
The supplied Compose file enables `YTMDL_RUST_MIGRATE=1`. For custom deployments,
enable it on the server for this upgrade. Schema 30 builds two indexes, so a large
download history can extend startup. Verify the database health and queue before
resuming normal use.

## Install YTMDL 2.0.1

The standalone server and host CLI use Rust. The redesigned web player runs in WebAssembly. Use a fresh directory and Docker Compose. Download `SHA256SUMS`, `local-compose.tar.gz` and the Linux image matching your Docker architecture from the [official release](https://github.com/Der-Felix/ytmdl/releases/tag/v2.0.1). On Apple Silicon choose arm64. Verify both archives before extracting them.

```sh
set -e
arch=arm64 # use amd64 on x86-64
image="ytmdl-rust-2.0.1-linux-$arch.tar.gz"
for file in local-compose.tar.gz "$image"; do
  awk -v file="$file" '$2 == file { print }' SHA256SUMS | shasum -a 256 -c -
done
docker load --input "$image"
tar -xzf local-compose.tar.gz
umask 077
config=$(mktemp "$HOME/.ytmdl-v2.XXXXXXXX")
printf 'YTMDL_V2_DB_PASSWORD=%s\nYTMDL_V2_IMAGE=ytmdl-rust:2.0.1-%s\n' "$(openssl rand -hex 32)" "$arch" > "$config"
printf 'Save this configuration path for restarts: %s\n' "$config"
docker compose --env-file "$config" -f compose.rust.yaml up --no-build -d
```

Open <http://127.0.0.1:18080/> and transfer the private setup token from `/data/setup-token` inside the server container to the setup form. See the [Compose guide](https://github.com/Der-Felix/ytmdl/blob/main/rust/docker/README.md) for a clipboard example. Keep the environment file private and reuse it for restarts. To build from source see [Rust setup](https://github.com/Der-Felix/ytmdl/blob/main/rust/README.md).

::: warning Moving from v1
Version 2 needs an offline import into a new database and a separate copy of the
media. Keep the old installation and verify the copy before switching. The v1
installer, updater and split containers are incompatible with v2.
:::

## Version 1 Reference

The rest of this page describes the previous Go and React distribution.

### v1 Architecture

YTMDL 1 operates as a three-tier service stack orchestrated via Docker or Podman:

```text
┌─────────────────┐       ┌────────────────────────┐       ┌─────────────────┐
│ ytmdl-frontend  │ ────> │     ytmdl-backend      │ ────> │    ytmdl-db     │
│  (Nginx, SPA)   │ :8080 │ (Go API, Workers, Job) │       │ (PostgreSQL 18) │
└─────────────────┘       └────────────────────────┘       └─────────────────┘
                                       │
                    ┌──────────────────┴──────────────────┐
                    ▼                                     ▼
         /data/staging (scratch)               /music (library store)
```

1. **Frontend (SPA):** Modern React application served by Nginx, providing full responsive control for desktop and mobile browsers.
2. **Backend (Go API & Queue):** Concurrency-controlled workers managing metadata searches, `yt-dlp` extraction processes, tag embedding, lyrics resolution, and storage operations.
3. **Database (PostgreSQL 18):** Relational schema tracking users, artist discographies, albums, tracks, job queue tasks, and audit logs.

### Install the v1 Package

Download the versioned installation archive and checksums from the
[v1.15.0 release](https://github.com/Der-Felix/ytmdl/releases/tag/v1.15.0).
Use a fresh directory with Python 3 and Docker Compose v2 or newer, or rootless
Podman with Docker Compose v2 or newer as its provider:

```sh
curl -fLO https://github.com/Der-Felix/ytmdl/releases/download/v1.15.0/ytmdl-1.15.0.tar.gz
curl -fLO https://github.com/Der-Felix/ytmdl/releases/download/v1.15.0/SHA256SUMS
sha256sum --ignore-missing -c SHA256SUMS
# macOS: shasum -a 256 --ignore-missing -c SHA256SUMS
tar -xzf ytmdl-1.15.0.tar.gz
cd ytmdl-1.15.0
python3 scripts/install.py --engine docker
# Or: python3 scripts/install.py --engine podman
```

The installer creates random database credentials, a private `.env`, new writable
`data` and `music` directories, and the storage identity marker. It refuses
existing configuration or data. Use `--prepare-only` to inspect or adjust the
configuration before startup. The package includes `INSTALL.md` and the correct
Compose files for each engine. Existing installations use the [upgrade guide](/updates),
not the fresh installer.

### Create the v1 Administrator

Wait for all three containers to become healthy, then open `http://localhost:8080`
and create the first administrator. The setup page asks for a **setup token**: while
no account exists, the backend writes a new one to its log at every start, so only
someone with access to the server can create the first account. Show it with

```sh
ytmdlctl --project-dir /path/to/ytmdl setup-token
```

or read the line with `setup_token` in the backend log
(`docker compose -f compose.ghcr.yaml logs backend`; with Podman add
`-f compose.ghcr.podman.yaml`). A restart before setup creates a new token; once
the administrator exists, no token is issued any more. Configure HTTPS at your reverse proxy before
exposing the installation publicly. Provider access requires outbound connectivity;
see [proxy configuration](/configuration) if your network uses a proxy.

## Next Steps

- Review [Installation & Deployment](/deployment) for production host storage setups.
- Learn about [Storage Identity Guard & Mounts](/storage/) for SMB and NFS.
- Learn about [Updates & Maintenance with ytmdlctl](/updates).
- Explore the [Core Features](/features/providers) of YTMDL.
