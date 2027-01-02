// node rust/tests/subscriptions_ui/run.mjs <web build> [--runs=5] [--output=file] [--compare=file]
import assert from 'node:assert/strict'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { parseArgs } from 'node:util'
import { watchViolations } from '../../../scripts/browser/csp.mjs'
import { compare } from './compare.mjs'
import { COUNT, startFixture } from './fixture.mjs'

const { chromium } = createRequire(new URL('../../../scripts/browser/package.json', import.meta.url))('playwright')

const { values: args, positionals } = parseArgs({
  allowPositionals: true,
  options: { runs: { type: 'string', default: '5' }, output: { type: 'string' }, compare: { type: 'string' } },
})
const runs = Number(args.runs)
assert(positionals.length === 1 && Number.isInteger(runs) && runs > 0, 'usage: run.mjs <web build> [--runs=5] [--output=file] [--compare=file]')
const root = path.resolve(positionals[0])
assert(fs.existsSync(path.join(root, 'index.html')), `no index.html in ${root}`)
const baseline = args.compare && JSON.parse(fs.readFileSync(args.compare, 'utf8'))

const ARTIST = '#main a[href^="/artists/"]'

// Runs in the page before the application. Durations end after two animation
// frames, so the changed frame has been painted.
function pageHelpers() {
  const frame = () => new Promise(requestAnimationFrame)
  const artists = () => [...document.querySelectorAll('#main a[href^="/artists/"]')]
  window.__played = 0
  const play = HTMLMediaElement.prototype.play
  HTMLMediaElement.prototype.play = function () {
    window.__played++
    return play.call(this)
  }
  window.__t = {
    artists,
    button: (label) => document.querySelector(`#main button[aria-label="${label}"]`),
    toolbar: () => document.querySelector('#main [role=toolbar]')?.textContent ?? '',
    fill(element, value) {
      Object.getOwnPropertyDescriptor(Object.getPrototypeOf(element), 'value').set.call(element, value)
      element.dispatchEvent(new Event(element.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true }))
    },
    async measure(act, done) {
      const start = performance.now()
      act()
      while (!done()) {
        if (performance.now() - start > 20_000) throw new Error('UI did not reach the expected state: ' + done)
        await frame()
      }
      await frame()
      await frame()
      return performance.now() - start
    },
    // The port may scroll an inner container instead of the page.
    scroller() {
      for (let el = artists()[0]?.parentElement; el; el = el.parentElement) {
        if (/auto|scroll/.test(getComputedStyle(el).overflowY) && el.scrollHeight > el.clientHeight + 20) return el
      }
      return document.scrollingElement
    },
    /** Half a viewport per frame, the same distance for every implementation. */
    async measureScroll() {
      const el = this.scroller()
      const frames = []
      await frame()
      let last = performance.now()
      for (let i = 0; i < 60; i++) {
        el.scrollBy({ top: el.clientHeight / 2, behavior: 'instant' })
        await frame()
        const now = performance.now()
        frames.push(now - last)
        last = now
      }
      await frame()
      frames.sort((a, b) => a - b)
      return { median: frames[30], p95: frames[57], max: frames[59], elements: document.querySelectorAll('*').length }
    },
    /** Jumps down until the end stays put, so lists that grow or measure late get there too. */
    async scrollToEnd() {
      const el = this.scroller()
      const start = performance.now()
      for (let height = -1; height !== el.scrollHeight || el.scrollTop + el.clientHeight < el.scrollHeight - 2; ) {
        if (performance.now() - start > 20_000) throw new Error('scrolling never reached the end')
        height = el.scrollHeight
        el.scrollTo({ top: height, behavior: 'instant' })
        await frame()
        await frame()
      }
    },
  }
}

const collator = new Intl.Collator('de-DE')
const expected = (subscriptions, keep = () => true) =>
  subscriptions.filter(keep).map((s) => s.artist_name).sort(collator.compare)

const open = async (browser, fixture, role) => {
  fixture.reset(role)
  const page = await openPage(browser, fixture)
  await page.goto(fixture.origin + '/subscriptions')
  return page
}
const apiRequests = (fixture) => fixture.state.requests.filter((r) => r.route !== 'cover')
const toggleAll = (page, text) => page.evaluate((text) => {
  const t = window.__t
  return t.measure(() => t.button('Alle auswählen').click(), () => t.toolbar().startsWith(text))
}, text)
/** Sets a filter or the sort order and waits for the expected first row. */
const change = (page, control, value, names) => page.evaluate(([control, value, first]) => {
  const t = window.__t
  if (control === 'Nach Zustand filtern') {
    const button = document.querySelector(`#main [data-mode="${value}"]`)
    return t.measure(() => button.click(), () =>
      button.getAttribute('aria-pressed') === 'true' && t.artists()[0]?.textContent.trim() === first)
  }
  const element = document.querySelector(`#main [aria-label="${control}"]`)
  return t.measure(() => t.fill(element, value), () => t.artists()[0]?.textContent.trim() === first)
}, [control, value, names[0]])
const SEARCH = 'Künstler suchen'

