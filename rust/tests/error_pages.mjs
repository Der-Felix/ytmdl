// node rust/tests/error_pages.mjs <web build> [screenshot folder]
// Error pages and startup failures with synthetic answers. Loopback only, nothing plays.
import assert from 'node:assert/strict'
import fs from 'node:fs'
import http from 'node:http'
import path from 'node:path'
import { securityHeaders, watchViolations } from '../../scripts/browser/csp.mjs'
import { engine, launch } from './browser.mjs'

const root = path.resolve(process.argv[2] ?? 'rust/web/dist')
const shots = process.argv[3]
assert(fs.existsSync(path.join(root, 'index.html')), `no index.html in ${root}`)
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.wasm': 'application/wasm' }
const SECRET = 'postgres://user:secret@db/ytmdl'
const signedOut = { data: { setup_required: false, authenticated: false } }
const signedIn = { data: { setup_required: false, authenticated: true, user: { id: 'u', username: 'synthetic', role: 'user', enabled: true } } }
// `status` answers /auth/status, `block` names a file that is missing from the build.
const server = {}
const web = http.createServer((req, res) => {
  const { pathname } = new URL(req.url, 'http://localhost')
  for (const [name, value] of Object.entries(securityHeaders(pathname))) res.setHeader(name, value)
  const json = (data, status = 200) => {
    res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' })
    res.end(JSON.stringify(data))
  }
  if (pathname === '/api/v1/auth/status') return server.status(res, json)
  if (pathname.startsWith('/api/')) return json({ data: [] })
  if (server.block && pathname.endsWith(server.block)) return res.writeHead(404).end()
  let file = path.resolve(root, '.' + pathname)
  if (!file.startsWith(root + path.sep) || !fs.existsSync(file) || !fs.statSync(file).isFile()) file = path.join(root, 'index.html')
  res.writeHead(200, { 'Content-Type': MIME[path.extname(file)] ?? 'application/octet-stream', 'Cache-Control': 'no-store' })
  fs.createReadStream(file).pipe(res)
})
await new Promise((resolve) => web.listen(0, '127.0.0.1', resolve))
const origin = `http://127.0.0.1:${web.address().port}`
const browser = await launch()

