// node rust/tests/collections_ui.mjs <web build>
// Smart playlist editor and permanent favorites with synthetic data on loopback. Muted, nothing plays.
// COLLECTIONS_SHOTS names a folder for screenshots.
import assert from 'node:assert/strict'
import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'
import { securityHeaders, watchViolations } from '../../scripts/browser/csp.mjs'
import { launch } from './browser.mjs'

const root = path.resolve(process.argv[2] ?? 'rust/web/dist')
const shots = process.env.COLLECTIONS_SHOTS
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png', '.wasm': 'application/wasm', '.webmanifest': 'application/manifest+json' }
const artists = ['Anna Beispiel', 'Berta Probe', 'Café Muster'].map((name, i) => ({ id: 'a' + i, name, track_count: 1200 + i }))
const tracks = [1, 2, 3].map((i) => ({ id: 't' + i, title: 'Testtitel ' + i, artists: ['Anna Beispiel'], artist_id: 'a0', duration_ms: 60_000 }))
let hearts = ['t1', 't2']
let saved = null
const writes = []
const unexpected = []
const overview = () => [
  { id: 'favorites', kind: 'favorites', name: 'Favoriten', description: 'Alle Titel mit deinem Herz', track_count: hearts.length, duration_ms: hearts.length * 60_000, covers: [] },
  ...(saved ? [saved] : []),
  { id: 'b', name: 'Abend', description: '', track_count: 0, duration_ms: 0, updated_at: new Date().toISOString(), covers: [] },
]
const server = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://localhost')
  for (const [name, value] of Object.entries(securityHeaders(url.pathname))) res.setHeader(name, value)
  const json = (data, status = 200) => {
    res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
    res.end(JSON.stringify({ data }))
  }
  if (!url.pathname.startsWith('/api/v1/')) {
    let file = path.resolve(root, '.' + url.pathname)
    if (!file.startsWith(root + path.sep) || !fs.existsSync(file) || !fs.statSync(file).isFile()) file = path.join(root, 'index.html')
    res.writeHead(200, { 'Content-Type': MIME[path.extname(file)] ?? 'application/octet-stream' })
    return res.end(fs.readFileSync(file))
  }
  const route = `${req.method} ${url.pathname.slice('/api/v1'.length)}`
  let body = ''
  req.on('data', (part) => (body += part))
  req.on('end', () => {
    const data = body && JSON.parse(body)
    if (req.method !== 'GET') writes.push({ route, data })
    if (route === 'GET /auth/status') return json({ setup_required: false, authenticated: true, user: { id: 'u', username: 'synthetic', role: 'admin', enabled: true } })
    if (route === 'GET /favorites/ids') return json(hearts)
    if (route === 'GET /favorites') return json(tracks.filter((t) => hearts.includes(t.id)))
    if (/^(PUT|DELETE) \/favorites\//.test(route)) {
      const id = route.split('/').at(-1)
      hearts = hearts.filter((t) => t !== id).concat(req.method === 'PUT' ? id : [])
      return json(null)
    }
    if (route === 'GET /library/genres') return json(['Indie', 'Pop', 'Rock'])
    if (route === 'GET /library/artists') return json(artists.filter((a) => a.name.toLowerCase().includes(url.searchParams.get('q').toLowerCase())))
    if (route === 'GET /playlists') return json(overview())
    if (route === 'POST /playlists') {
      saved = { ...data, id: 'p', track_count: 3, duration_ms: 180_000, updated_at: new Date().toISOString(), covers: [] }
      return json(saved, 201)
    }
    if (route === 'PATCH /playlists/p') return json(Object.assign(saved, data))
    if (route === 'PUT /playlists/p/rules') return json(Object.assign(saved, data))
    if (route === 'GET /playlists/p') {
      // Like the server: a single value moves into the field older clients know.
      const rules = { ...saved.smart_rules }
      if (rules.artist_ids.length === 1) [rules.artist_id, rules.artist_ids] = [rules.artist_ids[0], undefined]
      return json({ ...saved, smart_rules: rules, smart_artists: artists.filter((a) => saved.smart_rules.artist_ids.includes(a.id)), tracks })
    }
    if (/^GET .*\/(cover\/\d+|artwork)$/.test(route)) {
      res.writeHead(200, { 'Content-Type': 'image/svg+xml' })
      return res.end('<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>')
    }
    unexpected.push(route)
    json(null, 404)
  })
})
await new Promise((done) => server.listen(0, '127.0.0.1', done))
const origin = 'http://127.0.0.1:' + server.address().port
const browser = await launch()
try {
  const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, locale: 'de-DE', serviceWorkers: 'block' })
  const csp = await watchViolations(context, 'collections')
  await context.addInitScript(() => {
    window.__plays = 0
    HTMLMediaElement.prototype.play = () => { window.__plays++; return Promise.reject(new DOMException('blocked', 'NotAllowedError')) }
  })
  const page = await context.newPage()
  page.setDefaultTimeout(10_000)
  const errors = []
  page.on('pageerror', (error) => errors.push(error.message))
  const shot = (name) => shots && page.screenshot({ path: path.join(shots, name + '.png') })

  // Favorites lead the overview in both orders, and the navigation still has its shortcut.
  await page.goto(origin + '/playlists')
  const tiles = page.locator('.tile h2')
  await tiles.first().waitFor()
  assert.deepEqual(await tiles.allInnerTexts(), ['Favoriten', 'Abend'])
  await page.getByLabel('Playlists sortieren').selectOption('name')
  assert.deepEqual(await tiles.allInnerTexts(), ['Favoriten', 'Abend'])
  assert.equal(await page.locator('nav a[href="/favorites"]').count(), 1)
  const favorites = page.locator('.tile.favorites')
  assert.equal(await favorites.locator('a').getAttribute('href'), '/favorites')
  await shot('overview')

  // Queueing from the tile fills the player without starting it; a heart set elsewhere updates the count.
  await favorites.getByRole('button', { name: 'Favoriten zur Warteschlange hinzufügen' }).click()
  await page.getByText('2 Titel zur Warteschlange hinzugefügt.').waitFor()
  assert.equal(await page.evaluate(() => window.__plays), 0)
  hearts.push('t3')
  await page.evaluate(() => window.dispatchEvent(new CustomEvent('ytmdl-favorite', { detail: ['t3', true] })))
  await favorites.getByText('3 Titel').waitFor()

  // Combine everything in a new playlist.
  await page.getByRole('button', { name: 'Neue Playlist', exact: true }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Name *').fill('Deutsche Neunziger')
  await dialog.getByLabel('Intelligente Playlist').check()
  const search = dialog.getByLabel('Künstler suchen')
  await search.fill('anna')
  await search.press('Enter')
  assert.equal(writes.length, 0, 'Enter in the artist search must not save')
  await dialog.getByRole('button', { name: /Anna Beispiel.*Hinzufügen/ }).click()
  await search.fill('caf')
  await dialog.getByRole('button', { name: /Café Muster.*Hinzufügen/ }).click()
  // The first choice stays visible although the search no longer finds it.
  await dialog.getByRole('button', { name: 'Anna Beispiel entfernen' }).waitFor()
  for (const genre of ['Pop', 'Indie']) await dialog.getByLabel('Genre hinzufügen').selectOption(genre)
  await dialog.getByRole('button', { name: 'Deutsch', exact: true }).click()
  await dialog.getByLabel('Jahrzehnt').selectOption('1990')
  assert.equal(await dialog.getByLabel('Jahr bis').inputValue(), '1999')
  await dialog.getByLabel('Jahr bis').fill('2004')
  assert.equal(await dialog.getByLabel('Jahrzehnt').inputValue(), 'own')
  await shot('editor')
  await page.setViewportSize({ width: 390, height: 800 })
  assert.ok(await dialog.evaluate((e) => e.scrollWidth <= e.clientWidth), 'the editor must fit a phone')
  await shot('editor-phone')
  await page.setViewportSize({ width: 1280, height: 900 })
  await dialog.getByRole('button', { name: 'Erstellen', exact: true }).click()
  await page.getByRole('heading', { name: 'Deutsche Neunziger' }).waitFor()
  const created = writes.at(-1).data
  assert.equal(created.name, 'Deutsche Neunziger')
  assert.deepEqual(created.smart_rules, {
    genres: ['Pop', 'Indie'], artist_ids: ['a0', 'a2'], languages: ['de'], year_from: 1990, year_to: 2004,
    favorites: false, added_days: 0, sort: 'recent', limit: 100,
  })

  // Names of saved artists come back, and removing one keeps the rest, also as a single value.
  for (const left of [['a2'], []]) {
    await page.getByRole('button', { name: 'Bearbeiten' }).click()
    await dialog.getByRole('button', { name: left.length ? 'Anna Beispiel entfernen' : 'Café Muster entfernen' }).click()
    await dialog.getByRole('button', { name: 'Speichern', exact: true }).click()
    await dialog.waitFor({ state: 'hidden' })
    assert.equal(writes.at(-1).route, 'PUT /playlists/p/rules')
    assert.deepEqual(writes.at(-1).data.smart_rules.artist_ids, left)
    assert.deepEqual(writes.at(-1).data.smart_rules.genres, ['Pop', 'Indie'])
  }

  // The favorites page queues, and a removed heart leaves it at once.
  await page.goto(origin + '/favorites')
  await page.getByRole('button', { name: 'Zur Warteschlange', exact: true }).waitFor()
  await shot('favorites')
  await page.getByRole('button', { name: 'Testtitel 3: Aus Favoriten entfernen' }).click()
  await page.getByRole('button', { name: 'Testtitel 3', exact: true }).waitFor({ state: 'hidden' })
  assert.equal(writes.at(-1).route, 'DELETE /favorites/t3')
  assert.equal(await page.evaluate(() => window.__plays), 0)
  assert.deepEqual(errors, [])
  csp.assertNone()
  if (unexpected.length) console.log('not in fixture:', [...new Set(unexpected)].join(', '))
  console.log('Smart playlist editor and permanent favorites passed')
} finally {
  await browser.close()
  server.close()
}
