# Server terminology

- **Entry** — the Rust HTTP listener and dispatcher.
- **Upstream** — the fixed loopback Go server used by Proxy.
- **Public probe** — the anonymous essential health request matched by public_probe.
- **Subscription** — a shared artist watch, independent of user accounts.
- **Job** — a persistent unit of work scheduled and run by Go during the transition.
