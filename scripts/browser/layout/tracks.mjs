import assert from 'node:assert/strict'

export async function check(page, tracks) {
  const songs = tracks.map((track, i) => ({
    ...track, title: i ? 'Zeitlos' : 'Nachtfahrt durch die schlafende Stadt – Mitternachtsedition',
  }))
  await page.route('**/api/v1/favorites/ids*', route => route.fulfill({ json: { data: songs.map(t => t.id) } }))
  await page.route('**/api/v1/favorites', route => route.fulfill({ json: { data: songs } }))
  await page.goto('/favorites')
  const table = page.getByRole('table')
  const first = table.locator('[data-track-row]').first()
  await first.waitFor()
  await page.evaluate(() => document.fonts.ready)
  for (const width of [320, 360, 390, 768, 1024, 1440]) {
    await page.setViewportSize({ width, height: 844 })
    assert.equal(await table.getAttribute('role'), 'table')
    for (const [selector, role] of [['thead,tbody', 'rowgroup'], ['tr', 'row'], ['th', 'columnheader'], ['td', 'cell']]) {
      const elements = table.locator(selector)
      assert(await elements.count() > 0)
      assert(await elements.evaluateAll((els, name) => els.every(el => el.getAttribute('role') === name), role))
    }
    assert.equal(await table.getByRole('row').count(), songs.length + 1)
    assert((await table.boundingBox()).width <= width - 32, 'Titeltabelle zu breit bei ' + width + ' px')
    assert(await table.evaluate(el => el.parentElement.scrollWidth <= el.parentElement.clientWidth))
    if (width === 320) {
      const by = table.getByRole('combobox', { name: 'Titel sortieren nach' })
      await by.selectOption('track_number')
      await table.getByRole('button', { name: 'Absteigend sortieren' }).click()
      assert.equal(await first.locator('button[title="Zeitlos"]').count(), 1)
      await by.selectOption('title')
    }
    const title = await first.locator('button[title="Nachtfahrt durch die schlafende Stadt – Mitternachtsedition"]').boundingBox()
    assert(title && title.width >= 100, 'Zu wenig Platz für den Titel')
    const more = first.getByRole('button', { name: /Weitere Aktionen/ })
    for (const control of [first.getByRole('checkbox'), first.getByRole('button', { name: /Aus Favoriten entfernen/ }), more]) {
      const bounds = await control.boundingBox()
      assert(bounds && bounds.x >= 0 && bounds.x + bounds.width <= width, 'Aktion außerhalb der Titelzeile')
    }
    await more.click()
    await page.getByRole('menuitem', { name: 'Details anzeigen' }).waitFor()
    await page.keyboard.press('Escape')
  }
}
