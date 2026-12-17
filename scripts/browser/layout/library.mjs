import assert from 'node:assert/strict'

export async function check(page) {
  const releases = ['Nachtfahrt', 'Zeitlos', 'Fernweh', 'Horizont'].map((title, i) => ({
    id: 'release-' + i, title, album_artist: 'Nordlicht', artists: ['Nordlicht'],
    release_type: 'album', year: 2026, track_count_in_library: 12,
  }))
  const data = (body) => route => route.fulfill({ json: { data: body } })
  await page.route('**/library/index/releases*', data({ total: releases.length, step: 1000, positions: [], letters: [] }))
  await page.route('**/library/releases?*', data(releases))
  await page.route('**/library/stats*', data({ total_artists: 5, total_releases: 4, total_tracks: 48, total_bytes: 40960000 }))
  await page.route('**/library/genres*', data(['Pop', 'Jazz']))
  for (const width of [390, 320, 360, 768]) {
    await page.setViewportSize({ width, height: width === 320 ? 568 : 844 })
    await page.goto('/library')
    const album = page.locator('.panel').filter({ has: page.getByRole('link', { name: 'Nachtfahrt' }) }).first()
    await album.waitFor()
    await page.evaluate(() => document.fonts.ready)
    const cover = await album.locator('img').first().boundingBox()
    const player = await page.locator('[data-slot="mini-player"]').boundingBox()
    assert(cover.y + Math.min(100, cover.height) < player.y, 'Album vom Player verdeckt bei ' + width + ' px')
    for (const name of ['Alben (4)', 'Titel (48)', 'Künstler (5)']) {
      const tab = await page.getByRole('button', { name, exact: true }).first().boundingBox()
      const button = page.getByRole('button', { name, exact: true }).first()
      assert((await button.innerText()).includes(name.match(/\d+/)[0]), 'Anzahl fehlt im Reiter')
      assert(tab.x >= 0 && tab.x + tab.width <= width)
    }
    const filter = page.getByRole('button', { name: 'Filter und Sortierung' })
    await filter.click()
    await page.getByRole('combobox', { name: 'Genre' }).waitFor()
    await page.getByRole('combobox', { name: 'Sortierung' }).waitFor()
    await filter.click()
    assert.equal(await filter.getAttribute('aria-expanded'), 'false')
    await page.getByText(/Nach Künstler, Album, Titel oder ISRC/).waitFor()
    await filter.click()
    await page.getByRole('combobox', { name: 'Genre' }).selectOption('genre:Pop')
    await page.getByRole('button', { name: 'Album', exact: true }).click()
    await filter.click()
    assert.equal((await filter.innerText()).trim().slice(-1), '2')
    const reset = page.getByRole('button', { name: 'Filter zurücksetzen', exact: true })
    await reset.click()
    await reset.waitFor({ state: 'hidden' })
    assert.equal(await filter.getAttribute('aria-label'), 'Filter und Sortierung')
    const manage = page.getByRole('button', { name: 'Verwalten', exact: true })
    await manage.click()
    for (const name of ['Scan', 'Kompatibilität', 'Songtexte ergänzen', 'Werkzeuge', 'Wartung']) {
      await page.getByRole('button', { name, exact: true }).waitFor()
    }
    await manage.click()
    assert.equal(await manage.getAttribute('aria-expanded'), 'false')
  }
}