/** One measured run in a fresh browser context. */
async function measureRun(browser, fixture) {
  const page = await open(browser, fixture, 'admin')
  const { state } = fixture
  const all = expected(state.subscriptions)
  const m = {}

  // Navigation start until the count and the first rows are painted.
  m.load_ms = await page.evaluate(async () => {
    await window.__t.measure(() => {}, () => window.__t.artists().length > 0 && /1\.?000 Künstler/.test(document.querySelector('#main').textContent))
    return performance.now()
  })
  await page.waitForLoadState('load')
  Object.assign(m, await page.evaluate(() => ({
    dom_elements: document.querySelectorAll('*').length,
    rendered_rows: window.__t.artists().length,
  })))
  const loaded = apiRequests(fixture)
  const pages = loaded.filter((r) => r.route === 'GET /subscriptions').map((r) => r.query)
  m.api_requests = loaded.length
  m.list_requests = pages.length

  m.select_one_ms = await page.evaluate((label) => {
    const t = window.__t
    return t.measure(() => t.button(label).click(),
      () => t.button(label).getAttribute('aria-pressed') === 'true' && t.toolbar().startsWith('1 von 1000 '))
  }, all[0] + ' auswählen')
  m.select_all_ms = await toggleAll(page, '1000 von 1000 ')
  m.deselect_all_ms = await page.evaluate(() => {
    const t = window.__t
    return t.measure(() => t.button('Alle auswählen').click(), () => t.toolbar() === '')
  })

  m.search_narrow_ms = await change(page, SEARCH, 'TESTKÜNSTLER 0777', ['Testkünstler 0777'])
  m.search_clear_ms = await change(page, SEARCH, '', all)
  m.status_filter_ms = await change(page, 'Nach Status filtern', 'failed',
    expected(state.subscriptions, (s) => s.last_sync_status === 'failed'))
  await change(page, 'Nach Status filtern', 'all', all)
  m.sort_desc_ms = await change(page, 'Sortierung', 'name_desc', all.toReversed())
  await change(page, 'Sortierung', 'name_asc', all)

  const scroll = await page.evaluate(() => window.__t.measureScroll())
  m.scroll_frame_median_ms = scroll.median
  m.scroll_frame_p95_ms = scroll.p95
  m.scroll_frame_max_ms = scroll.max
  m.scrolled_dom_elements = scroll.elements
  m.interaction_requests = apiRequests(fixture).length - loaded.length

  // Every row shows "Fortsetzen" only after the server confirmed the pause.
  await toggleAll(page, '1000 von 1000 ')
  const beforeBulk = apiRequests(fixture).length
  m.bulk_pause_ms = await page.evaluate(() => window.__t.measure(
    () => [...document.querySelectorAll('#main [role=toolbar] button')].find((b) => b.textContent.trim() === 'Pausieren').click(),
    () => document.querySelector('#main button[title=Fortsetzen]') && !document.querySelector('#main button[title=Pausieren]')))
  assert(state.subscriptions.every((s) => !s.enabled), 'bulk pause missed subscriptions')
  m.bulk_pause_requests = apiRequests(fixture).length - beforeBulk
  assert.equal(m.bulk_pause_requests, 1, "batch pause should not reload the list")

  await page.finish()
  return { metrics: m, pages, listConcurrency: state.maxActiveLists }
}

