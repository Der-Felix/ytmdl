import assert from 'node:assert/strict'

export async function check(page) {
  const longTitle = 'Nachtfahrt durch die schlafende Stadt – Mitternachtsedition'
  await page.route('**/stream*', route => route.fulfill({ status: 404 }))
  for (const large of [false, true]) {
    if (large) {
      // Seed a long title on a static page, before the application restores
      // the queue. Skip the default fixture seed on the next navigation.
      await page.goto('/logo-mark.png')
      await page.evaluate(title => {
        const key = Object.keys(localStorage).find(k => k.startsWith('ytmdl.player.v2.') && k.endsWith('.state'))
        const state = JSON.parse(localStorage.getItem(key))
        state.queue[0].title = title
        localStorage.setItem(key, JSON.stringify(state))
      }, longTitle)
    }
    await page.goto(large ? '/listen?empty-player' : '/listen')
    const text = page.locator('[data-slot="toast-description"]').first()
    await text.waitFor()
    if (large) {
      assert((await text.innerText()).includes(longTitle))
      await page.evaluate(() => {
        document.documentElement.style.fontSize = '125%'
        for (const el of document.querySelectorAll('[data-slot="toast-description"], [data-slot="toast-title"]')) {
          el.style.fontSize = '1rem'
        }
      })
    }
    await page.evaluate(() => document.fonts.ready)
    for (const width of [320, 360, 390]) {
      await page.setViewportSize({ width, height: width === 320 ? 568 : 844 })
      const bounds = await text.evaluate(description => {
        const retry = description.closest('[data-slot="toast"]').querySelector('button[data-slot="toast-action"]')
        const message = description.getBoundingClientRect()
        const action = retry.getBoundingClientRect()
        return { label: retry.innerText, width: message.width, gap: action.top - message.bottom,
          left: action.left, right: action.right }
      })
      assert(bounds.width >= width / 2, 'Fehlertext zu schmal bei ' + width + ' px')
      assert.equal(bounds.label, 'Erneut versuchen')
      assert(bounds.gap >= -1, 'Aktion muss unter dem Text liegen')
      assert(bounds.left >= 0 && bounds.right <= width, 'Aktion am rechten Rand abgeschnitten')
    }
  }
}
