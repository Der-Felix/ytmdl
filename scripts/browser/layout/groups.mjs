import assert from 'node:assert/strict'

export async function check(page) {
  const cases = [
    ['unheard', 'Noch nicht gehört', 'discover'],
    ['rediscover', 'Wiederentdecken', 'rewind'],
    ['on_repeat', 'In Dauerschleife'],
    ['new', 'Neu dabei'],
    ['time_capsule', 'Zeitkapsel', 'rewind'],
    ['genre', 'Dein Mix 1', 'made_for_you'],
    ['genre', 'Jazz', 'discover'],
    ['genre', 'Rock', 'rewind'],
    ['future_mix', 'Überraschung', 'future_group'],
  ]
  const data = cases.map(([kind, title, group], i) => ({
    id: String(i), kind, title, group, description: title, track_count: 12,
    cover_release_ids: [], cover_track_ids: [],
  }))
  await page.route('**/api/v1/library/mixes*', route => route.fulfill({ json: { data } }))
  await page.goto('/mixes')
  await page.locator('article').first().waitFor()
  for (const width of [320, 390, 768, 1440]) {
    await page.setViewportSize({ width, height: 844 })
    assert.deepEqual(await page.locator('main section:has(article) h2').allTextContents(),
      ['Für dich gemacht', 'Entdecken', 'Rückblick', 'Weitere Mixe'])
    for (const [heading, expected] of [
      ['Für dich gemacht', ['Dein Mix 1', 'In Dauerschleife']],
      ['Entdecken', ['Jazz', 'Noch nicht gehört', 'Neu dabei']],
      ['Rückblick', ['Rock', 'Wiederentdecken', 'Zeitkapsel']],
      ['Weitere Mixe', ['Überraschung']],
    ]) {
      const group = page.getByRole('region', { name: heading, exact: true })
      assert.deepEqual(await group.locator('article h3').allTextContents(), expected)
    }
  }
}
