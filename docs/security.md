# Users & Security

YTMDL is designed for multi-user self-hosting environments with strict authentication and role-based access control.

## Authentication & Passwords

- **Argon2id Hashing:** User passwords are encrypted using modern Argon2id password derivation parameters.
- **Session Tokens:** Cryptographically random session tokens stored server-side in PostgreSQL with expiration tracking.
- **CSRF Protection:** Mutating state endpoints require valid CSRF tokens with double-submit cookie validation. Before sign-in the token is random and issued only by `GET /api/v1/auth/status`. From sign-in on it is HMAC-SHA256 keyed with the session token, so every response of a session carries the same value and a page that cannot read the HttpOnly session cookie cannot compute it. Sign-in replaces the pre-login cookie with that token.
- **Rate Limiting:** In-memory sliding-window limiters count failed sign-ins per address and per address and user name, and device sign-ins and first-administrator setup attempts per address. Setup is refused before any password is hashed once an account exists. Behind your own reverse proxy, name it in `NGINX_TRUSTED_PROXIES` (single image: `MUSICDL_TRUSTED_PROXIES`), or every browser counts as one address.
- **Setup token:** Until the first administrator exists, `POST /api/v1/auth/setup` needs a setup token that the server writes to its log at every start (whatever log level is set, in both log formats). So only someone who can read the server log can create the first account, not whoever reaches the instance first. The token carries 160 random bits; the server keeps only its SHA-256 hash in memory and compares in constant time. It is never returned by an API and never logged when submitted. A wrong or missing token is refused before any password is hashed and counts towards the per-address setup limit. After a successful setup the token is gone, and instances that already have an account issue none. `ytmdlctl setup-token` prints the token of the current start; see [Getting started](/getting-started).
- **Device sign-in:** At most five device sign-ins may be pending per address or IPv6 /64, 16 per IPv6 /48 and 128 in total, each for five minutes. Pending sign-ins are never dropped to make room; a refused start gets 429 with `Retry-After`. An attacker with many unrelated addresses can still fill the pool and make new sign-ins wait for up to five minutes. Without the trusted-proxy setting above, all clients behind a reverse proxy share one source and therefore these five slots. A code from a QR link is never enough to approve: the web page shows only its first half, asks for the last four characters from the device, then shows device name, request time, source address and remaining validity, and offers confirm and deny as separate actions. See [Device-code sign-in](features/device-sign-in.md).

## Role-Based Access Control (RBAC)

