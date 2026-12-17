import assert from 'node:assert/strict'

export async function check(page) {
  await page.route('**/api/v1/jobs/summary', route => route.fulfill({
    json: { data: { active_jobs: 1, queued_jobs: 1, failed_jobs: 0 } },
  }))
  await page.goto('/listen')
  await page.getByText('Zum Player', { exact: true }).first().waitFor()
  await page.evaluate(() => { document.documentElement.style.fontSize = '125%' })
  await page.evaluate(() => document.fonts.ready)
  const logo = page.getByTestId('brand-logo-mobile')
  const areas = page.locator('header nav[aria-label="Bereich"]')
  const player = page.locator('[data-slot="mini-player"]')
  assert.equal(await player.locator('button.mini-transport').count(), 4)
  assert.equal(await page.locator('.resume-actions').count(), 1)
  const title = player.locator('a[title*=" · "]')
  for (const width of [320, 360, 390]) {
    await page.setViewportSize({ width, height: 844 })
    const mark = await logo.boundingBox()
    const menu = await areas.boundingBox()
    const search = await page.getByRole('button', { name: 'Suchen und Befehle' }).boundingBox()
    assert(mark.x + mark.width <= menu.x, 'Logo unter dem Bereichswechsel bei ' + width + ' px')
    assert(menu.x + menu.width <= search.x, 'Suche unter dem Bereichswechsel')
    assert((await title.boundingBox()).width >= 45, 'Titel im Mini-Player zu schmal')
    for (const control of await player.getByRole('button').all()) {
      const button = await control.boundingBox()
      assert(button.x >= 0 && button.x + button.width <= width, 'Taste ragt aus dem Mini-Player')
    }
    const shortcuts = page.getByRole('navigation', { name: 'Schnellzugriff' })
    assert(await shortcuts.evaluate(el =>
      [...el.querySelectorAll('span.truncate')].every(label => label.scrollWidth <= label.clientWidth + 1)
    ), 'Beschriftung im Schnellzugriff gekürzt')
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth))
  }
}
