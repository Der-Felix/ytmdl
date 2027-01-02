// node rust/tests/long_lists/run.mjs <web build> [playlist|favorites|queue]
// Playlist, favorites and queue with synthetic titles: few rows in the page, nothing lost.
// Loopback only, muted, and the run fails if anything tries to play.
import assert from 'node:assert/strict'
import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'
import { securityHeaders, watchViolations } from '../../../scripts/browser/csp.mjs'
import { engine, launch } from '../browser.mjs'

const root = path.resolve(process.argv[2] ?? 'rust/web/dist')
assert(fs.existsSync(path.join(root, 'index.html')), `no index.html in ${root}`)
const COUNT = 20_000
const QUEUE = 4_000
const CURRENT = 1_500
const MOST_ROWS = 60
// Safari's Tab skips buttons and links unless Option is held.
const TAB = engine === 'webkit' ? 'Alt+Tab' : 'Tab'
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png', '.wasm': 'application/wasm', '.webmanifest': 'application/manifest+json' }

const pad = (i) => String(i).padStart(6, '0')
const track = (i) => ({
  id: `t${i}`, title: `Testtitel ${pad(i)}`, artists: [`Künstler ${i % 300}`], artist_id: `a${i % 300}`, album: `Album ${i % 900}`,
  release_id: `r${i % 900}`, duration_ms: 180_000 + i, track_number: (i % 12) + 1, codec: 'opus', lyrics_state: 'none',
})
const server = {}
const reset = () => Object.assign(server, { tracks: Array.from({ length: COUNT }, (_, i) => track(i)), writes: [], unexpected: [], refuse: false })
reset()
const web = http.createServer((req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost')
  for (const [name, value] of Object.entries(securityHeaders(pathname))) res.setHeader(name, value)
  const json = (data, status = 200) => {
    res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
    res.end(JSON.stringify(data))
  }
  if (pathname.startsWith('/api/v1/')) {
    const route = `${req.method} ${pathname.slice('/api/v1'.length)}`
    const user = { id: 'u', username: 'synthetic', role: 'admin', enabled: true }
    if (route === 'GET /auth/status') return json({ data: { setup_required: false, authenticated: true, user } })
    if (route === 'GET /favorites/ids') return json({ data: server.tracks.map((t) => t.id) })
    if (route === 'GET /favorites') return json({ data: server.tracks })
    if (route === 'GET /playlists/p') return json({ data: { id: 'p', name: 'Lang', description: '', smart_rules: null, track_count: server.tracks.length, tracks: server.tracks } })
    if (/^GET .*\/(cover\/\d+|artwork)$/.test(route)) {
      res.writeHead(200, { 'Content-Type': 'image/svg+xml' })
      return res.end('<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>')
    }
    let body = ''
    req.on('data', (part) => (body += part))
    return req.on('end', () => {
      if (!/^(PUT|DELETE) \/(favorites|playlists)\//.test(route)) {
        server.unexpected.push(route)
        return json({ error: { code: 'NOT_FOUND', message: 'Not in fixture' } }, 404)
      }
      server.writes.push({ route, body: body && JSON.parse(body) })
      if (server.refuse) return json({ error: { code: 'TEST', message: 'Abgelehnt' } }, 409)
      json({ data: null })
    })
  }
  let file = path.resolve(root, '.' + pathname)
  if (!file.startsWith(root + path.sep) || !fs.existsSync(file) || !fs.statSync(file).isFile()) file = path.join(root, 'index.html')
  res.writeHead(200, { 'Content-Type': MIME[path.extname(file)] ?? 'application/octet-stream' })
  fs.createReadStream(file).pipe(res)
})
await new Promise((resolve) => web.listen(0, '127.0.0.1', resolve))
const origin = `http://127.0.0.1:${web.address().port}`

