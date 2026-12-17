import { afterAll, beforeAll, describe, expect, it } from 'bun:test'

import { formatResume, pauseEtaText, pauseMessage } from './providerPause'
import type { ProviderPause } from '@/types/api'

const pause: ProviderPause = {
  provider: 'youtube',
  reason_code: 'SESSION_BOT_CHALLENGE',
  phase: 'paused',
  message: 'YouTube verlangt eine Bot-Prüfung. Downloads pausieren bis 11:57, dann wird erneut geprüft.',
  resumes_at: '2026-11-27T11:57:00Z',
  since: '2026-11-27T11:52:00Z',
  level: 1,
}

// Without an explicit zone the browser's own is used: pin the process zone
// for these tests and restore it, as Bun runs all files in one process.
describe('provider pause in the local time zone', () => {
  let previous: string | undefined
  beforeAll(() => {
    previous = process.env.TZ
    process.env.TZ = 'Europe/Berlin'
  })
  afterAll(() => {
    if (previous === undefined) delete process.env.TZ
    else process.env.TZ = previous
  })

  it('renders the resume time in the browser zone', () => {
    const now = new Date('2026-11-27T11:53:00Z')
    expect(formatResume(pause.resumes_at!, now)).toBe('12:57')
    expect(pauseMessage(pause, now)).toBe(
      'YouTube verlangt eine Bot-Prüfung. Downloads pausieren bis 12:57, dann wird erneut geprüft.',
    )
    expect(pauseEtaText(pause, now)).toBe('YouTube pausiert bis 12:57')
  })

  it('follows summer time', () => {
    expect(formatResume('2026-07-01T10:00:00Z', new Date('2026-07-01T09:00:00Z'))).toBe('12:00')
  })

  it('falls back to the probe wording without a resume time', () => {
    const ready: ProviderPause = { ...pause, phase: 'probe_ready', resumes_at: undefined }
    expect(pauseMessage(ready)).toBe(
      'YouTube verlangt eine Bot-Prüfung. YTMDL prüft am nächsten Titel, ob die Sperre aufgehoben ist.',
    )
    expect(pauseEtaText(ready)).toBe('YouTube wird erneut geprüft')
  })
})