- **Administrator:** Full management access, including user creation, global settings, storage mount controls, audit repairs, update checks, artist subscriptions (subscribe, change, remove, check now, import) and the whole download queue: every job, global pause, history cleanup, retrying blocked failures and the provider probe. Administrators see who created a job and are not bound by the limit of waiting jobs.
- **User:** Personal library browsing, search, track streaming, and individual download requests. A user can read and export the subscription list but not change it; the server answers such a request with `403 FORBIDDEN`. A user sees every download job, read-only, but may pause, resume, reprioritise, retry and cancel only the jobs they created. Jobs of other users and jobs without an owner (subscriptions, the copies backfill, jobs queued before the update to schema 26) answer a change with `403 FORBIDDEN`. Which account created a job is not shown to users. A user may have at most `max_waiting_jobs_per_user` waiting jobs (default 50); see [Downloads](/features/downloads#who-may-change-a-job).

The job check reads the job's creator and the account's current role from the database in one statement for every change, so a role change takes effect with the next request. A job's creator is set by the server from the session when the job is queued and never changes; deleting an account leaves its jobs without an owner.

## Security Headers

Both layouts send the same headers: nginx in the frontend image, the backend
itself in the single image. Every response carries exactly one of each.

- **Content-Security-Policy:** The web application may load scripts, styles,
  fonts, its service worker and its manifest only from its own address, and
  talk only to it (`connect-src 'self'`). There is no inline or evaluated
  script. Images may also come from `blob:` (offline covers) and any `https:`
  address (covers of search results), audio from `blob:` (offline playback).
  The only inline styles allowed are the three fixed style rules of the
  queue's drag and drop, by their SHA-256 hashes. Plugins (`object-src
  'none'`), foreign form targets and foreign frames around the application
  (`frame-ancestors 'self'`) are refused. API answers get
  `default-src 'none'; img-src 'self'; media-src 'self'; frame-ancestors
  'self'`: nothing runs, and a stream or cover opened directly in a tab still
  plays or shows. The policy is enforced; a
  browser extension that injects scripts or styles into the page may be
  blocked by it, and the browser console names what it blocked. There is no
  `upgrade-insecure-requests`, so installations reached over plain HTTP in the
  LAN keep working.
- **X-Frame-Options** `SAMEORIGIN` and **X-Content-Type-Options** `nosniff`.
- **Strict-Transport-Security (HSTS):** off unless you turn it on, see below.

### HSTS

HSTS tells a browser to reach this host name only over HTTPS for the next
`max-age` seconds. Set it with `NGINX_HSTS_MAX_AGE` in `.env` for the two-image
layout, or `MUSICDL_HSTS_MAX_AGE` for the single image. `0`, the default, sends
no header. The header has no `includeSubDomains` and no `preload`, and it is
sent only on requests that really arrived over HTTPS: directly over TLS, or
with `X-Forwarded-Proto: https` from a proxy named in `NGINX_TRUSTED_PROXIES`
(single image: `MUSICDL_TRUSTED_PROXIES`). `MUSICDL_COOKIE_SECURE` does not
count. Values above two years (63072000) or below 0 stop the container at
start.

> [!WARNING]
> Once a browser has seen the header, it refuses plain HTTP for this host name
> and lets nobody click through a certificate warning until `max-age` has run
> out. An expired certificate or a switch back to HTTP locks every such browser
> out for that long.

- **Start small.** Begin with `300` (five minutes). Raise it to a year
  (`31536000`) once HTTPS works permanently, the certificate renews itself
  and every client reaches the application under that name.
- **Withdraw it** by sending a very small value, for example `1`, for at least
  as long as the old `max-age` so returning browsers forget it; only then set
  `0`, which sends nothing. Setting `0` at once leaves the old value in place in
  every browser that saw it.
- **Set it in one place.** If your reverse proxy already sends
  `Strict-Transport-Security`, leave ytmdl at `0`; two headers with different
  values make the browser pick one.

## Health Endpoint

`GET /api/v1/health` answers anyone, signed in or not, because container
health checks and monitors need it. Without a session it tells only the
overall `status` and whether the database answers
(`{"status":"ok","checks":{"database":{"ok":true}}}`); version, uptime, the
other checks with their texts and the server's features need a session. The
status code is the same either way. The answer is never cached
(`Cache-Control: no-store`). A request that presents a session cookie which is
no longer valid (expired, signed out) gets `401 UNAUTHENTICATED`, like every
protected route; while the database is down the session cannot be checked,
and the answer is the stranger's with 503.

One temporary exception, in the two-image layout only (`ytmdlctl` does not
manage the single image, which never makes it): `ytmdlctl` 1.14 and older
check an update and a rollback by the version in this answer, without signing
in. So that they can still update to this release and roll back from it, a
signed-out request with their User-Agent (`ytmdlctl/<word>`) also gets
`version`, and nothing else, when the client address is loopback, private
(RFC 1918, `fc00::/7`) or link-local. The address is the one the per-address
sign-in limits use: taken from `X-Forwarded-For` only when a trusted proxy
sent it. The User-Agent can be set by anyone, so anyone in your private
network can read the version this way. If a reverse proxy in front of the
frontend is not listed in `NGINX_TRUSTED_PROXIES`, every request arrives with
the proxy's (private) address, so every visitor counts as local and can read
the version too; naming the proxy there hides it from the internet again. The
exception will be removed in a later release. Newer `ytmdlctl` reads the
version from the backend container instead.

## Containers and Supply Chain

- **Hardened containers:** The shipped Compose files run every container with a read-only root file system, `no-new-privileges` and all capabilities dropped. The backend runs as UID 10001 without any capability; nginx and the PostgreSQL entrypoint keep only the few they need to switch to their own users. Existing installations adopt this by hand; see [Deployment](/deployment#container-hartung).
- **Dependencies:** `govulncheck` fails CI on known vulnerabilities in code the backend calls and runs weekly on its own; Dependabot proposes updates once a week. See [Development](/development#dependencies-dependabot-and-govulncheck).
- **CI tokens:** Workflow tokens are read-only by default; only the release jobs that push images or create the release, and the Pages deploy job, get write access.

## Security Vulnerability Reporting

If you discover a security vulnerability in YTMDL, please report it responsibly via **GitHub Private Vulnerability Reporting** on the official GitHub repository.

Reports are acknowledged within 48 hours. Please do not submit sensitive security vulnerabilities via public GitHub issues.
