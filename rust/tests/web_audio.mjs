// The real player on silent files: decoding, controls, transitions, offline.
// Nothing can be heard: the files are digital silence (checked before the
// start), a zero gain sits in front of every audio output, and page elements are muted.
import { randomBytes } from 'node:crypto'
import { readFileSync } from 'node:fs'
import assert from 'node:assert/strict'
import { engine, gateway, profile } from './browser.mjs'
import { watchViolations } from '../../scripts/browser/csp.mjs'

const { origin, close } = await gateway(Number(process.argv[2]))
const token = readFileSync(0, 'utf8')
const password = randomBytes(24).toString('hex')
const FORMATS = ['mp3', 'flac', 'm4a', 'opus']
const failed = []
const ctx = await profile(process.env.CFFIXED_USER_HOME + '/profile', { locale: 'de-DE', viewport: { width: 1280, height: 800 } })
const step = async (name, run) => {
  try {
    await run()
    console.log('ok  ', engine, name)
  } catch (error) {
    failed.push(name)
    console.log('FAIL', engine, name + ':', error.message.split('\n').slice(0, 6).join(' | '))
  }
}
try {
  const csp = await watchViolations(ctx, 'Rust web audio')
  await ctx.addInitScript(() => {
    const probe = window.__audio = { plays: 0, elements: [], outputs: 0, master: null, context: null, links: new Map() }
    const add = element => { if (!probe.elements.includes(element)) probe.elements.push(element) }
    const { play } = HTMLMediaElement.prototype
    HTMLMediaElement.prototype.play = function () {
      probe.plays++
      add(this)
      if (this.isConnected) {
        probe.beforeMute ??= { muted: this.muted, volume: this.volume }
        this.muted = true
      }
      return play.call(this)
    }
    const { createMediaElementSource } = AudioContext.prototype
    AudioContext.prototype.createMediaElementSource = function (element) {
      add(element)
      return createMediaElementSource.call(this, element)
    }
    const { connect, disconnect } = AudioNode.prototype
    AudioNode.prototype.disconnect = function (...rest) {
      probe.links.delete(this)
      return disconnect.apply(this, rest)
    }
    AudioNode.prototype.connect = function (to, ...rest) {
      probe.links.set(this, to)
      if (!(to instanceof AudioDestinationNode) || !(this.context instanceof AudioContext)) return connect.call(this, to, ...rest)
      const gate = this.context.createGain()
      gate.gain.value = 0
      connect.call(this, gate)
      connect.call(gate, to)
      Object.assign(probe, { master: this, context: this.context, outputs: probe.outputs + 1 })
      return to
    }
  })
  const page = await ctx.newPage()
  page.setDefaultTimeout(15000)
  const errors = [], external = [], streams = []
  page.on('pageerror', error => errors.push(error.message))
  page.on('request', request => {
    const url = new URL(request.url())
    if (url.origin !== origin && !['data:', 'blob:'].includes(url.protocol)) external.push(url.hostname)
  })
  page.on('response', response => {
    if (!response.url().endsWith('/stream')) return
    // Linux WebKit also emits events without an HTTP status during playback.
    // These are not evidence of success. Verify actual byte ranges below.
    if (engine === 'webkit' && response.status() === 0) return
    streams.push(response.status())
  })

  const button = name => page.getByRole('button', { name, exact: true })
  const slider = name => page.getByRole('slider', { name, exact: true })
  // Every element that plays, by the format in its track id.
  const playing = () => page.evaluate(() => window.__audio.elements.filter(e => !e.paused && !e.ended)
    .map(e => ({ format: /tracks\/silent-(\w+)\//.exec(e.src)?.[1], time: e.currentTime, duration: e.duration, rate: e.playbackRate })))
  const only = async (format, after = 0) => {
    let now
    for (const end = Date.now() + 8000; Date.now() < end; await page.waitForTimeout(50)) {
      now = await playing()
      if (now.length === 1 && now[0].format === format && now[0].time > after) return now[0]
    }
    const state = await page.evaluate(() => window.__audio.elements.map(e => [e.src.slice(-25), e.paused, e.currentTime, e.readyState, e.error?.message]))
    assert.fail(`${format} does not play alone past ${after}s: ${JSON.stringify(state)}`)
  }
  const start = async format => {
    await page.getByRole('button', { name: `Stille ${format}`, exact: true }).click()
    return only(format)
  }
  // Opens the drawer of the large player; a second click would close it.
  const panel = async name => {
    if (await button(name).getAttribute('aria-expanded') !== 'true') await button(name).click()
    await page.locator('.player-panel').getByRole('heading', { name, exact: true }).waitFor()
  }
  const plays = () => page.evaluate(() => window.__audio.plays)
  const titles = async () => {
    await page.locator('nav a[href="/library"]').click()
    await page.locator('#main .lib-tab').filter({ hasText: 'Titel' }).click()
    await button('Stille mp3').waitFor()
  }

  await page.goto(origin + '/')
  const fill = (key, value) => page.locator(`input[name="${key}"]`).fill(value)
  await fill('token', token)
  await fill('username', 'local-test')
  await fill('password', password)
  await fill('confirm', password)
  await page.locator('button[type=submit]').click()
  await titles()

  for (const format of FORMATS) await step(`decodes ${format} to silence`, async () => {
    const { seconds, peak } = await page.evaluate(async format => {
      const url = `/api/v1/library/tracks/silent-${format}/stream`
      const full = await fetch(url)
      if (full.status !== 200) throw new Error('full stream status ' + full.status)
      const body = await full.arrayBuffer()
      const part = await fetch(url, { headers: { Range: 'bytes=32-95' }, cache: 'no-store' })
      if (part.status !== 206) throw new Error('range status ' + part.status)
      if (part.headers.get('content-range') !== `bytes 32-95/${body.byteLength}`)
        throw new Error('incorrect Content-Range')
      const bytes = new Uint8Array(await part.arrayBuffer())
      const expected = new Uint8Array(body, 32, 64)
      if (bytes.length !== expected.length || !bytes.every((value, i) => value === expected[i]))
        throw new Error('range does not match full stream')
      const sound = await new OfflineAudioContext(2, 48000, 48000).decodeAudioData(body)
      let peak = 0
      for (let c = 0; c < sound.numberOfChannels; c++) for (const v of sound.getChannelData(c)) peak = Math.max(peak, Math.abs(v))
      return { seconds: sound.duration, peak }
    }, format)
    assert.ok(Math.abs(seconds - 12) < 0.2, 'duration ' + seconds)
    assert.ok(peak < 1e-6, 'peak ' + peak) // -120 dB, far below 16 bit
  })
  await step('queueing does not start playback', async () => {
    await button('Weitere Aktionen für Stille mp3').click()
    await page.getByRole('menuitem', { name: 'Zur Warteschlange hinzufügen' }).click()
    await button('Wiedergabe').waitFor()
    await button('Leiste ausklappen').click()
    await button('Stummschalten').click()
    assert.equal(await plays(), 0)
    assert.equal(await page.evaluate(() => window.__audio.context), null)
  })
  for (const format of FORMATS) await step(`plays ${format}`, async () => {
    const { duration } = await start(format)
    await only(format, 0.5)
    await button('Pause').waitFor()
    const shown = Number(await slider('Fortschritt').getAttribute('max'))
    assert.ok(Math.abs(shown - 12) < 0.2, `shows ${shown}s, browser reports ${duration}s`)
    const state = await page.evaluate(() => [window.__audio.context.state, window.__audio.outputs, navigator.mediaSession?.playbackState])
    assert.deepEqual(state, ['running', 1, 'playing'])
  })
  await step('pause, seek and resume', async () => {
    await start('mp3')
    await button('Pause').click()
    await button('Wiedergabe').waitFor()
    assert.deepEqual(await playing(), [])
    await button('Leiste ausklappen').click()
    await slider('Fortschritt').fill('6')
    await button('Wiedergabe').click()
    const { time } = await only('mp3', 6)
    assert.ok(time < 7.5, 'resumed at ' + time)
  })
  await step('next, previous and shortcuts', async () => {
    await start('mp3')
    await button('Nächster Titel').click()
    await only('flac')
    await button('Vorheriger Titel').click()
    await only('mp3')
    await page.locator('body').evaluate(() => document.activeElement.blur())
    await page.keyboard.press('Space')
    await button('Wiedergabe').waitFor()
    assert.deepEqual(await playing(), [])
  })
  await step('volume and mute reach the output gain', async () => {
    const gain = value => page.waitForFunction(v => Math.abs(window.__audio.master.gain.value - v) < 0.01, value)
    await start('mp3')
    await gain(0)
    const volume = slider('Lautstärke')
    const rail = value => page.waitForFunction(v =>
      document.querySelector('.player-volume input')?.style.getPropertyValue('--fraction') === v, value)
    // The rail reaches to 200 %.
    await volume.fill('0.3')
    await rail('0.15')
    await volume.press('ArrowRight')
    await rail('0.155')
    await volume.press('ArrowLeft')
    await rail('0.15')
    await gain(0.3)
    await button('Stummschalten').click()
    await gain(0)
    await rail('0')
  })
  // Only the graph's settings are read: every sample that runs through it is silent.
  const chain = () => page.evaluate(() => {
    const { links, master, elements } = window.__audio
    const limiter = [...links.values()].find(n => n instanceof DynamicsCompressorNode)
    return {
      boost: Math.max(...[...links.keys()].filter(n => n instanceof GainNode).map(n => n.gain.value)),
      master: master.gain.value,
      limited: !!limiter,
      ceiling: limiter?.threshold.value,
      decks: elements.every(e => e.volume === 1 && !e.muted),
    }
  })
  const settled = async (volume, limited) => {
    let now
    for (const end = Date.now() + 5000; Date.now() < end; await page.waitForTimeout(50)) {
      now = await chain()
      // Above 100 % the master only takes back the limiter's own makeup gain.
      const master = volume > 1 ? 10 ** (-0.57 / 20) : volume
      if (Math.abs(now.boost - Math.max(volume, 1)) < 0.01 && Math.abs(now.master - master) < 0.01
        && now.limited === limited && now.decks && (volume <= 1 || now.ceiling === -1)) return
    }
    assert.fail(`${volume} (limited: ${limited}) became ${JSON.stringify(now)}`)
  }
  await step('200 % in both players, always limited, saved for the account', async () => {
    const volume = slider('Lautstärke')
    await start('mp3')
    await volume.fill('1')
    await settled(1, true)
    assert.equal(await volume.getAttribute('max'), '2')
    await volume.fill('2')
    await settled(2, true)
    assert.equal(await volume.getAttribute('aria-valuetext'), '200 %')
    await page.getByRole('link', { name: 'Player öffnen', exact: true }).last().click()
    assert.equal(await volume.inputValue(), '2')
    await page.locator('.player-mark').getByText('100 %').waitFor()
    await panel('Audio')
    const limiter = page.getByRole('switch', { name: /^Limiter/ })
    await limiter.uncheck()
    await settled(2, true)
    await volume.fill('1')
    await settled(1, false)
    await limiter.check()
    await volume.fill('1.5')
    await settled(1.5, true)
    await button('Pause').click()
    // Saved every few seconds, under the account's own key. The next step's page reads it.
    await page.waitForFunction(() => Object.entries(localStorage).some(([key, value]) =>
      /^ytmdl\.player\.v2\.[^.]+\.state$/.test(key) && JSON.parse(value).volume === 1.5))
  })
  await step('without Web Audio the volume ends at 100 %', async () => {
    const plain = await ctx.newPage()
    plain.on('pageerror', error => errors.push(error.message))
    await plain.addInitScript(() => { delete window.AudioContext; delete window.webkitAudioContext })
    await plain.goto(origin + '/player')
    await plain.getByRole('button', { name: 'Wiedergabe', exact: true }).click()
    await plain.waitForFunction(() => window.__audio.elements.some(e => !e.paused && e.currentTime > 0.2))
    assert.ok(await plain.evaluate(() => window.__audio.elements.every(e => e.volume === 1)))
    const volume = plain.getByRole('slider', { name: 'Lautstärke', exact: true })
    assert.deepEqual([await volume.getAttribute('max'), await volume.inputValue()], ['1', '1'])
    assert.equal(await plain.locator('.player-mark').count(), 0)
    await volume.fill('0.4')
    await plain.waitForFunction(() => window.__audio.elements.every(e => Math.abs(e.volume - 0.4) < 0.01))
    await plain.close()
  })
  await step('the large player opens its panels on request and fits every screen', async () => {
    await page.goto(origin + '/listen')
    await page.goto(origin + '/player')
    const drawer = page.locator('.player-panel')
    const names = ['Songtext', 'Warteschlange', 'Equalizer', 'Audio']
    await button('Wiedergabe').waitFor()
    try {
      for (const [width, height] of [[1440, 900], [1280, 800], [1041, 800], [800, 1000], [390, 844], [320, 568], [844, 390]]) {
        const size = `${width}x${height}`
        await page.setViewportSize({ width, height })
        await page.waitForTimeout(450) // The cover changes its size gradually.
        assert.ok(await drawer.isHidden(), 'drawer starts open at ' + size)
        const centered = await page.evaluate(() => {
          const box = s => document.querySelector(s).getBoundingClientRect()
          const [art, main] = [box('.player-art'), box('.player-main')]
          return Math.abs(art.left + art.right - main.left - main.right) / 2
        })
        const play = await button('Wiedergabe').boundingBox()
        assert.ok(play.y + play.height < height - 50, 'play is out of sight at ' + size)
        if (height > 520) assert.ok(centered < 8, `cover off centre by ${centered}px at ${size}`)
        for (const name of names) {
          await panel(name)
          await page.waitForTimeout(450)
          const faults = await page.evaluate(() => {
            const found = []
            // Not .player-page: its blurred backdrop reaches over the edge on purpose.
            for (const s of ['html', '#main', '.player-main', '.player-controls', '.player-dock', '.player-panel-body']) {
              const e = document.querySelector(s)
              if (e.scrollWidth > e.clientWidth) found.push(`${s} overflows by ${e.scrollWidth - e.clientWidth}`)
            }
            const box = document.querySelector('.player-panel').getBoundingClientRect()
            if (box.left < 0 || box.right > innerWidth + 1 || box.bottom > innerHeight + 1 || box.width < 220 || box.height < 120)
              found.push('drawer ' + JSON.stringify(box))
            for (const s of ['.player-play', '#player-open-audio']) {
              const b = document.querySelector(s).getBoundingClientRect()
              if (!document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2)?.closest(s)) found.push(s + ' is covered')
            }
            return found
          })
          assert.deepEqual(faults, [], `${name} at ${size}`)
        }
        await page.keyboard.press('Escape')
        await drawer.waitFor({ state: 'hidden' })
        assert.equal(await page.evaluate(() => document.activeElement.id), 'player-open-audio')
        assert.equal(new URL(page.url()).pathname, '/player')
      }
    } finally {
      await page.setViewportSize({ width: 1280, height: 800 })
    }
    await panel('Warteschlange')
    await button('Bereich schließen').click()
    await drawer.waitFor({ state: 'hidden' })
    // The content leaves with the drawer, so a closed one loads nothing.
    await page.waitForFunction(() => !document.querySelector('.player-panel').childElementCount)
    if (await button('Vollbild').count()) {
      await button('Vollbild').click()
      await button('Vollbild beenden').waitFor()
      assert.ok(await page.locator('.rail').isHidden())
      await button('Vollbild beenden').click()
      await button('Vollbild').waitFor()
      assert.ok(await page.locator('.rail').isVisible())
    }
    await page.goto(origin + '/player?tab=eq')
    await drawer.getByRole('heading', { name: 'Equalizer', exact: true }).waitFor()
    await page.keyboard.press('Escape')
    await drawer.waitFor({ state: 'hidden' })
    await page.keyboard.press('Escape')
    await page.waitForFunction(() => location.pathname !== '/player')
    await titles()
    await start('mp3')
    await slider('Lautstärke').fill('1')
    assert.ok(await page.locator('.player-bar').evaluate(e => e.getBoundingClientRect().height < 90))
  })
  await step('speed, natural end, next track and history', async () => {
    // The following track must start by itself. Check playback speed
    // while the first track runs and verify the saved play in PostgreSQL.
    await start('mp3')
    await only('mp3', 0.5)
    await page.getByRole('link', { name: 'Player öffnen', exact: true }).last().click()
    await page.getByLabel('Geschwindigkeit').selectOption('2')
    // A media backend may keep advancing without regular timeupdate events.
    // Suppress them for this play only, leaving the real clock and audio intact.
    const history = page.waitForResponse(response => {
      const request = response.request()
      return response.url().endsWith('/history') && request.method() === 'POST'
        && request.postDataJSON().track_id === 'silent-mp3' && response.ok()
    }, { timeout: 12000 }).catch(() => null)
    await page.evaluate(() => {
      const deck = window.__audio.elements.find(e => !e.paused && !e.ended)
      const suppress = event => event.stopImmediatePropagation()
      deck.addEventListener('timeupdate', suppress, true)
      deck.addEventListener('ended', () => deck.removeEventListener('timeupdate', suppress, true), { once: true })
    })
    const fast = await only('mp3', 5)
    assert.equal(fast.rate, 2)
    await only('flac')
    assert.equal((await playing())[0].rate, 2)
    await page.getByLabel('Geschwindigkeit').selectOption('1')
    assert.ok(await history, 'no successful MP3 history response')
  })
  await step('a stalled clock after a speed change gets one seek at its position', async () => {
    await only('flac', 0.4)
    const position = await page.evaluate(() => {
      const deck = window.__audio.elements.find(e => !e.paused && !e.ended)
      const position = deck.currentTime
      // Simulate a buffered deck whose clock stops. Restore the native clock
      // on the recovery seek, so the subsequent progress is real.
      Object.defineProperty(deck, 'currentTime', {
        configurable: true,
        get: () => position,
        set: value => {
          delete deck.currentTime
          window.__audio.recovery = value
          deck.currentTime = value
        },
      })
      return position
    })
    const speed = page.getByLabel('Geschwindigkeit')
    await speed.selectOption('1.25')
    await page.waitForFunction(() => window.__audio.recovery !== undefined, null, { timeout: 5000 })
    assert.equal(await page.evaluate(() => window.__audio.recovery), position)
    await only('flac', position + 0.2)
    await speed.selectOption('1')
  })
  await step('sound sliders have accessible names', async () => {
    await panel('Audio')
    for (const name of ['Überblendung zwischen Liedern', 'Vorverstärkung', 'Balance'])
      assert.equal(await page.getByRole('slider', { name }).count(), 1, name)
  })
  await step('crossfade overlaps both decks', async () => {
    await panel('Audio')
    await page.locator('label.player-slider', { hasText: 'Überblendung' }).locator('input').fill('3')
    await titles()
    await start('mp3')
    await slider('Fortschritt').fill('8.5')
    await page.waitForFunction(() => window.__audio.elements.filter(e => !e.paused).length === 2)
    await only('flac')
  })
  await step('reload restores the position paused, and the volume', async () => {
    await titles()
    await start('mp3')
    await button('Pause').click()
    await button('Leiste ausklappen').click()
    await slider('Fortschritt').fill('5')
    await slider('Lautstärke').fill('1.5')
    await page.reload()
    await button('Wiedergabe').waitFor()
    await page.waitForTimeout(500)
    assert.equal(await plays(), 0)
    await button('Wiedergabe').click()
    const { time } = await only('mp3', 5)
    assert.ok(time < 6.5, 'restored at ' + time)
    await settled(1.5, true)
    await slider('Lautstärke').fill('1')
    // The offline copy below takes the level over and has to stay muted.
    await button('Stummschalten').click()
  })
  await step('a broken file reports an error and the next one plays', async () => {
    await titles()
    await button('Stille defekt').click()
    await page.getByRole('alert').getByText('Audiodatei konnte nicht geladen werden.').waitFor()
    await start('mp3')
    await button('Pause').click()
  })
  await step('offline copy plays without a server', async () => {
    const id = await page.evaluate(async tracks => {
      const csrf = /ytmdl_csrf=([^;]+)/.exec(document.cookie)[1]
      const post = async (path, body) => {
        const answer = await fetch('/api/v1/playlists' + path, {
          method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': csrf }, body: JSON.stringify(body),
        })
        if (!answer.ok) throw new Error('playlist ' + answer.status)
        return answer.json()
      }
      const { data } = await post('', { name: 'Stille Liste' })
      await post(`/${data.id}/tracks/bulk`, { track_ids: tracks })
      return data.id
    }, FORMATS.map(format => 'silent-' + format))
    await page.goto(origin + '/playlists/' + id)
    await page.getByText('Offline mitnehmen').click()
    await page.getByLabel('Musik und Metadaten in diesem Browserprofil aufbewahren.').check()
    await button('Offline-Kopie speichern / erneuern').click()
    await page.locator('details.download [role=status], details.download [role=alert]').getByText(/gespeichert\.|konnte|nicht/).waitFor()
    assert.deepEqual(await page.locator('details.download [role=alert]').allInnerTexts(), [])
    await page.getByRole('link', { name: 'Offline-Musik öffnen' }).click()
    await page.waitForFunction(() => navigator.serviceWorker.controller !== null)
    close()
    await page.reload()
    const before = await plays()
    await button('Offline abspielen').click()
    const sound = page.locator('audio')
    for (const [i, format] of FORMATS.entries()) {
      if (i) await button('Offline nächster Titel').click()
      await page.getByRole('heading', { name: 'Stille ' + format, exact: true }).waitFor()
      await page.waitForFunction(() => {
        const e = document.querySelector('audio')
        return !e.paused && e.currentTime > 0.4 && e.currentTime < 3 && e.src.startsWith('blob:')
      }).catch(async () => assert.fail(format + ': ' + await page.locator('.offline-player').innerText()))
    }
    assert.equal(before, 0)
    assert.deepEqual(await page.evaluate(() => window.__audio.beforeMute), { muted: true, volume: 0 })
    assert.ok(await sound.evaluate(e => e.muted))
    await button('Offline pausieren').click()
    await slider('Offline-Wiedergabeposition').fill('7')
    assert.ok(Math.abs(await sound.evaluate(e => e.currentTime) - 7) < 0.5)
    assert.ok(await sound.evaluate(e => e.paused))
  })
  await step('byte ranges, no external request, page error or CSP violation', async () => {
    assert.ok(streams.includes(200) && streams.includes(206) && streams.every(status => [200, 206].includes(status)), String(streams))
    assert.deepEqual(external, [])
    assert.deepEqual(errors, [])
    csp.assertNone()
  })
} finally {
  await ctx.close()
  close()
}
console.log(engine, failed.length ? 'audio FAILED: ' + failed.join(', ') : 'audio passed')
process.exitCode = failed.length ? 1 : 0
