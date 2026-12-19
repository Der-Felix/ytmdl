import assert from 'node:assert/strict'

export async function check(page) {
  await page.goto('/player?tab=queue')
  const panel = page.getByRole('tabpanel')
  const list = panel.getByRole('list', { name: 'Titel in der Warteschlange' })
  const current = list.locator('button[aria-current="true"]')
  await current.waitFor()
  await page.evaluate(() => document.fonts.ready)
  for (const width of [320, 360, 390]) {
    await page.setViewportSize({ width, height: width === 320 ? 568 : 844 })
    assert((await current.boundingBox()).width >= 100, 'Titel in der Warteschlange bei ' + width + ' px')
    assert(await panel.evaluate(el => el.scrollWidth <= el.clientWidth), 'Aktionen sind abgeschnitten')
    const more = list.getByRole('button', { name: /Weitere Aktionen/ }).last()
    await more.click()
    await page.getByRole('menuitem', { name: 'Aus Warteschlange entfernen' }).waitFor()
    await page.keyboard.press('Escape')
  }
}
