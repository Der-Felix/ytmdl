import assert from 'node:assert/strict'

// Let the browser resolve OKLCH and composite alpha before computing WCAG
// contrast. A translucent accent used as text should fail this check.
function contrast(element) {
  const panel = element.closest('[data-testid="library-search-flyout"]')
  const ctx = document.createElement('canvas').getContext('2d', { willReadFrequently: true })
  function luminance(color) {
    ctx.fillStyle = color
    ctx.fillRect(0, 0, 1, 1)
    const [r, g, b] = Array.from(ctx.getImageData(0, 0, 1, 1).data, byte => {
      const c = byte / 255
      return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4
    })
    return 0.2126 * r + 0.7152 * g + 0.0722 * b
  }
  luminance(getComputedStyle(document.documentElement).getPropertyValue('--card'))
  const background = luminance(getComputedStyle(panel).backgroundColor)
  const text = luminance(getComputedStyle(element).color)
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
  for (const width of [320, 360, 390, 768]) {
    await page.setViewportSize({ width, height: 844 })
    assert(await title.evaluate(contrast) >= 4.5, 'Kontrast des aktiven Titels bei ' + width + ' px')
    assert(await all.evaluate(contrast) >= 4.5, 'Kontrast der Ergebnisaktion bei ' + width + ' px')
    assert.equal(await title.getAttribute('aria-current'), 'true')
  }
}
