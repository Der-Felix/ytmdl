// Build docs first, then run node scripts/browser/qualify-docs.mjs from the repository root.
import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import { chromium } from 'playwright'

const site = path.resolve('docs/.vitepress/dist')
const browser = await chromium.launch()
try {
  const page = await browser.newPage({ reducedMotion: 'reduce', serviceWorkers: 'block' })
  await page.route('**/*', route => {
    const url = new URL(route.request().url())
    if (url.origin !== 'http://localhost' || !url.pathname.startsWith('/ytmdl/')) return route.abort()
    const file = path.resolve(site, url.pathname.slice('/ytmdl/'.length) || 'index.html')
    if (!file.startsWith(site + path.sep) || !fs.existsSync(file)) return route.abort()
    return route.fulfill({ path: file })
  })
  await page.goto('http://localhost/ytmdl/')
  const logo = page.locator('.VPHero .image-src')
  const name = page.locator('.VPHero .name')
  const preview = page.locator('.hero-showcase img')
  await page.evaluate(() => document.fonts.ready)
  await logo.evaluate(el => el.decode())
  await preview.evaluate(el => el.decode())
  for (const width of [320, 390, 640, 768]) {
    await page.setViewportSize({ width, height: 844 })
    const image = await logo.boundingBox()
    const wordmark = await name.boundingBox()
    assert(image.y + image.height <= wordmark.y, 'Logo überlappt den Namen bei ' + width + ' px')
    assert(Math.abs(image.x + image.width / 2 - wordmark.x - wordmark.width / 2) <= 1,
      'Logo und Name sind versetzt bei ' + width + ' px')
  }
  assert.match(await preview.getAttribute('src'), /\/listen\.png$/)
  assert.equal(await preview.getAttribute('alt'), 'YTMDL listening page with personal mixes and the mini player')
  console.log('PASS: Dokumentationsstartseite')
} finally {
  await browser.close()
}
