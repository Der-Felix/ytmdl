// Every page of the web client, measured in Chromium against the real server.
// Started by web_flow.py with WEB_TEST_SCOPE=pages, which fills a disposable database.
// WEB_PAGES_OUTPUT writes the measurements as JSON. Nothing plays, and the run fails if anything tries to.
import assert from 'node:assert/strict'
import { randomBytes } from 'node:crypto'
import { readFileSync, writeFileSync } from 'node:fs'
import { watchViolations } from '../../scripts/browser/csp.mjs'
import { engine, launch } from './browser.mjs'

assert.equal(engine, 'chromium', 'the measurements need the Chromium protocol')
const origin = 'http://127.0.0.1:' + Number(process.argv[2])
const token = readFileSync(0, 'utf8')
const password = randomBytes(24).toString('hex')

// Counts do not depend on the machine. Times are wide enough for a busy CI runner.
const LIMITS = { elements: 4500, requests: 12, ready_ms: 4000, blocked_ms: 1500, shift: 0.35, idle_requests: 2, idle_cpu_ms: 250 }
// Neither overview should probe every entry on initial load.
const REQUESTS = { '/library?view=tools&tool=artwork': 5, '/playlists': 5 }

// Address, and text that only appears once the data is there.
const PAGES = [
  ['/', /Deine Mixe|Auftrag|Aufträge/],
  ['/listen', 'Deine Mixe'],
  ['/mixes', 'Favoriten-Mix'],
  ['/mixes/favorites', /Titel \d/],
  ['/library', /Album \d/],
  ['/library?view=tracks', /Titel \d/],
  ['/library?view=tracks&q=Titel+19', /Titel 19/],
  ['/library?view=artists', /Gruppe \d/],
  ['/library?view=tools', 'Häufig gespielt'],
  ['/library?view=tools&tool=radio', 'Dein Song-Radio'],
  ['/library?view=tools&tool=handoff', 'Auf einem anderen Gerät weiterhören'],
  ['/library?view=tools&tool=duplicates', 'Ein Song. Dein Favorit.'],
  ['/library?view=tools&tool=artwork', 'Auf dieser Seite nur fehlende lokale Bilder'],
  ['/library?view=tools&tool=trash', 'Dein Papierkorb'],
  ['/library?view=tools&tool=audio', 'Audio statt nur Namen vergleichen'],
  ['/library?view=maintenance', 'Wartung'],
  ['/library/artists/artist1', 'Gruppe 1'],
  ['/library/releases/release1', 'Album 1'],
  ['/favorites', /Titel \d/],
  ['/playlists', 'Lange Liste'],
  ['/playlists/long', 'Lange Liste'],
  ['/playlists/smart', 'Regelliste'],
  ['/player', 'Kein Titel in Wiedergabe'],
  ['/offline', 'Offline'],
  ['/search', /Auftrag|Aufträge/],
  ['/dashboard', /Auftrag|Aufträge/],
  ['/discover', 'Künstler'],
  ['/discover?q=Fund', 'Fund 59'],
  ['/artists/found?provider=deezer', 'Veröffentlichung 299'],
  ['/releases/found?provider=deezer', 'Stück 299'],
  ['/downloads', /Auftrag \d/],
  ['/downloads/job1', 'Auftrag 1'],
  ['/subscriptions', /Abo \d/],
  ['/settings/server', 'Betriebsbereit|Eingeschränkt'],
  ['/settings/downloads', 'Downloads'],
  ['/settings/storage', 'Speicher'],
  ['/settings/providers', 'Medienquellen'],
  ['/settings/maintenance', 'Wartung'],
  ['/users', 'Demo'],
  ['/profile', 'Passwort'],
]

// The metadata provider is out of reach on purpose, so its answers come from here.
const artist = (i) => ({ id: 'a' + i, source_id: 'a' + i, provider: 'deezer', name: 'Fund ' + i, genres: ['Pop'] })
const release = (i) => ({
  id: 'r' + i, source_id: 'r' + i, provider: 'deezer', title: 'Veröffentlichung ' + i, album_artist: 'Fund 1',
  artists: [artist(1)], release_type: ['album', 'single', 'ep'][i % 3], year: 1990 + (i % 30), track_count: 10,
})
const PROVIDER = {
  '/search/artists': Array.from({ length: 60 }, (_, i) => artist(i)),
  '/artists/found': artist(1),
  '/artists/found/discography': Array.from({ length: 300 }, (_, i) => release(i)),
  '/releases/found': {
    release: release(1),
    tracks: Array.from({ length: 300 }, (_, i) => ({
      id: 't' + i, source_id: 't' + i, source_provider: 'deezer', title: 'Stück ' + i, artists: [artist(1)], duration_ms: 180_000, track_number: i + 1,
    })),
  },
}