// Runs in the page before the application.
function helpers() {
  window.__played = 0
  HTMLMediaElement.prototype.play = function () {
    window.__played++
    return Promise.reject(new Error('unexpected play'))
  }
  const rows = (list) => [...document.querySelectorAll(`${list} [data-row]`)]
  /** Waits until rows and scroll positions stay the same for three frames. */
  const settle = async () => {
    const now = () => JSON.stringify([...document.querySelectorAll('[data-row], .gap, #main, .player-scroll')].map((el) => [el.dataset.row ?? el.getBoundingClientRect().height, el.scrollTop]))
    for (let last, same = 0, n = 0; same < 3; n++) {
      if (n > 300) throw new Error('the list never came to rest')
      await new Promise(requestAnimationFrame)
      const next = now()
      same = next === last ? same + 1 : 0
      last = next
    }
  }
  const box = (el) => el.getBoundingClientRect()
  window.__t = {
    settle,
    rows,
    scroller(list) {
      let el = document.querySelector(list)
      while (!(el.scrollHeight > el.clientHeight + 20 && /auto|scroll/.test(getComputedStyle(el).overflowY))) el = el.parentElement
      return el
    },
    /** Scrolls and reports what is on screen, and whether rows cover it without a hole. */
    async look(list, to) {
      const area = this.scroller(list)
      if (to !== undefined) area.scrollTop = to === 'end' ? area.scrollHeight : to
      const wanted = area.scrollTop
      await settle()
      const [view, whole] = [box(area), box(document.querySelector(list))]
      const [top, bottom] = [Math.max(view.top, whole.top, 0), Math.min(view.bottom, whole.bottom, innerHeight)]
      const on = rows(list).filter((el) => box(el).bottom > top + 1 && box(el).top < bottom - 1)
      let edge = top
      let hole = 0
      for (const el of on) {
        hole = Math.max(hole, box(el).top - edge)
        edge = box(el).bottom
      }
      return {
        first: Number(on[0]?.dataset.row), last: Number(on.at(-1)?.dataset.row), hole: Math.max(hole, bottom - edge),
        drift: Math.abs(area.scrollTop - wanted), count: rows(list).length, height: area.scrollHeight, top: area.scrollTop,
      }
    },
    at: (list, row) => box(document.querySelector(`${list} [data-row="${row}"]`)).top,
    focus: () => Number(document.activeElement?.closest('[data-row]')?.dataset.row ?? -1),
  }
}

const browser = await launch()
async function open(url, { width = 1280, height = 800, queue } = {}) {
  reset()
  const context = await browser.newContext({ viewport: { width, height }, locale: 'de-DE', reducedMotion: 'reduce', serviceWorkers: 'block' })
  const csp = await watchViolations(context, url)
  await context.addInitScript(helpers)
  if (queue) await context.addInitScript((state) => localStorage.setItem('ytmdl.player.v2.u.state', state), JSON.stringify(queue))
  const page = await context.newPage()
  const problems = []
  page.on('pageerror', (error) => problems.push(error.message))
  page.on('request', (r) => { if (!r.url().startsWith(origin + '/') && !/^(data|blob):/.test(r.url())) problems.push('foreign request') })
  page.setDefaultTimeout(10_000)
  await page.goto(origin + url)
  page.look = (list, to) => page.evaluate(([list, to]) => window.__t.look(list, to), [list, to])
  page.covered = async (list, to, label) => {
    const seen = await page.look(list, to)
    assert(seen.hole < 2, `${label}: ${seen.hole}px without rows ${JSON.stringify(seen)}`)
    assert(seen.drift < 2, `${label}: the list moved by ${seen.drift}px`)
    assert(seen.count <= MOST_ROWS, `${label}: ${seen.count} rows in the page`)
    return seen
  }
  page.finish = async () => {
    csp.assertNone()
    assert.deepEqual(problems, [])
    assert.deepEqual(server.unexpected, [])
    assert.equal(await page.evaluate(() => window.__played), 0, 'playback started')
    await context.close()
  }
  return page
}
/** Every part of a long list shows its rows, wherever it is scrolled to. */
async function sweep(page, list, count, label) {
  const { height } = await page.covered(list, 0, `${label} at the top`)
  for (let i = 1; i < 12; i++) await page.covered(list, Math.floor((height / 12) * i) + i * 7, `${label} ${i}/12`)
  const end = await page.covered(list, 'end', `${label} at the end`)
  assert.equal(end.last, count - 1, `${label}: last row`)
  assert(Math.abs(end.height - height) < 3, `${label}: the length changed from ${height} to ${end.height}`)
  for (let i = 0; i < 20; i++) await page.covered(list, end.top - i * 333, `${label} scrolling up`)
  // On a small screen the list starts below the fold.
  const start = await page.evaluate((list) => {
    const area = window.__t.scroller(list)
    return Math.round(area.scrollTop + document.querySelector(list).getBoundingClientRect().top - area.getBoundingClientRect().top)
  }, list)
  const top = await page.covered(list, Math.max(0, start), `${label} back at the top`)
  assert.equal(top.first, 0, `${label}: first row at ${start}: ${JSON.stringify(top)}`)
}
const name = (row) => row.locator('button.title').first()

