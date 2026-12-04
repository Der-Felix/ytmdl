# Users & Security

YTMDL is designed for multi-user self-hosting environments with strict authentication and role-based access control.

## Authentication & Passwords

- **Argon2id Hashing:** User passwords are encrypted using modern Argon2id password derivation parameters.
- **Session Tokens:** Cryptographically random session tokens stored server-side in PostgreSQL with expiration tracking.
- **CSRF Protection:** Mutating state endpoints require valid CSRF tokens with double-submit cookie validation. Before sign-in the token is random and issued only by `GET /api/v1/auth/status`. From sign-in on it is HMAC-SHA256 keyed with the session token, so every response of a session carries the same value and a page that cannot read the HttpOnly session cookie cannot compute it. Sign-in replaces the pre-login cookie with that token.
- **Rate Limiting:** In-memory sliding-window limiters count failed sign-ins per address and per address and user name, and device sign-ins and first-administrator setup attempts per address. Setup is refused before any password is hashed once an account exists. Behind your own reverse proxy, name it in `NGINX_TRUSTED_PROXIES` (single image: `MUSICDL_TRUSTED_PROXIES`), or every browser counts as one address.

## Role-Based Access Control (RBAC)

- **Administrator:** Full management access, including user creation, global settings, storage mount controls, audit repairs, update checks, and artist subscriptions (subscribe, change, remove, check now, import).
- **User:** Personal library browsing, search, track streaming, and individual download requests. A user can read and export the subscription list but not change it; the server answers such a request with `403 FORBIDDEN`.

## Security Vulnerability Reporting

If you discover a security vulnerability in YTMDL, please report it responsibly via **GitHub Private Vulnerability Reporting** on the official GitHub repository.

Reports are acknowledged within 48 hours. Please do not submit sensitive security vulnerabilities via public GitHub issues.
