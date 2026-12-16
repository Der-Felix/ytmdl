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

## Security Vulnerability Reporting

If you discover a security vulnerability in YTMDL, please report it responsibly via **GitHub Private Vulnerability Reporting** on the official GitHub repository.

Reports are acknowledged within 48 hours. Please do not submit sensitive security vulnerabilities via public GitHub issues.
