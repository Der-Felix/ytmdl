# Subscriptions page in the browser

Checks behaviour and measures `/subscriptions` with 1,000 synthetic subscriptions in headless Chromium. It takes any static web build, so the same run covers the React frontend and a later Rust/WASM port. It uses the Playwright version pinned in `scripts/browser`.

```sh
(cd scripts/browser && bun install --frozen-lockfile && bunx playwright install chromium)
(cd frontend && node_modules/.bin/vite build --outDir /tmp/ytmdl-subscriptions-ui --emptyOutDir)
node rust/tests/subscriptions_ui/run.mjs /tmp/ytmdl-subscriptions-ui --compare=rust/tests/subscriptions_ui/baseline.json
node --test rust/tests/subscriptions_ui/compare.test.mjs
```

A run takes about a minute. `--runs=1` is enough for a behaviour check. `--output=<file>` writes the report, which is how `baseline.json` was made.

The fixture serves the build and the API on a random loopback port under the Content-Security-Policy from `frontend/nginx.conf`. Chromium cannot resolve any other host. A foreign request, an unknown API route, a page error, a policy violation or started media playback fails the run.

## What a port must keep

- Routes and API paths, and artist links to `/artists/…` inside `#main`
- The labels of the filters, the sort order and the selection buttons, and `aria-pressed` on the latter
- The selection toolbar with `N von M`
- Row buttons titled `Pausieren` and `Fortsetzen`
- German collation: `Ä` sorts with `A`, and case does not separate names

Rows do not have to be in the DOM. Lists that render only the visible rows pass unchanged. Visible page controls fail on purpose, because the test would have to learn to use them.

## Comparing

Counts must not exceed the baseline. The fastest run of each timing may reach 1.5 times the baseline's fastest plus 34 ms, because other work on the machine only adds time. Medians are for reading. Timings only compare on the machine and with the load recorded in the report, so record a new baseline elsewhere. A timing ends two animation frames after the expected state, about 33 ms at best. Scrolling moves half a viewport per frame for 60 frames.

## Local WASM run

[wasm.json](wasm.json) records five Chromium runs with the integrated release
build on the same machine and viewport as [baseline.json](baseline.json).
The median list load went from 581.2 ms to 86.4 ms. Initial rendering mounted
21 rows and 849 DOM elements. Pausing all 1,000 subscriptions took one
batch update and two reads, compared with 1,003 requests before.

These timings use the fixture API. They exclude real network delays and
production database load. The separate `tests/web_flow.py` starts the Rust
server on a disposable PostgreSQL cluster and checks the updated rows
directly. It also checks the artist links at four viewport widths,
navigation, account paging, virtualized tracks, favorites, playlist creation,
CSP and loading the cached shell offline. Set `WEB_SERVER_PROFILE=release`
after running `./build-local.sh` to test the optimized server.
