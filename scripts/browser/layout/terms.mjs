import assert from 'node:assert/strict'

export async function check(page) {
  await page.goto('/player?tab=queue')
  const tabs = page.getByRole('tablist', { name: 'Player-Bereiche' })
  const selected = tabs.getByRole('tab', { selected: true })
  await selected.waitFor()
  await page.evaluate(() => document.fonts.ready)
  assert.match(await selected.innerText(), /^Warteschlange/)
  for (const width of [320, 360, 390, 640, 768, 1024, 1440]) {
    await page.setViewportSize({ width, height: 844 })
    assert.equal(await tabs.getByRole('tab').count(), 4)
    for (const tab of await tabs.getByRole('tab').all()) {
      assert(await tab.evaluate(el => {
        const outer = el.getBoundingClientRect()
        const text = el.querySelector('span').getBoundingClientRect()
        return text.left >= outer.left && text.right <= outer.right && el.scrollWidth <= el.clientWidth + 1
      }), 'Beschriftung ragt aus dem Reiter bei ' + width + ' px')
    }
    assert(await tabs.evaluate(el => el.scrollWidth <= el.clientWidth + 1))
  }
  await page.route('**/lyrics*', route => route.fulfill({ json: { data: null } }))
  await tabs.getByRole('tab', { name: 'Songtext' }).click()
  await page.getByText('Kein Songtext verfügbar', { exact: true }).waitFor()
  const panel = await page.getByRole('tabpanel').innerText()
  assert.match(panel, /Für diesen Titel gibt es in der Bibliothek noch keinen Songtext/)
  assert.doesNotMatch(panel, /Lyrics|Liedtext/i)
  await page.goto('/listen')
  const mini = page.locator('[data-slot="mini-player"]')
  const open = mini.getByRole('button', { name: 'Warteschlange öffnen', exact: true })
  await open.click()
  await page.getByRole('heading', { name: 'Warteschlange', exact: true }).waitFor()
}