// Runs in the page before the application.
function watch() {
  window.__played = 0
  HTMLMediaElement.prototype.play = function () {
    window.__played++
    return Promise.reject(new Error('unexpected play'))
  }
  const w = (window.__w = { calls: [], open: 0, last: 0, blocked: 0, shift: 0, start: 0 })
  const real = window.fetch
  window.fetch = async (...args) => {
    const url = new URL(args[0].url ?? args[0], location.href)
    const call = { route: `${args[0].method ?? args[1]?.method ?? 'GET'} ${url.pathname}${url.search}`, at: performance.now() }
    w.calls.push(call)
    w.open++
    try {
      return await real(...args)
    } finally {
      w.open--
      w.last = performance.now()
      call.ms = w.last - call.at
    }
  }
  new MutationObserver(() => (w.last = performance.now())).observe(document, { subtree: true, childList: true, characterData: true })
  new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) w.blocked += Math.max(0, entry.duration - 50)
  }).observe({ type: 'longtask', buffered: true })
  new PerformanceObserver((list) => {
    for (const entry of list.getEntries()) if (!entry.hadRecentInput) w.shift += entry.value
  }).observe({ type: 'layout-shift', buffered: true })
  /** Resolves once nothing was requested or changed for 300 ms. */
  w.settled = async () => {
    const begun = performance.now()
    while (w.open || !w.last || performance.now() - w.last < 300) {
      if (performance.now() - begun > 20_000) throw new Error('the page never came to rest')
      await new Promise((done) => setTimeout(done, 20))
    }
    return w.last - w.start
  }
  w.go = (to) => {
    Object.assign(w, { calls: [], blocked: 0, shift: 0, start: performance.now(), last: performance.now() })
    history.pushState(null, '', to)
    dispatchEvent(new Event('popstate'))
  }
}