async function playlist() {
  const list = '.tracks ol'
  const page = await open('/playlists/p')
  await page.locator(`${list} [data-row="0"]`).waitFor()
  await sweep(page, list, COUNT, 'playlist')

  // Tab passes through every row in order, both ways.
  await page.locator(`${list} [data-row="0"] button`).first().focus()
  const visited = [0]
  for (let presses = 0; visited.at(-1) < 45; presses++) {
    assert(presses < 400, `Tab got stuck: ${visited}`)
    await page.keyboard.press(TAB)
    const row = await page.evaluate(() => window.__t.focus())
    if (row !== visited.at(-1)) visited.push(row)
    assert(visited.length < 50, `Tab left the list: ${visited}`)
  }
  assert.deepEqual(visited, Array.from({ length: 46 }, (_, i) => i))
  await page.keyboard.press('Shift+' + TAB)
  assert((await page.evaluate(() => window.__t.focus())) >= 44)

  // The focus survives scrolling away, and Tab continues from it.
  await page.locator(`${list} [data-row="45"] button[aria-haspopup]`).focus()
  // Let any scrolling caused by focus finish before simulating a separate scroll.
  await page.evaluate(() => window.__t.settle())
  await page.covered(list, 600_000, 'playlist with a focused row far away')
  assert.equal(await page.evaluate(() => window.__t.focus()), 45)
  await page.keyboard.press(TAB)
  await page.evaluate(() => window.__t.settle())
  assert.equal(await page.evaluate(() => window.__t.focus()), 46)
  const back = await page.covered(list, undefined, 'playlist after Tab')
  assert(back.first <= 46 && back.last >= 46, 'the focused row came into view')

  // The menu moves the right track, keeps the place and returns the focus.
  const middle = (await page.covered(list, 500_000, 'playlist')).first + 3
  const menu = page.locator(`${list} [data-row="${middle}"] button[aria-haspopup]`)
  const top = await page.evaluate(([l, r]) => window.__t.at(l, r), [list, middle])
  // By keyboard: WebKit gives a clicked button no focus that could return.
  await menu.focus()
  await page.keyboard.press('Enter')
  await page.getByRole('menuitem', { name: 'Nach unten verschieben' }).press('Enter')
  await page.locator('dialog[open]').waitFor({ state: 'detached' })
  await page.evaluate(() => window.__t.settle())
  const ids = server.writes.at(-1).body.track_ids
  assert.equal(ids.length, COUNT)
  assert.deepEqual(ids.slice(middle, middle + 2), [`t${middle + 1}`, `t${middle}`])
  assert.equal(await name(page.locator(`${list} [data-row="${middle + 1}"]`)).textContent(), `Testtitel ${pad(middle)}`)
  assert(Math.abs((await page.evaluate(([l, r]) => window.__t.at(l, r), [list, middle])) - top) < 2, 'the list stayed in place')
  assert.equal(await page.evaluate(() => window.__t.focus()), middle + 1, 'the focus returned to the moved track')

  // Removing, then a refused change, which brings the server's order back.
  await page.locator(`${list} [data-row="${middle}"]`).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Aus Playlist entfernen' }).click()
  await page.getByRole('dialog').getByRole('button', { name: 'Aus Playlist entfernen' }).click()
  await page.getByText(`${COUNT - 1} von ${COUNT - 1}`).waitFor()
  assert.equal(server.writes.at(-1).route, `DELETE /playlists/p/tracks/t${middle + 1}`)
  server.refuse = true
  await page.locator(`${list} [data-row="${middle}"] button[aria-haspopup]`).click()
  await page.getByRole('menuitem', { name: 'Nach oben verschieben' }).click()
  await page.getByText(`${COUNT} von ${COUNT}`).waitFor()
  server.refuse = false
  await page.covered(list, undefined, 'playlist after a refused change')

  // Search covers all titles, not only the rows in the page.
  const search = page.getByLabel('In dieser Playlist suchen')
  await search.fill(pad(COUNT - 1))
  await page.getByText(`1 von ${COUNT}`).waitFor()
  const only = page.locator(`${list} [data-row]`)
  assert.equal(await only.count(), 1)
  assert.equal(await name(only).textContent(), `Testtitel ${pad(COUNT - 1)}`)
  assert.equal(await only.getAttribute('aria-setsize'), '1')
  await search.fill('kein Treffer')
  await page.getByText('Keine passenden Titel').waitFor()
  await search.fill('')
  await sweep(page, list, COUNT, 'playlist after a search')

  // The section above opens and closes without a hole in the list.
  for (let i = 0; i < 2; i++) {
    await page.locator('details.download summary').click()
    await page.covered(list, undefined, 'playlist with the download section')
  }
  for (const [width, height] of [[390, 800], [900, 1400]]) {
    await page.setViewportSize({ width, height })
    await sweep(page, list, COUNT, `playlist at ${width}`)
  }
  await page.finish()
}

