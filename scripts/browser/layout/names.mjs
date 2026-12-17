import assert from 'node:assert/strict'

export async function check(page) {
  await page.route('**/api/v1/health*', route =>
    route.fulfill({ json: { data: { status: 'ok', checks: {} } } }))
  const field = page.getByRole('searchbox')
  for (const width of [320, 390, 768, 1440]) {
    await page.setViewportSize({ width, height: 844 })
    await page.goto('/search')
    await field.waitFor()
    assert.equal(await page.getByRole('searchbox', { name: 'Name oder Link – Künstler, Album oder URL suchen', exact: true }).count(), 1)
    await page.evaluate(() => document.fonts.ready)
    const nav = page.getByRole('navigation', { name: width < 768 ? 'Schnellzugriff' : 'Hauptnavigation' })
    assert.match(await nav.locator('a[href="/downloads"]').innerText(), /Downloads/)
    const home = nav.locator('a[href="/search"]')
    const search = nav.locator('a[href="/discover"]')
    assert.equal((await home.innerText()).trim(), 'Übersicht')
    assert.equal((await search.innerText()).trim(), 'Suche')
    assert.equal(await home.getAttribute('aria-current'), 'page')
    await page.getByRole('heading', { name: 'Übersicht', exact: true }).waitFor()
    const subscriptions = nav.locator('a[href="/subscriptions"]')
    assert.equal((await subscriptions.innerText()).trim(), width < 768 ? 'Abos' : 'Abonnements')
    for (const entry of [home, search, subscriptions]) {
      assert(await entry.evaluate(el =>
        [...el.querySelectorAll('span')].every(s => s.scrollWidth <= s.clientWidth + 1)), 'Name gekürzt')
    }
    for (const view of ['Übersicht', 'Suche']) {
      if (view === 'Suche') {
        await search.click()
        await page.getByRole('heading', { name: 'Suche', exact: true }).waitFor()
        await field.blur()
        await search.waitFor()
        assert.equal(await search.getAttribute('aria-current'), 'page')
      }
      assert.equal(await page.getByRole('searchbox', { name: 'Name oder Link – Künstler, Album oder URL suchen', exact: true }).count(), 1)
      assert.equal(await field.getAttribute('placeholder'), 'Name oder Link')
      const fits = await field.evaluate(input => {
        const style = getComputedStyle(input)
        const ctx = document.createElement('canvas').getContext('2d')
        ctx.font = style.font
        return ctx.measureText(input.placeholder).width + parseFloat(style.paddingLeft)
          + parseFloat(style.paddingRight) <= input.clientWidth
      })
      assert(fits, 'Platzhalter abgeschnitten bei ' + width + ' px')
    }
    await page.getByRole('button', { name: 'Suchen und Befehle' }).first().click()
    await page.getByPlaceholder('Titel, Künstler, Ansicht oder Aktion …').fill('Nacht')
    await page.getByRole('option', { name: /Bibliothek durchsuchen.*Nacht/ }).waitFor()
    await page.getByRole('option', { name: /Neue Musik suchen.*Nacht/ }).waitFor()
  }
}
