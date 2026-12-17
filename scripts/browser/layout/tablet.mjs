import assert from 'node:assert/strict'

export async function check(page) {
  const mixes = ['Dein Mix 1', 'In Dauerschleife', 'Dein Abend-Mix', 'Deine Favoriten'].map((title, i) => ({
    id: 'mix-' + i, title, kind: 'genre', genre: 'Elektronisch',
    description: 'Musik für den Abend', track_count: 12, cover_release_ids: [], cover_track_ids: [],
  }))
  await page.route('**/library/mixes*', route => route.fulfill({ json: { data: mixes } }))
  await page.route('**/jobs/summary*', route => route.fulfill({
    json: { data: { active_jobs: 1, queued_jobs: 1, failed_jobs: 0 } },
  }))
  for (const path of ['/listen', '/mixes']) {
    await page.goto(path)
    const player = page.locator('[data-slot="mini-player"]')
    const title = player.locator('a[title*=" · "]')
    await title.waitFor()
    await page.locator('article').first().waitFor()
    await page.evaluate(() => document.fonts.ready)
    for (const width of [768, 820, 640, 1024, 1440, 320, 390]) {
      await page.setViewportSize({ width, height: 900 })
      if (width >= 640) {
        const heart = player.getByRole('button', { name: /Favoriten/ })
        assert(await heart.isVisible(), 'Favoriten fehlen bei ' + width + ' px')
        const bounds = await heart.boundingBox()
        assert(bounds.x + bounds.width <= (await player.getByRole('button', { name: 'Vorheriger Titel' }).boundingBox()).x)
        assert((await title.boundingBox()).width >= 90, 'Titel im Mini-Player zu schmal bei ' + width + ' px')
      } else {
        const logo = await page.getByTestId('brand-logo-mobile').boundingBox()
        const areas = await page.locator('header nav[aria-label="Bereich"]').boundingBox()
        assert(logo.x + logo.width <= areas.x, 'Logo wird vom Bereichswechsel verdeckt')
      }
      const cards = page.locator('article:visible')
      assert(await cards.count() >= 2)
      for (const card of await cards.all()) {
        const bounds = await card.boundingBox()
        const action = await card.getByRole('button', { name: /abspielen/ }).boundingBox()
        assert(action.x + action.width <= bounds.x + bounds.width, 'Aktion außerhalb der Karte')
        assert(await card.locator('h3').evaluate(h => h.scrollWidth <= h.clientWidth), 'Mixtitel abgeschnitten')
      }
    }
  }
}