async function favorites() {
  const list = '.table tbody'
  const page = await open('/favorites')
  await page.locator(`${list} [data-row="0"]`).waitFor()
  assert.equal(await page.locator('.table table').getAttribute('aria-rowcount'), String(COUNT + 1))
  await sweep(page, list, COUNT, 'favorites')

  // The bar that appears with a selection must not push the rows away.
  const middle = (await page.covered(list, 400_000, 'favorites')).first + 4
  const box = page.locator(`${list} [data-row="${middle}"] input`)
  const top = await page.evaluate(([l, r]) => window.__t.at(l, r), [list, middle])
  await box.check()
  await page.getByText('1 ausgewählt').waitFor()
  await page.evaluate(() => window.__t.settle())
  const moved = Math.abs((await page.evaluate(([l, r]) => window.__t.at(l, r), [list, middle])) - top)
  assert(moved < 2, `the rows moved by ${moved}px`)
  // A selection outlives its row.
  await page.covered(list, 0, 'favorites')
  await page.evaluate(() => document.activeElement.blur())
  await page.covered(list, 400_000, 'favorites')
  assert(await box.isChecked())
  await page.covered(list, 0, 'favorites')
  await page.getByLabel('Alle angezeigten Titel auswählen').check()
  await page.getByText(`${COUNT} ausgewählt`).waitFor()
  await page.covered(list, 'end', 'favorites, all selected')
  assert(await page.locator(`${list} [data-row="${COUNT - 1}"] input`).isChecked())

  // The whole selection reaches the queue, paused.
  await page.covered(list, 0, 'favorites')
  await page.getByRole('region', { name: 'Ausgewählte Titel' }).getByRole('button', { name: 'Zur Warteschlange', exact: true }).click()
  const bar = page.locator('.player-bar')
  await bar.waitFor()
  for (const width of [320, 390, 800, 801, 1041, 1280]) {
    await page.setViewportSize({ width, height: 800 })
    assert.ok(await bar.evaluate(el => el.scrollWidth <= el.clientWidth), 'player overflow at ' + width)
    assert.ok(await bar.locator('.player-play').isVisible())
    const dock = await bar.boundingBox()
    const main = await page.locator('#main').boundingBox()
    if (width > 800) assert.ok(dock.x + dock.width <= main.x, 'dock overlaps content')
    else assert.ok(dock.height < 70, 'paused player needs a single row')
    await bar.getByRole('button', { name: 'Leiste ausklappen' }).click()
    await bar.locator('.player-seek').waitFor()
    assert.ok(await bar.evaluate(el => el.scrollWidth <= el.clientWidth), 'expanded overflow at ' + width)
    await bar.getByRole('button', { name: 'Leiste einklappen' }).click()
  }
  await page.getByRole('button', { name: /^Warteschlange öffnen/ }).click()
  await page.getByText(`Titel (${COUNT})`).waitFor()
  await sweep(page, '.player-scroll ol', COUNT, 'queue from the favorites')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Auswahl aufheben' }).click()

  await page.locator('th.name button').click()
  await page.evaluate(() => window.__t.settle())
  const first = page.locator(`${list} [data-row="0"]`)
  assert.equal(await name(first).textContent(), `Testtitel ${pad(COUNT - 1)}`)
  await first.locator('button.like').click()
  await page.getByText(`${(COUNT - 1)} Titel`).first().waitFor()
  assert.equal(server.writes.at(-1).route, `DELETE /favorites/t${COUNT - 1}`)
  assert.equal(await name(first).textContent(), `Testtitel ${pad(COUNT - 2)}`)

  for (const width of [390, 800]) {
    await page.setViewportSize({ width, height: 800 })
    await sweep(page, list, COUNT - 1, `favorites at ${width}`)
  }
  await page.finish()
}

