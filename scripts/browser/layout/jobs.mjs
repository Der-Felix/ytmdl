import assert from 'node:assert/strict'

export async function check(page) {
  const admin = { id: 'offline-user', username: 'qualification', role: 'admin', enabled: true }
  const summary = {
    total_jobs: 2, active_jobs: 1, failed_jobs: 1, queued_jobs: 0, paused_jobs: 0, done_jobs: 0,
    active_items: 1, remaining_items: 4, retry_wait_items: 0, throughput_items_per_hour: 60,
    eta_text: 'Noch etwa 4 Min.', eta_confidence: 'medium', storage_healthy: true, current: [], next: [],
  }
  const jobs = ['Nordlicht', 'Zeitlos'].map((label, i) => ({
    id: 'job-' + i, status: i ? 'failed' : 'downloading', type: 'artist', label, priority: 'normal',
    options: {}, total: 10, completed: i ? 9 : 6, skipped: 0, failed: i,
  }))
  const data = (body, meta) => route => route.fulfill({ json: { data: body, meta } })
  await page.route('**/api/v1/auth/status', data({ setup_required: false, authenticated: true, user: admin }))
  await page.route('**/api/v1/auth/me', data(admin))
  await page.route('**/api/v1/jobs/summary', data(summary))
  await page.route(/\/api\/v1\/jobs(\?|$)/, data(jobs, { total: 2, limit: 20, offset: 0 }))
  for (const width of [390, 320, 360, 768, 1440]) {
    await page.setViewportSize({ width, height: width === 320 ? 568 : 844 })
    await page.goto('/downloads')
    const first = page.getByRole('heading', { name: jobs[0].label })
    await first.waitFor()
    assert.equal(await page.getByRole('heading', { name: 'Deine Aufträge', exact: true }).count(), 1)
    await page.getByText(summary.eta_text).waitFor()
    await page.evaluate(() => document.fonts.ready)
    const details = page.getByText('Durchsatz', { exact: true })
    if (width < 1024) {
      const job = await first.boundingBox()
      const player = await page.locator('[data-slot="mini-player"]').boundingBox()
      assert(job.y + job.height <= player.y, 'Erster Auftrag verdeckt bei ' + width + ' px')
      assert.equal(await details.isVisible(), false)
      const toggle = page.getByRole('button', { name: 'Details zu den Aufträgen' })
      await toggle.click()
      await details.waitFor()
      await toggle.click()
      await page.getByRole('button', { name: 'Verwalten', exact: true }).click()
    } else {
      await details.waitFor()
    }
    await page.getByRole('button', { name: 'Verlauf bereinigen', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: 'Auftragsverlauf bereinigen' })
    await dialog.waitFor()
    await page.keyboard.press('Escape')
    await dialog.waitFor({ state: 'hidden' })
  }

  // The provider probe and each error concern a single track, even for
  // an artist request containing several tracks.
  const failed = jobs.map((job, i) => ({
    ...job, status: 'failed', failed: 1, completed: 9,
    error_code: i === 0 ? 'DOWNLOAD_FAILED' : 'TRACK_TIMEOUT',
  }))
  await page.route(/\/api\/v1\/jobs(\?|$)/, data(failed, { total: 2, limit: 20, offset: 0 }))
  await page.route('**/api/v1/jobs/summary', data({
    ...summary, active_jobs: 0, failed_jobs: 2, active_items: 0, remaining_items: 0,
    eta_confidence: 'provider_paused',
    provider_pauses: [{ provider: 'youtube', reason_code: 'SESSION_BOT_CHALLENGE', phase: 'probing' }],
  }))
  await page.goto('/downloads')
  await page.getByRole('heading', { name: jobs[0].label }).waitFor()
  await page.getByText('YouTube wird erneut geprüft', { exact: true }).waitFor()
  assert.equal(await page.getByText('Titel konnte nicht heruntergeladen werden', { exact: true }).count(), 1)
  assert.equal(await page.getByText('Zeitlimit für diesen Titel überschritten', { exact: true }).count(), 1)
  assert.match(await page.locator('main').innerText(), /prüft gerade an einem einzelnen Titel/)
}
