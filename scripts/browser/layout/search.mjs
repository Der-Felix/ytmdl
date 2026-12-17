import assert from 'node:assert/strict'

// Let the browser resolve OKLCH and composite alpha before computing WCAG
// contrast. A translucent accent used as text should fail this check.
function contrast(element) {
  const panel = element.closest('[data-testid="library-search-flyout"]')
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true })
  function luminance() {
    const [r, g, b] = Array.from(ctx.getImageData(0, 0, 1, 1).data, byte => {
      const c = byte / 255
      return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
    })
    return 0.2126 * r + 0.7152 * g + 0.0722 * b
  }
  ctx.fillStyle = getComputedStyle(panel).backgroundColor
  ctx.fillRect(0, 0, 1, 1)
  const background = luminance()
  const style = getComputedStyle(element)
  ctx.globalAlpha = Number(style.opacity)
  ctx.fillStyle = style.color
  ctx.fillRect(0, 0, 1, 1)
  const text = luminance()
  return (Math.max(text, background) + 0.05) / (Math.min(text, background) + 0.05)
}

export async function check(page, tracks) {
  await page.route('**/library/search?*', route => route.fulfill({
    json: { data: { tracks, artists: [], releases: [] } },
  }))
  await page.route('**/library/index/releases*', route => route.fulfill({
    json: { data: { total: 0, positions: [], letters: [] } },
  }))
  await page.goto('/library')
  await page.getByLabel('Bibliothek durchsuchen', { exact: true }).fill('Offline')
  const results = page.getByTestId('library-search-flyout')
  const title = results.getByText(tracks[0].title, { exact: true })
  const all = results.getByRole('button', { name: /Alle Ergebnisse/ })
  await title.waitFor()
  // A deliberately translucent white probe on black must not score 21:1.
  const probe = await results.evaluateHandle(panel => {
    const backdrop = document.createElement('div')
    backdrop.dataset.testid = 'library-search-flyout'
    backdrop.style.backgroundColor = 'black'
    const sample = document.createElement('span')
    sample.style.color = 'rgb(255 255 255 / 50%)'
    sample.style.opacity = '0.5'
    backdrop.append(sample)
    panel.after(backdrop)
    return sample
  })
  const ratio = await probe.evaluate(contrast)
  await probe.evaluate(sample => sample.parentElement.remove())
  assert(ratio > 1.99 && ratio < 2.06, 'Deckkraft muss im Kontrast enthalten sein')
  for (const width of [320, 360, 390, 768]) {
    await page.setViewportSize({ width, height: 844 })
    assert(await title.evaluate(contrast) >= 4.5, 'Kontrast des aktiven Titels bei ' + width + ' px')
    assert(await all.evaluate(contrast) >= 4.5, 'Kontrast der Ergebnisaktion bei ' + width + ' px')
    assert.equal(await title.getAttribute('aria-current'), 'true')
  }
}
