// Loopback-only stand-in for the server: one static web build plus synthetic subscriptions.
import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'
import { securityHeaders } from '../../../scripts/browser/csp.mjs'

export const COUNT = 1000
const HOUR = 3600_000
const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript',
  '.css': 'text/css',
  '.json': 'application/json',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.wasm': 'application/wasm',
  '.woff2': 'font/woff2',
  '.webmanifest': 'application/manifest+json',
}

// Umlauts, lower case and repeated names: a port that compares bytes sorts these differently.
function artistName(i) {
  if (i % 100 === 0) return `Ärzte-Test ${String(i).padStart(4, '0')}`
  if (i % 100 === 1) return `zeta-Test ${String(i).padStart(4, '0')}`
  if (i % 250 === 249) return 'Gleicher Name'
  return `Testkünstler ${String(i).padStart(4, '0')}`
}

export function createSubscriptions() {
  const now = Date.now()
  const at = (offset) => new Date(now + offset).toISOString()
  const list = Array.from({ length: COUNT }, (_, i) => ({
    id: `sub-${i}`,
    provider: ['deezer', 'spotify', 'youtube'][i % 3],
    artist_source_id: `synthetic-${i}`,
    artist_name: artistName(i),
    artist_image_url: i % 10 ? `/fixture-cover.svg?artist=${i}` : undefined,
    enabled: i % 5 !== 0,
    auto_download: i % 2 === 0,
    release_filter: { albums: true, singles: true, eps: true, live: i % 2 === 0, compilations: false, remixes: false },
    include_appearances: null,
    effective_include_appearances: true,
    download_priority: 'low',
    last_sync_at: i % 4 ? at(-((i % 48) + 1) * HOUR) : undefined,
    next_sync_at: at(((i % 24) + 1) * HOUR),
    last_sync_status: ['pending', 'success', 'partial', 'failed'][i % 4],
    last_error: i % 4 === 3 ? 'Synthetischer Fehler' : undefined,
    created_at: at(-i * HOUR),
    updated_at: at(-HOUR),
    syncing: false,
  }))
  // The server's order: artist_name, provider, id.
  const key = (s) => [s.artist_name, s.provider, s.id].join('\0')
  return list.sort((a, b) => (key(a) < key(b) ? -1 : 1))
}

/** Serves `root` and the API. `state` is replaced by reset() between runs. */
export async function startFixture(root) {
  const state = {}
  const reset = (role = 'admin') =>
    Object.assign(state, {
      role,
      subscriptions: createSubscriptions(),
      requests: [],
      unexpected: [],
      activeLists: 0,
      maxActiveLists: 0,
    })
  reset()

  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://localhost')
    const { pathname } = url
    for (const [name, value] of Object.entries(securityHeaders(pathname))) res.setHeader(name, value)

    const json = (data, meta) => {
      res.writeHead(200, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
      res.end(JSON.stringify({ data, meta }))
    }

    if (pathname.startsWith('/api/')) {
      const route = `${req.method} ${pathname.slice('/api/v1'.length)}`
      state.requests.push({ route, query: url.search })
      const user = { id: 'synthetic-user', username: 'synthetic', display_name: 'Synthetic', role: state.role, enabled: true }
      if (route === 'GET /auth/status') return json({ setup_required: false, authenticated: true, user })
      if (route === 'GET /auth/me') return json(user)
      if (route === 'GET /favorites/ids') return json([])
      if (route === 'GET /jobs/summary') {
        return json({ active_jobs: 0, queued_jobs: 0, failed_jobs: 0, active_items: 0, remaining_items: 0, storage_healthy: true, current: [], next: [] })
      }
      if (route === 'GET /events') {
        res.writeHead(200, { 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-store' })
        return res.write('retry: 3000\n\n')
      }
      if (route === 'GET /subscriptions') {
        state.activeLists++
        state.maxActiveLists = Math.max(state.maxActiveLists, state.activeLists)
        res.on('close', () => state.activeLists--)
        const limit = Math.min(Number(url.searchParams.get('limit') ?? 100), 500)
        const offset = Number(url.searchParams.get('offset') ?? 0)
        const items = state.subscriptions.slice(offset, offset + limit)
        const meta = { count: items.length, limit, offset }
        if (['true','1'].includes(url.searchParams.get('include_total'))) meta.total = state.subscriptions.length
        return json(items, meta)
      }
      if (route === 'PATCH /subscriptions/batch' && state.role === 'admin') {
        let body = ''
        req.on('data', chunk => (body += chunk))
        req.on('end', () => {
          const { ids, patch } = JSON.parse(body)
          const selected = new Set(ids)
          const rows = state.subscriptions.filter(s => selected.has(s.id))
          if (!rows.length || rows.length !== selected.size || typeof patch.enabled !== 'boolean') {
            state.unexpected.push(route)
            res.writeHead(400)
            return res.end()
          }
          for (const row of rows) row.enabled = patch.enabled
          json({ updated: rows.length })
        })
        return
      }
      const patched = /^PATCH \/subscriptions\/([^/]+)$/.exec(route)
      const item = patched && state.subscriptions.find((s) => s.id === patched[1])
      if (item) {
        let body = ''
        req.on('data', (chunk) => (body += chunk))
        req.on('end', () => json(Object.assign(item, JSON.parse(body))))
        return
      }
      state.unexpected.push(route)
      res.writeHead(404, { 'Content-Type': 'application/json' })
      return res.end('{"error":{"code":"NOT_FOUND","message":"Not in fixture"}}')
    }

    if (pathname === '/fixture-cover.svg') {
      state.requests.push({ route: 'cover', query: url.search })
      res.writeHead(200, { 'Content-Type': MIME['.svg'] })
      return res.end('<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#b43b65"/></svg>')
    }

    let file = path.resolve(root, '.' + decodeURIComponent(pathname))
    if (!file.startsWith(root + path.sep) || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
      if (path.extname(pathname)) {
        res.writeHead(404)
        return res.end()
      }
      file = path.join(root, 'index.html')
    }
    res.writeHead(200, { 'Content-Type': MIME[path.extname(file)] ?? 'application/octet-stream' })
    fs.createReadStream(file).pipe(res)
  })
  await new Promise((resolve, reject) => server.once('error', reject).listen(0, '127.0.0.1', resolve))
  return {
    origin: `http://127.0.0.1:${server.address().port}`,
    state,
    reset,
    close: () => {
      server.closeAllConnections()
      return new Promise((resolve) => server.close(resolve))
    },
  }
}