async function queue() {
  const list = '.player-scroll ol'
  const entries = Array.from({ length: QUEUE }, (_, i) => ({
    ...track(i), ...(i > CURRENT && i <= CURRENT + 3 ? { queueOrigin: 'user' } : i >= QUEUE - 5 ? { queueOrigin: 'autoplay' } : {}),
  }))
  // The same title twice.
  entries[CURRENT + 10] = { ...entries[CURRENT + 9] }
  const saved = { queue: entries, originalQueue: [], queueIndex: CURRENT, queueContext: { kind: 'playlist', id: 'p', title: 'Lang ' + 'sehr '.repeat(40) }, autoplay: false }
  const page = await open('/offline', { queue: saved })
  await page.goto(origin + '/playlists/p')
  await page.getByRole('button', { name: /^Warteschlange öffnen/ }).click()
  await page.getByText(`Titel (${QUEUE})`).waitFor()
  await page.getByRole('switch', { name: 'Automatisch weiterspielen' }).waitFor()
  await sweep(page, list, QUEUE, 'queue')

  const entry = (at) => page.locator(`${list} [data-row="${at}"]`)
  const title = async (at) => (await entry(at).locator('.player-title').textContent()).slice(-6)
  // Every section has its heading, and the rows below it stand right.
  const near = async (at) => {
    const { height } = await page.look(list)
    await page.covered(list, Math.floor((height / QUEUE) * at) - 200, `queue near ${at}`)
  }
  await near(CURRENT)
  const headings = await page.locator(`${list} h3`).allTextContents()
  assert.deepEqual(headings.map((h) => h.slice(0, 12)), ['Aktueller Ti', 'Als Nächstes', 'Weiter aus: '])
  assert.equal(await entry(CURRENT).locator('[aria-current=true]').count(), 1)
  assert.equal(await title(CURRENT + 10), pad(CURRENT + 9))

  // The grip moves an entry by keyboard further than the page had rows.
  const start = CURRENT + 20
  await near(start)
  await entry(start).locator('.player-grip').focus()
  for (let i = 1; i <= 40; i++) {
    await page.keyboard.press('ArrowDown')
    await page.waitForFunction((at) => window.__t.focus() === at, start + i)
  }
  assert.equal(await title(start + 40), pad(start))
  assert.equal(await title(start + 39), pad(start + 40))
  await page.covered(list, undefined, 'queue after moving by keyboard')
  // It is also in view.
  const view = await page.look(list)
  assert(view.first <= start + 40 && view.last >= start + 40)

  // Dragging to the edge scrolls on; the dragged row keeps the pointer.
  await near(3000)
  const from = (await page.look(list)).first + 2
  const grip = await entry(from).locator('.player-grip').boundingBox()
  const area = await page.locator('.player-scroll').boundingBox()
  await page.mouse.move(grip.x + 5, grip.y + 5)
  await page.mouse.down()
  const edge = area.y + area.height - 20
  for (let i = 0; i < 160; i++) await page.mouse.move(grip.x + 5 + (i % 2), edge)
  await page.evaluate(() => window.__t.settle())
  assert(await entry(from).count(), 'the dragged row stays in the page')
  assert(await entry(from).evaluate((el) => el.classList.contains('dragged')))
  const to = Number(await page.locator(`${list} .after`).getAttribute('data-row'))
  assert(to > from + 30, `dragged from ${from} to ${to}`)
  await page.mouse.up()
  await page.evaluate(() => window.__t.settle())
  assert.equal(await title(to), pad(from))
  await page.getByText(`Titel an Position ${to + 1} verschoben.`).waitFor({ state: 'attached' })
  await page.covered(list, undefined, 'queue after dragging')

  const gone = await title(to)
  await entry(to).locator('.player-remove').click()
  await page.getByText(`Titel (${QUEUE - 1})`).waitFor()
  assert.notEqual(await title(to), gone)
  await entry(to).getByRole('button', { name: /^Weitere Aktionen/ }).click()
  const moving = await title(to)
  await page.getByRole('button', { name: 'Nach oben verschieben' }).click()
  await page.evaluate(() => window.__t.settle())
  assert.equal(await title(to - 1), moving)
  await page.getByRole('button', { name: 'Nächste leeren' }).click()
  await page.getByText(`Titel (${CURRENT + 1})`).waitFor()
  await page.covered(list, undefined, 'queue cut short below the view')
  await sweep(page, list, CURRENT + 1, 'shorter queue')

  // The large player, on a small screen too.
  await page.getByText('Im Player öffnen').click()
  await page.locator(`${list} [data-row="0"]`).waitFor()
  await sweep(page, list, CURRENT + 1, 'queue in the large player')
  await page.setViewportSize({ width: 390, height: 800 })
  await page.locator('.player-panel').scrollIntoViewIfNeeded()
  await sweep(page, list, CURRENT + 1, 'queue in the large player at 390')
  await page.finish()
}

const all = { playlist, favorites, queue }
const wanted = process.argv[3] ? [process.argv[3]] : Object.keys(all)
try {
  for (const part of wanted) {
    const start = performance.now()
    await all[part]()
    console.log(`PASS: ${part} (${((performance.now() - start) / 1000).toFixed(1)} s)`)
  }
} finally {
  await browser.close()
  web.closeAllConnections()
  web.close()
}
