# Device-code sign-in

An Apple TV can request a short code instead of accepting an account password
through the remote. An already signed-in browser, iPhone, iPad or Mac inspects
the code and explicitly approves the displayed device. On the web, use
**Profile & Security → Apple TV & Devices**. Scanning a QR link never grants
access automatically.

## Confirming on the web

Anyone can send a link to `/profile?device_code=…`, so a code from a link is not
trusted on its own. The page removes the code from the address bar as soon as
it opens (after sign-in, if you were signed out: the login keeps the address and
then shows the profile), shows only the first half and asks for the **last four
characters** from the device's screen. The page compares them locally; a
mismatch shows an error and sends nothing. A malformed code in the link is
dropped with a short hint, and the code can be typed by hand.

Only after a match does the page ask the server. It then shows the device name
(chosen by the device itself, so it proves nothing), when the sign-in was
requested, the address it came from and how long the code is still valid,
together with the notice "Nur bestätigen, wenn du die Anmeldung gerade selbst an
deinem Gerät gestartet hast." Two separate buttons follow: confirm and
**Ablehnen**. Loading the page, a pre-filled value or a single Enter key never
confirms anything. Typing the whole code by hand still works and leads to the
same two buttons.

Deny a sign-in you did not start. It is removed at once, and the device gets
the same answer as for an expired code: the sign-in has ended.

The device receives an independent, ordinary account session. An administrator
approving a device grants administrator permissions too. Revoke the device
through **Profile → Sessions**; the approving browser session remains separate.
Use HTTPS for normal operation.

## API contract

All routes use the usual `/api/v1` prefix and JSON response envelopes. Every
POST requires the existing CSRF cookie/header contract, including the unauthenticated
start and poll. First fetch `/auth/status` to establish the CSRF cookie.

| POST route | Request | Access and result |
| --- | --- | --- |
| `/auth/device` | `device_name` (1–64 bytes) | Public; 201 with `device_code`, `user_code`, `expires_in: 300`, `interval: 5` |
| `/auth/device/preview` | `user_code` | Signed-in account; `device_name`, `expires_at`, `requested_at` and `source_address`, without approval |
| `/auth/device/confirm` | `user_code` | Signed-in account; 204 after explicit approval |
| `/auth/device/deny` | `user_code` | Signed-in account; 204, the pending sign-in is removed |
| `/auth/device/poll` | `device_code` | Public; `authorization_pending`, `slow_down` or `authorized` |

After `authorized`, the response sets the existing HttpOnly session cookie and
fresh CSRF cookie. Fetch `/auth/status` to restore the account; the JSON body
contains no session token. Only the opaque device secret can exchange a grant;
the short code cannot do so. Poll at the advertised interval, increasing it by
five seconds after `slow_down`. Invalid, expired, denied and consumed codes
require a new request; all of them get the same answer (400 `INVALID_REQUEST`).

## Bounds and persistence

Codes expire after five minutes. Pending codes and opaque secrets are held only
as hashes in bounded process memory. Grant consumption is atomic and single use.

| Limit | Value |
| --- | --- |
| Pending sign-ins in total | 128 |
| Pending sign-ins per source (address or IPv6 /64) | 5 |
| Pending sign-ins per IPv6 /48 | 16 |
| Starts per source | 10 per 5 minutes |
| Previews per account | 10 per 5 minutes |
| Confirmations per account | 10 per 5 minutes |
| Denials per account | 10 per 5 minutes |

A source is the client address the server resolves with the trusted-proxy
setting, never the raw peer of a proxy. IPv6 addresses count per /64, an
IPv4-mapped IPv6 address as its IPv4 address. A connection with a delegated
/56 or /48 holds many /64s, so the /48 has its own cap. Pending sign-ins per
source and per /48 are counted from the pending sign-ins themselves, so they cannot be reset by
flooding the bounded attempt records. Pending sign-ins are never dropped to
make room: when the pool, the source's or the /48's share is full, a start gets
429 `RATE_LIMITED` with a `Retry-After` header in seconds until the first of them
expires. These caps keep one address or network from filling the pool; an
attacker with many unrelated addresses can still fill it and make new sign-ins
wait for up to five minutes. Every other 429 of these routes carries `Retry-After` as well. A
confirmed and collected, denied or expired sign-in frees its slot at once.

Behind a reverse proxy, `MUSICDL_TRUSTED_PROXIES` (two-image layout:
`NGINX_TRUSTED_PROXIES`) must name that proxy. Otherwise every client has the
proxy's address, all of them share one source, and five pending sign-ins block
everyone for up to five minutes. The approving
session and enabled account are checked again before issuing a device session.
Revoking the approving session before exchange invalidates the pending grant.

A backend restart invalidates pending codes. Established sessions use the normal
database persistence and revocation rules. This implementation requires one
backend process; multiple replicas would need shared grant storage or sticky
routing. No database migration is required.

Older backends without these routes cannot complete device-code login. Deploy
the backend and web confirmation UI together before offering it to TV clients.
