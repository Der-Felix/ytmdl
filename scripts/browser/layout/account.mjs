import assert from 'node:assert/strict'

export async function check(page) {
  const account = page.getByRole('button', { name: 'Abmelden', exact: true })
  const player = page.locator('[data-slot="mini-player"]')
  for (const loaded of [false, true]) {
    await page.goto(loaded ? '/listen' : '/listen?empty-player')
    await account.waitFor()
    await player.waitFor({ state: loaded ? 'visible' : 'detached' })
    await page.evaluate(() => document.fonts.ready)
    for (const width of [768, 820, 1024, 1440]) {
      await page.setViewportSize({ width, height: 768 })
      await account.focus()
      const reachable = await account.evaluate(button => {
        const r = button.getBoundingClientRect()
        const hit = document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)
        return button === document.activeElement && button.contains(hit)
      })
      assert(reachable, 'Abmelden ist bei ' + width + ' px verdeckt')
    }
  }
}