const browser = await launch()
try {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, locale: 'de-DE', serviceWorkers: 'block' })
  const csp = await watchViolations(context, 'pages')
  await context.addInitScript(watch)
  const problems = []
  await context.route('**/*', (route) => {
    const url = new URL(route.request().url())
    if (['data:', 'blob:'].includes(url.protocol)) return route.continue()
    if (url.origin !== origin) {
      problems.push('foreign request')
      return route.abort()
    }
    const data = PROVIDER[url.pathname.split('/api/v1')[1]]
    return data ? route.fulfill({ json: { data } }) : route.continue()
  })
  const page = await context.newPage()
  page.setDefaultTimeout(15_000)
  page.on('dialog', (dialog) => { problems.push('native dialog'); dialog.dismiss() })
  page.on('pageerror', (error) => problems.push(error.message))
  page.on('response', (r) => { if (r.status() >= 400) problems.push(`${r.status()} ${new URL(r.url()).pathname}`) })

  await page.goto(origin + '/login')
  for (const [name, value] of [['token', token], ['username', 'local-test'], ['password', password], ['confirm', password]]) {
    await page.locator(`input[name="${name}"]`).fill(value)
  }
  await page.locator('button[type=submit]').click()
  await page.locator('nav a[aria-current=page]').waitFor()

  const cdp = await context.newCDPSession(page)
  await cdp.send('Performance.enable')
  const metric = async (...names) => {
    const { metrics } = await cdp.send('Performance.getMetrics')
    return names.map((name) => metrics.find((m) => m.name === name).value)
  }
  const shows = (text) => page.waitForFunction(
    (source) => new RegExp(source).test(document.querySelector('#main')?.innerText ?? ''),
    text instanceof RegExp ? text.source : text,
  )
  const report = {}
  const failed = []
  for (const [path, text] of PAGES) {
    await page.goto(origin + path)
    await shows(text).catch(() => failed.push(`${path}: ${text} never appeared`))
    const ready_ms = await page.evaluate(() => window.__w.settled())
    const seen = await page.evaluate(() => ({
      elements: document.querySelectorAll('*').length,
      blocked_ms: window.__w.blocked,
      shift: window.__w.shift,
      calls: window.__w.calls,
      alerts: document.querySelectorAll('#main [role=alert]').length,
      played: window.__played,
    }))
    const [before] = await metric('TaskDuration')
    await page.waitForTimeout(1000)
    const [after] = await metric('TaskDuration')
    const calls = await page.evaluate(() => window.__w.calls)
    const routes = seen.calls.map((c) => c.route)
    const repeated = [...new Set(routes.filter((r, i) => routes.indexOf(r) !== i))]
    const slowest = seen.calls.toSorted((a, b) => b.ms - a.ms)[0]
    const found = report[path] = {
      ready_ms: Math.round(ready_ms), blocked_ms: Math.round(seen.blocked_ms), elements: seen.elements,
      requests: routes.length, slowest: slowest && `${Math.round(slowest.ms)} ms ${slowest.route}`,
      shift: Number(seen.shift.toFixed(3)), idle_requests: calls.length - routes.length, idle_cpu_ms: Math.round((after - before) * 1000), repeated,
    }
    if (path === '/playlists') {
      assert.ok(routes.includes('GET /api/v1/playlists?covers=1'))
      assert.ok(!routes.some(r => r.startsWith('GET /api/v1/playlists/')))
      assert.ok(await page.locator('.tile .artwork img').count() > 0)
    }
    if (path === '/library?view=tools&tool=artwork') {
      assert.ok(!routes.some(r => r.startsWith('HEAD ')))
      await page.getByLabel('Auf dieser Seite nur fehlende lokale Bilder').check()
      await page.waitForFunction(() => window.__w.calls.filter(c => c.route.startsWith('HEAD ')).length === 20 && !window.__w.open)
      await page.getByText('Lokale Bilder werden geprüft …').waitFor({ state: 'hidden' })
      await page.locator('.lib-pair').first().waitFor({ state: 'hidden' })
      await page.getByLabel('Auf dieser Seite nur fehlende lokale Bilder').uncheck()
      await page.locator('.lib-pair').first().waitFor()
    }
    const limits = { ...LIMITS, requests: REQUESTS[path] ?? LIMITS.requests }
    for (const [name, limit] of Object.entries(limits)) if (found[name] > limit) failed.push(`${path}: ${name} ${found[name]} > ${limit}`)
    if (repeated.length) failed.push(`${path}: asked twice for ${repeated}`)
    if (seen.alerts) failed.push(`${path}: shows an error`)
    if (seen.played) failed.push(`${path}: started playback`)
  }

  // The same pages in one visit: a page that is left must leave nothing behind.
  const rounds = []
  const switches = new Map(PAGES.map(([path]) => [path, []]))
  for (let round = 0; round < 3; round++) {
    for (const [path, text] of PAGES) {
      await page.evaluate((to) => window.__w.go(to), path)
      await shows(text).catch(() => failed.push(`${path}: ${text} never appeared after a click`))
      const ms = await page.evaluate(() => window.__w.settled())
      switches.get(path).push(Math.round(ms))
    }
    await cdp.send('HeapProfiler.collectGarbage')
    const [nodes, listeners, heap] = await metric('Nodes', 'JSEventListeners', 'JSHeapUsedSize')
    rounds.push({ nodes, listeners, heap_mb: Number((heap / 1e6).toFixed(1)) })
  }
  if (await page.evaluate(() => window.__played)) failed.push('playback started')
  for (const [path, samples] of switches) report[path].switch_ms = samples.sort((a, b) => a - b)[1]
  const [, second, third] = rounds
  // Allow minor browser fluctuations, but catch retained player subtrees.
  if (third.nodes > second.nodes + 60) failed.push(`nodes grow: ${second.nodes} to ${third.nodes}`)
  if (third.listeners > second.listeners + 12) failed.push(`listeners grow: ${second.listeners} to ${third.listeners}`)

  // The empty player must keep both ways out reachable on small screens.
  const originalSize = page.viewportSize()
  await page.goto(origin + '/player')
  for (const [width, height] of [[320, 568], [844, 390], [1280, 800]]) {
    await page.setViewportSize({ width, height })
    const idle = page.locator('.player-idle')
    await idle.getByRole('heading', { name: 'Kein Titel in Wiedergabe' }).waitFor()
    assert.ok(await idle.evaluate(el => el.scrollWidth <= el.clientWidth))
    for (const name of ['Zur Musikbibliothek', 'Geräteübergabe']) {
      await idle.getByRole('link', { name }).click({ trial: true })
    }
  }
  await page.setViewportSize(originalSize)

  // Keep the selected pill intact and match its shape on the next link.
  await page.goto(origin + '/settings/server')
  const maintenance = page.locator('.st-tabs button', { hasText: 'Wartung' })
  await maintenance.click()
  await page.locator('#maintenance').waitFor()
  await page.evaluate(() => window.__w.settled())
  assert.equal(await page.locator('#main').evaluate(el => el.scrollTop), 0)
  assert.equal(await maintenance.getAttribute('aria-current'), 'page')
  for (const tab of await page.locator('.st-tabs button').all()) {
    assert.ok(await tab.evaluate(el => parseFloat(getComputedStyle(el).borderRadius) >= el.offsetHeight / 2), 'settings tabs are pills')
  }

  // Windows without transparency effects: the light stays, the surfaces become opaque.
  const media = (...features) => cdp.send('Emulation.setEmulatedMedia', { features: features.map(([name, value]) => ({ name, value })) })
  const surfaces = () => page.evaluate(() => ['.shell', '.rail', '.card'].map(name => {
    const css = getComputedStyle(document.querySelector(name))
    return { image: css.backgroundImage, blur: css.backdropFilter }
  }))
  const glass = await surfaces()
  assert.match(glass[1].blur, /blur/)
  await media(['prefers-reduced-transparency', 'reduce'])
  const opaque = await surfaces()
  assert.match(opaque[0].image, /radial-gradient/)
  assert.equal(opaque[0].image, glass[0].image)
  for (const { image, blur } of opaque.slice(1)) {
    assert.match(image, /^linear-gradient/)
    assert.doesNotMatch(image, /rgba/)
    assert.equal(blur, 'none')
  }
  await media()

  // Deleting asks in the page. Escape keeps the album and returns the focus.
  await page.goto(origin + '/library/releases/release1')
  const remove = page.getByRole('button', { name: 'Album löschen' })
  await remove.click()
  const question = page.getByRole('dialog', { name: 'Album löschen?' })
  await question.getByRole('button', { name: 'Endgültig löschen' }).waitFor()
  await page.keyboard.press('Escape')
  await question.waitFor({ state: 'detached' })
  assert.ok(await remove.evaluate(el => el === document.activeElement))
  assert.ok(!(await page.evaluate(() => window.__w.calls)).some(c => c.route.startsWith('DELETE ')))
  await page.goto(origin + '/listen')
  await page.locator('.listen-mix').first().waitFor()
  await page.evaluate(() => window.__w.settled())
  const active = page.locator('.rail-main a[aria-current=page]')
  const other = page.locator('.rail-main a[href="/mixes"]')
  const style = link => link.evaluate(el => {
    const css = getComputedStyle(el)
    return [css.borderRadius, css.backgroundImage, css.backgroundColor]
  })
  const selected = await style(active)
  await other.hover()
  assert.equal((await style(other))[0], selected[0])
  await active.hover()
  assert.deepEqual(await style(active), selected)

  // A slow refresh must not hide the cards already loaded in this tab.
  const preview = '**/library/mixes?preview=1'
  let resume
  const held = new Promise(resolve => { resume = resolve })
  await page.route(preview, async route => {
    await held
    await route.fulfill({ json: { data: [] } })
  })
  const pending = page.waitForRequest(preview)
  await page.reload({ waitUntil: 'domcontentloaded' })
  await pending
  try {
    await page.locator('.listen-mix').first().waitFor()
  } finally {
    resume()
  }
  await page.locator('.listen-mix').first().waitFor({ state: 'detached' })
  await page.unroute(preview)

  // A cleared history must also discard the fast preview in this tab.
  await page.goto(origin + '/listen')
  await page.waitForFunction(() => sessionStorage.getItem('ytmdl.home.mixes.v1') !== null)
  await page.goto(origin + '/library?view=tools')
  await page.getByRole('button', { name: 'Verlauf löschen', exact: true }).click()
  await page.getByRole('button', { name: 'Verlauf endgültig löschen' }).click()
  await page.waitForFunction(() => sessionStorage.getItem('ytmdl.home.mixes.v1') === null)

  if (await page.evaluate(() => window.__played)) failed.push('playback started after reload')
  console.table(Object.fromEntries(Object.entries(report).map(([path, { repeated, ...rest }]) => [path, rest])))
  console.table(rounds)
  if (process.env.WEB_PAGES_OUTPUT) writeFileSync(process.env.WEB_PAGES_OUTPUT, JSON.stringify({ pages: report, rounds }, null, 2) + '\n')
  csp.assertNone()
  assert.deepEqual([...new Set([...problems, ...failed])], [])
  console.log(`${PAGES.length} pages passed`)
} finally {
  await browser.close()
}
