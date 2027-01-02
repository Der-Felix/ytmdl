# Rust web client

The browser application uses Rust, Yew and WebAssembly. A small ES module
loads the generated wasm-bindgen bindings and registers the shared public
service worker. The build reuses public icons, the manifest and the service
worker from the original frontend. It does not import the React application.

## Development

From this directory, install the matching compiler target and bindings once.

```sh
rustup target add --toolchain stable wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.132 --locked
./build.sh debug
```

Use `./build.sh` for an optimized build. Serve the resulting `dist` directory
through the [Rust server](../README.md) with `YTMDL_RUST_WEB_ROOT`.
The HTML entry point and offline manifest point to a content-addressed asset
directory. Older asset directories can be retained for already open tabs.
Deploy only a clean release build. Do not copy development bundles.

## Checks

Install the browser harness in the repository root with
`(cd scripts/browser && bun install --frozen-lockfile && bunx playwright install chromium firefox webkit)`.
From the Rust directory run `tests/web.sh`. This checks formatting, Clippy,
unit tests, the optimized WASM build, a fresh local server with a temporary
PostgreSQL database, and the [1,000-subscription benchmark](../tests/subscriptions_ui/README.md).
The Chromium run also checks 40 pages and views on a disposable library of
20,000 tracks, 5,000 favorites and 1,000 subscriptions. It opens each URL
directly, then navigates through all views three times in a single tab.
It checks request counts, layout shifts, main-thread blocking and retained
DOM nodes and listeners. Request counts cover calls through `fetch`, excluding
ordinary image loads. Use the same machine and browser when comparing timings.

To repeat just this check after building the debug server and release web app,
run the following from the Rust directory with PostgreSQL 18 tools on PATH.
The optional output path receives per-page results and memory samples.

```sh
WEB_TEST_SCOPE=pages WEB_PAGES_OUTPUT=/tmp/ytmdl-pages.json python3 tests/web_flow.py
```

The list loads subscriptions in pages of 500 and keeps the visible rows
plus an overscan margin mounted. Sorting, selection and filtering operate
on the loaded records. Batch pause and resume use one transactional patch,
then reload the pages. A focused row can lose focus when scrolled far out
of view. Playlist details, favorites and the player queue also render
a window of rows. The long-list check uses 20,000 tracks and 4,000 queue
entries in each muted browser profile.

The offline shell contains public files only. Saving music to IndexedDB
requires explicit consent and is limited to 200 tracks and 512 MiB per list.
Copies remain on that browser profile after logout. Leaving the offline
view stops its player. The browser may evict storage. Tests use synthetic
fixtures with Chromium, Firefox and WebKit. Each audio test decodes its
generated files to verify silence first. It checks playback and output gain,
including offline startup after the server connection is cut. WebKit under
Playwright does not verify installed Safari, iOS or real audio hardware.
Use `WEB_BROWSERS=firefox` to narrow the browser flows during development.
The subscription timing benchmark always uses Chromium.
