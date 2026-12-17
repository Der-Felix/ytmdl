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

  const admin = { id: 'offline-user', username: 'qualification', role: 'admin', enabled: true }
  const data = body => route => route.fulfill({ json: { data: body } })
  await page.route('**/api/v1/auth/status', data({ setup_required: false, authenticated: true, user: admin }))
  await page.route('**/api/v1/auth/me', data(admin))
  await page.route('**/api/v1/jobs/summary', data({
    total_jobs: 1, active_jobs: 1, active_items: 0, queued_jobs: 0, failed_jobs: 0,
    paused_jobs: 0, done_jobs: 0, remaining_items: 0, retry_wait_items: 0, storage_healthy: true,
    current: [], next: [],
  }))
  const album = {
    id: 'album-job', type: 'release', label: 'Nachtfahrt', status: 'resolving_releases',
    priority: 'normal', options: {}, total: 0, completed: 0, skipped: 0, failed: 0,
  }
  await page.route(/\/api\/v1\/jobs(\?|$)/, route => route.fulfill({
    json: { data: [album], meta: { total: 1, limit: 20, offset: 0 } },
  }))
  await page.goto('/downloads')
  const card = page.getByRole('article').filter({ has: page.getByRole('heading', { name: album.label }) })
  await card.waitFor()
  assert.equal(await card.getByText('Album', { exact: true }).count(), 1)
  assert.match(await card.innerText(), /Alben werden aufgelöst/)
}
