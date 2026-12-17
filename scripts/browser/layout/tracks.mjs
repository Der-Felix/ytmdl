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
    if (await table.getByRole('combobox', { name: 'Titel sortieren nach' }).isVisible()) {
      await checkColumns(table, 'Künstler')
    }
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

  await page.route('**/api/v1/library/artists/artist-columns', route => route.fulfill({
    json: { data: {
      artist: { id: 'artist-columns', name: 'Nordlicht' }, tracks: songs, releases: [],
      track_count: songs.length, release_count: 0, total_size_bytes: 0, subscribed: false,
    } },
  }))
  await page.route('**/api/v1/library/artists/artist-columns/top-tracks*', route => route.fulfill({ json: { data: [] } }))
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('/library/artists/artist-columns')
  await first.waitFor()
  await checkColumns(table, 'Album')
}

async function checkColumns(table, metadata) {
  const expected = ['Auswahl', 'Titelnummer und Wiedergabe', 'Titel', metadata, 'Dauer', 'Aktionen']
  const headers = table.getByRole('columnheader')
  assert.equal(await headers.count(), expected.length)
  for (const [index, name] of expected.entries()) {
    const heading = table.getByRole('columnheader', { name, exact: true })
    assert.equal(await heading.count(), 1)
    const id = await heading.getAttribute('id')
    assert(id && await heading.evaluate(el => document.getElementById(el.id) === el))
    for (const row of await table.locator('[data-track-row]').all()) {
      const cells = row.getByRole('cell')
      assert.equal(await cells.count(), expected.length)
      assert.equal(await cells.nth(index).getAttribute('headers'), id)
    }
  }
  assert.equal(await headers.getByRole('button', { name: /Künstler|Album|Dauer|#/ }).count(), 0)
}
