# Security Policy

## Supported Versions

Security fixes are made for the latest release line only and ship as a new
patch release of it. Update to the newest release before you report a problem;
the [update guide](docs/updates.md) describes how.

| Version | Supported          |
| ------- | ------------------ |
| 1.12.x  | :white_check_mark: |
| < 1.12  | :x:                |

This covers the server (backend, web app and the published container images),
`ytmdlctl`, the YouTube cookie export extension in `tools/youtube-cookie-export`
and the Apple app in `apple/`. For the Apple app, the latest build counts.

## Reporting a Vulnerability

If you discover a security vulnerability in YTMDL, please report it privately and responsibly. **Do not open a public GitHub issue for vulnerabilities involving authentication bypass, remote code execution, secret leakage, or sensitive data exposure.**

### Reporting Method

Please use **GitHub Private Vulnerability Reporting** via the **Security** tab -> **Report a vulnerability** on the official GitHub repository.

This ensures that the report is visible only to project maintainers and allows for a coordinated disclosure process with an advisory and patch release prior to public announcement.

### What to Include

Please provide:
- A description of the vulnerability and its potential impact.
- Step-by-step reproduction instructions or a minimal proof-of-concept.
- Affected component(s) (Backend, Frontend, Auth, Streaming, `ytmdlctl`, Apple app, cookie export extension, etc.) and the version (shown in **Settings → System & Updates** and by `GET /api/v1/health`).
- Whether the instance runs the two-image layout or the single image, and whether it sits behind your own reverse proxy.

### Response Timeline

Reports will be acknowledged within 48 hours, with updates provided as the issue is investigated and remediated. A confirmed vulnerability is fixed in a patch release; its changelog entry is listed under **Security**.

## Hardening

How authentication, sessions, CSRF protection, rate limits and roles work is
described in [Users & Security](docs/security.md); running YTMDL behind your own
reverse proxy is covered in [Deployment](docs/deployment.md).