/** What the page must do, independent of how many rows are in the DOM. */
async function checkBehaviour(browser, fixture) {
  const page = await open(browser, fixture, 'admin')
  const { subscriptions } = fixture.state
  const all = expected(subscriptions)
  const first = page.locator(ARTIST).first()
  await first.waitFor()
  assert.equal((await first.textContent()).trim(), all[0], 'first row after loading')
  // Scrolling reaches everything today; visible page controls would need their own test.
  assert.equal(await page.locator('#main button[aria-label$="Seite"]').count(), 0, 'page controls appeared: extend this test')

  // Real clicks prove that the control is reachable.
  const select = page.locator(`#main button[aria-label="${all[0]} auswählen"]`)
  await select.click()
  assert.equal(await select.getAttribute('aria-pressed'), 'true')
  await select.click()
  assert.equal(await select.getAttribute('aria-pressed'), 'false')
  await page.locator('#main [role=toolbar]').waitFor({ state: 'detached' })

  await page.evaluate(() => window.__t.scrollToEnd())
  const last = page.locator(ARTIST).last()
  assert.equal((await last.textContent()).trim(), all.at(-1), 'last row after scrolling')
  assert(await last.evaluate((el) => {
    const r = el.getBoundingClientRect()
    return r.bottom > 0 && r.top < innerHeight
  }), 'last row is not visible at the end of the list')
  await page.evaluate(() => window.__t.scroller().scrollTo({ top: 0, behavior: 'instant' }))

  // The first row proves the order; selecting everything reveals the filtered
  // total without counting DOM rows.
  for (const [control, value, reset, names] of [
    [SEARCH, 'ÄRZTE', '', all.filter((n) => n.startsWith('Ärzte'))],
    [SEARCH, 'gleicher', '', all.filter((n) => n === 'Gleicher Name')],
    ['Nach Status filtern', 'failed', 'all', expected(subscriptions, (s) => s.last_sync_status === 'failed')],
    ['Nach Zustand filtern', 'disabled', 'all', expected(subscriptions, (s) => !s.enabled)],
    ['Nach automatischen Downloads filtern', 'off', 'all', expected(subscriptions, (s) => !s.auto_download)],
    ['Nach Provider filtern', 'youtube', 'all', expected(subscriptions, (s) => s.provider === 'youtube')],
    ['Sortierung', 'name_desc', 'name_asc', all.toReversed()],
  ]) {
    await change(page, control, value, names)
    await toggleAll(page, `${names.length} von ${names.length} `)
    await page.locator('#main [role=toolbar] button', { hasText: 'Auswahl aufheben' }).click()
    await change(page, control, reset, all)
  }

  await page.locator(`#main [aria-label="${SEARCH}"]`).fill('kein Treffer')
  await page.getByText('Keine passenden Abonnements').waitFor()
  await page.getByRole('button', { name: 'Filter zurücksetzen', exact: true }).click()
  await first.waitFor()
  assert.equal((await first.textContent()).trim(), all[0], 'first row after resetting the filters')
  await page.finish()
}

/** A plain user reads the list but gets no controls. */
async function checkReader(browser, fixture) {
  const page = await open(browser, fixture, 'user')
  await page.locator(ARTIST).first().waitFor()
  for (const name of ['Alle auswählen', 'Importieren', 'Pausieren', 'Jetzt prüfen']) {
    assert.equal(await page.locator('#main button', { hasText: name }).count(), 0, `user sees "${name}"`)
    assert.equal(await page.locator(`#main button[aria-label="${name}"]`).count(), 0, `user sees "${name}"`)
  }
  await page.finish()
}

async function openPage(browser, fixture) {
  const context = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    locale: 'de-DE',
    reducedMotion: 'reduce',
    serviceWorkers: 'block',
  })
  const csp = await watchViolations(context, 'subscriptions')
  await context.addInitScript(pageHelpers)
  const page = await context.newPage()
  const foreign = []
  const errors = []
  page.on('request', (request) => {
    const url = request.url()
    if (!url.startsWith(fixture.origin + '/') && !/^(data|blob):/.test(url)) foreign.push(url)
  })
  page.on('pageerror', (error) => errors.push(error.message))
  page.finish = async () => {
    csp.assertNone()
    assert.deepEqual(foreign, [], 'requests outside the fixture')
    assert.deepEqual(errors, [], 'uncaught page errors')
    assert.deepEqual(fixture.state.unexpected, [], 'API routes missing from the fixture')
    assert.equal(await page.evaluate(() => window.__played), 0, 'media playback started')
    await context.close()
  }
  return page
}

const median = (values) => values.toSorted((a, b) => a - b)[Math.floor((values.length - 1) / 2)]
const round = (value) => Math.round(value * 10) / 10

const fixture = await startFixture(root)
// Every other host fails to resolve, so nothing can leave this machine.
const browser = await chromium.launch({
  args: ['--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1', '--mute-audio'],
})
try {
  await checkReader(browser, fixture)
  await checkBehaviour(browser, fixture)
  console.log('PASS: behaviour')
  const results = []
  for (let i = 0; i < runs; i++) results.push(await measureRun(browser, fixture))
  const metrics = Object.fromEntries(Object.keys(results[0].metrics).map((name) => {
    const values = results.map((r) => r.metrics[name])
    return [name, { median: round(median(values)), min: round(Math.min(...values)), max: round(Math.max(...values)) }]
  }))
  const report = {
    subscriptions: COUNT,
    runs,
    environment: { browser: `Chromium ${browser.version()} headless`, viewport: '1440x900', cpu: os.cpus()[0].model, platform: `${os.platform()} ${os.arch()}`, load_average: round(os.loadavg()[0]), cores: os.cpus().length },
    list_pages: results[0].pages,
    list_concurrency: results[0].listConcurrency,
    metrics,
  }
  console.table(metrics)
  console.log(`List pages (at most ${report.list_concurrency} at once):`, report.list_pages.join(' '))
  if (args.output) fs.writeFileSync(args.output, JSON.stringify(report, null, 2) + '\n')
  if (baseline) {
    const regressions = compare(baseline, report)
    assert.deepEqual(regressions, [], 'regressions against the baseline')
  }
  console.log('PASS: subscriptions UI')
} finally {
  await browser.close()
  await fixture.close()
}