/** Runs one case in its own context, without CSP violations or started playback. */
async function check(name, options, run) {
  Object.assign(server, { status: (_res, json) => json(signedOut), block: '' })
  const context = await browser.newContext({ locale: 'de-DE', serviceWorkers: 'block', ...options })
  try {
    const csp = await watchViolations(context, name)
    const page = await context.newPage()
    page.setDefaultTimeout(12_000)
    await run(page, context)
    csp.assertNone()
    console.log('ok', name)
  } catch (error) {
    error.message = `${name}: ${error.message}`
    throw error
  } finally {
    await context.close()
  }
}
const title = (page, text) => page.locator('.fault h1', { hasText: text }).waitFor()
const fits = async (page, name) =>
  assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${name} is wider than the window`)
const shot = (page, name) => shots && page.screenshot({ path: path.join(shots, name + '.png'), fullPage: true })

try {
  const PAGES = {
    400: 'Ungültige Anfrage', 401: 'Bitte melde dich an', 403: 'Kein Zugriff', 404: 'Nicht gefunden', 405: 'Aktion nicht möglich',
    408: 'Zeit abgelaufen', 409: 'Zwischenzeitlich geändert', 410: 'Nicht mehr verfügbar', 413: 'Datei ist zu groß',
    415: 'Dateityp nicht unterstützt', 422: 'Nicht verarbeitbar', 429: 'Zu viele Anfragen', 500: 'Fehler auf dem Server',
    502: 'Server antwortet nicht richtig', 503: 'Gerade nicht verfügbar', 504: 'Antwort dauert zu lange', 507: 'Speicher ist voll',
    418: 'Das hat nicht geklappt',
  }
  await check('status pages', { viewport: { width: 320, height: 640 } }, async (page) => {
    for (const [status, text] of Object.entries(PAGES)) {
      await page.goto(`${origin}/error/${status}`)
      await title(page, text)
      await fits(page, status)
      assert.equal(await page.locator('.fault-kicker').innerText().then((t) => t.toUpperCase()), 'FEHLER ' + status)
      assert(await page.evaluate(() => document.activeElement === document.querySelector('.fault h1')), `${status}: focus stayed elsewhere`)
    }
    await shot(page, 'status-320')
    await page.goto(origin + '/error/401')
    await page.getByRole('link', { name: 'Anmelden' }).click()
    await page.locator('input[name=password]').waitFor()
    await page.goBack()
    await page.getByRole('button', { name: 'Zurück' }).waitFor()
  })
  await check('unknown address', { viewport: { width: 1280, height: 860 } }, async (page) => {
    server.status = (_res, json) => json(signedIn)
    await page.goto(origin + '/gibt/es/nicht')
    await title(page, 'Seite nicht gefunden')
    assert.equal(await page.title(), 'Seite nicht gefunden · YTMDL')
    await page.locator('nav a[href="/listen"]').waitFor()
    await shot(page, 'unknown')
  })
  await check('failed session', { viewport: { width: 1280, height: 860 } }, async (page) => {
    const cases = [
      [(_res, json) => json({ error: { code: 'INTERNAL_ERROR', message: SECRET, request_id: 'req-1' } }, 500), 'Fehler auf dem Server'],
      [(_res, json) => json({ error: { code: 'SHUTTING_DOWN', message: 'The server is shutting down.' } }, 503), 'Server startet neu'],
      [(res) => res.writeHead(502, { 'Content-Type': 'text/html' }).end('<h1>Bad Gateway</h1>'), 'Server antwortet nicht richtig'],
      [(res) => res.writeHead(200, { 'Content-Type': 'text/html' }).end('<h1>WLAN</h1>'), 'Unerwartete Antwort'],
      [(res) => res.destroy(), 'Server nicht erreichbar'],
    ]
    for (const [answer, text] of cases) {
      server.status = answer
      await page.goto(origin + '/library')
      await title(page, text)
      const shown = await page.locator('body').innerText()
      assert(!/secret|shutting|Gateway|WLAN<|[{}]/.test(shown), `${text}: raw answer on the page`)
    }
    await shot(page, 'unreachable')
    server.status = (_res, json) => json({ error: { code: 'INTERNAL_ERROR', message: SECRET, request_id: 'req-1' } }, 500)
    await page.getByRole('button', { name: 'Erneut versuchen' }).click()
    await title(page, 'Fehler auf dem Server')
    await page.getByText('Technische Details').click()
    await page.getByText('req-1').waitFor()
    server.status = (_res, json) => json(signedOut)
    await page.getByRole('button', { name: 'Erneut versuchen' }).click()
    await page.locator('input[name=password]').waitFor()
  })
  await check('offline and back', {}, async (page, context) => {
    server.status = (_res, json) => json({}, 503)
    await page.goto(origin + '/library')
    await title(page, PAGES[503])
    await context.setOffline(true)
    await page.getByRole('button', { name: 'Erneut versuchen' }).click()
    await title(page, 'Du bist offline')
    await shot(page, 'offline')
    server.status = (_res, json) => json(signedOut)
    await context.setOffline(false)
    await page.locator('input[name=password]').waitFor()
  })
  await check('reduced motion', { reducedMotion: 'reduce' }, async (page) => {
    const moving = () => page.evaluate(() => document.getAnimations().filter((a) => a.effect.target.closest('.fault')).length)
    await page.goto(origin + '/error/500')
    await title(page, PAGES[500])
    assert.equal(await moving(), 0)
    await page.emulateMedia({ reducedMotion: 'no-preference' })
    assert(await moving() > 0)
  })
  for (const [file, text] of [['.wasm', 'YTMDL konnte nicht geladen werden'], ['/ytmdl.js', 'YTMDL konnte nicht geladen werden']]) {
    await check('startup without ' + file, { viewport: { width: 390, height: 780 } }, async (page) => {
      server.block = file
      await page.goto(origin + '/library')
      await title(page, text)
      await fits(page, file)
      assert.equal(await page.locator('.fault-art').count(), 1)
      if (file === '.wasm') await shot(page, 'startup-390')
      server.block = ''
      await page.getByRole('link', { name: 'Neu laden' }).click()
      await page.locator('input[name=password]').waitFor()
      assert.equal(await page.locator('#boot').count(), 0)
    })
  }
  await check('startup without start.js', {}, async (page) => {
    server.block = '/start.js'
    await page.goto(origin + '/')
    assert(await page.locator('#boot').isHidden(), 'shown while loading')
    await page.evaluate(() => document.getElementById('boot').getAnimations()[0].finish())
    await page.getByText('YTMDL ist noch nicht bereit').waitFor()
  })
  await check('browser without WebAssembly', {}, async (page, context) => {
    await context.addInitScript(() => delete globalThis.WebAssembly)
    await page.goto(origin + '/')
    await title(page, 'Dieser Browser kann YTMDL nicht ausführen')
  })
  await check('crash while running', {}, async (page) => {
    await page.goto(origin + '/')
    await page.locator('input[name=password]').waitFor()
    await page.evaluate(() => dispatchEvent(new ErrorEvent('error', { error: new Error('not a trap') })))
    assert.equal(await page.locator('.fault').count(), 0)
    await page.evaluate(() => dispatchEvent(new ErrorEvent('error', { error: new WebAssembly.RuntimeError('unreachable') })))
    await title(page, 'YTMDL wurde unerwartet beendet')
  })
  await check('without JavaScript', { javaScriptEnabled: false }, async (page) => {
    await page.goto(origin + '/')
    // Playwright's text search skips noscript elements.
    assert.match(await page.locator('#boot').innerText(), /YTMDL braucht JavaScript und WebAssembly/)
    assert(await page.locator('#boot .scripted').isHidden())
  })
  console.log('Error pages passed:', engine)
} finally {
  await browser.close()
  web.close()
}
