import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'

import { JobCard } from './JobCard'
import { patchJob } from '@/hooks/useJobs'
import { isWaitingForProvider, section } from '@/lib/api/jobs'
import type { Job, JobDetail, JobItem } from '@/types/api'

function mockJob(overrides: Partial<Job> = {}): Job {
  return {
    id: 'job-1',
    type: 'track',
    status: 'queued',
    priority: 'normal',
    paused: false,
    label: 'Test Track Download',
    metadata_provider: 'deezer',
    media_provider: 'youtube',
    target_id: 'target-1',
    options: {
      release_filter: {
        albums: true,
        singles: true,
        eps: true,
        live: false,
        compilations: false,
        remixes: false,
      },
      skip_existing: true,
    },
    total: 1,
    completed: 0,
    failed: 0,
    skipped: 0,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    ...overrides,
  }
}

function mockItem(overrides: Partial<JobItem> = {}): JobItem {
  return {
    id: 'item-1',
    job_id: 'job-1',
    position: 1,
    status: 'pending',
    label: 'Test Track',
    track: {
      id: 'track-1',
      title: 'In The End',
      artists: ['Linkin Park'],
      album_title: 'Hybrid Theory',
      source_provider: 'deezer',
      source_id: 'src-1',
      source_url: 'https://deezer.com/track/1',
      track_number: 1,
      disc_number: 1,
      duration_ms: 216000,
    },
    match_score: 1.0,
    attempts: 1,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    ...overrides,
  }
}

let originalFetch: typeof fetch

beforeEach(() => {
  originalFetch = globalThis.fetch
})

afterEach(() => {
  cleanup()
  globalThis.fetch = originalFetch
})

describe('JobCard – Step 4 Honest "Waiting for Provider" UX', () => {
  it('1. retry_wait + SESSION_UNAVAILABLE shows "Wartet auf Provider" at job and item levels', async () => {
    const job = mockJob({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
      error_message: 'Provider vorübergehend nicht verfügbar',
    })
    const item = mockItem({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
    })

    globalThis.fetch = (async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString()
      if (url.includes('/api/v1/jobs/job-1')) {
        const detail: JobDetail = {
          job,
          items: [item],
          summary: { total: 1, completed: 0, failed: 0, skipped: 0 },
        }
        return new Response(JSON.stringify({ data: detail }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      }
      return new Response('{}', { status: 200 })
    }) as typeof fetch

    render(<JobCard job={job} />)

    // Job-level badge and subtitle show "Wartet auf Provider"
    const badges = screen.getAllByText('Wartet auf Provider')
    expect(badges.length).toBeGreaterThanOrEqual(1)

    // Expand drawer
    const detailsBtn = screen.getByRole('button', { name: /Details/i })
    fireEvent.click(detailsBtn)

    await waitFor(() => {
      // Both job and item badges display "Wartet auf Provider"
      const allWaiting = screen.getAllByText('Wartet auf Provider')
      expect(allWaiting.length).toBeGreaterThanOrEqual(2)
    })
  })

  it('2. retry_wait + SESSION_UNAVAILABLE + future retry time displays automatic continuation time', async () => {
    const now = new Date()
    const retryDate = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 14, 20, 0)
    const retryIso = retryDate.toISOString()

    const job = mockJob({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
    })
    const item = mockItem({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
      next_retry_at: retryIso,
    })

    globalThis.fetch = (async () => {
      const detail: JobDetail = {
        job,
        items: [item],
        summary: { total: 1, completed: 0, failed: 0, skipped: 0 },
      }
      return new Response(JSON.stringify({ data: detail }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    }) as typeof fetch

    render(<JobCard job={job} />)

    fireEvent.click(screen.getByRole('button', { name: /Details/i }))

    await waitFor(() => {
      expect(screen.getByText(/Automatische Fortsetzung ab 14:20/i)).toBeTruthy()
    })
  })

  it('3. SESSION_UNAVAILABLE is not styled as terminal failure (no text-destructive / red)', async () => {
    const job = mockJob({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
      error_message: 'Provider vorübergehend nicht verfügbar',
    })
    const item = mockItem({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
      error_message: 'cooldown active',
    })

    globalThis.fetch = (async () => {
      const detail: JobDetail = {
        job,
        items: [item],
        summary: { total: 1, completed: 0, failed: 0, skipped: 0 },
      }
      return new Response(JSON.stringify({ data: detail }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    }) as typeof fetch

    const { container } = render(<JobCard job={job} />)

    // The job-level error message does not use text-destructive
    const errorBox = container.querySelector('div.border-amber-500\\/20')
    expect(errorBox).toBeTruthy()
    expect(errorBox?.classList.contains('text-destructive')).toBe(false)
    expect(errorBox?.classList.contains('bg-amber-500/5')).toBe(true)

    // Expand details
    fireEvent.click(screen.getByRole('button', { name: /Details/i }))

    await waitFor(() => {
      // The item drawer status or message does not have text-destructive
      const itemMsgs = screen.getAllByText('Wartet auf eine verfügbare Musikquelle', { selector: 'p' })
      expect(itemMsgs.length).toBeGreaterThanOrEqual(2)
      for (const itemMsg of itemMsgs) {
        expect(itemMsg.classList.contains('text-destructive')).toBe(false)
      }
    })
  })

  it('4. SESSION_UNAVAILABLE suppresses immediate retry affordance', async () => {
    const job = mockJob({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
    })
    const item = mockItem({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
    })

    globalThis.fetch = (async () => {
      const detail: JobDetail = {
        job,
        items: [item],
        summary: { total: 1, completed: 0, failed: 0, skipped: 0 },
      }
      return new Response(JSON.stringify({ data: detail }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    }) as typeof fetch

    render(<JobCard job={job} />)

    fireEvent.click(screen.getByRole('button', { name: /Details/i }))

    await waitFor(() => {
      expect(screen.getAllByText('Wartet auf Provider', { selector: 'span' }).length).toBeGreaterThanOrEqual(2)
    })

    // Immediate retry button for the item is absent
    const retryBtn = screen.queryByTitle('Titel jetzt wiederholen')
    expect(retryBtn).toBeNull()
  })

  it('5. unrelated retry_wait preserves existing generic retry presentation and allows retry', async () => {
    const job = mockJob({
      status: 'retry_wait',
      error_code: 'NETWORK_TIMEOUT',
      error_message: 'Netzwerk-Timeout',
    })
    const item = mockItem({
      status: 'retry_wait',
      error_code: 'NETWORK_TIMEOUT',
      error_message: 'Netzwerk-Timeout',
    })

    globalThis.fetch = (async () => {
      const detail: JobDetail = {
        job,
        items: [item],
        summary: { total: 1, completed: 0, failed: 0, skipped: 0 },
      }
      return new Response(JSON.stringify({ data: detail }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    }) as typeof fetch

    render(<JobCard job={job} />)

    // Job level badge shows generic "Wartet auf Wiederholung"
    expect(screen.getAllByText('Wartet auf Wiederholung').length).toBeGreaterThanOrEqual(1)

    // Expand details
    fireEvent.click(screen.getByRole('button', { name: /Details/i }))

    await waitFor(() => {
      // Item level badge shows generic "Wiederholung geplant"
      expect(screen.getByText('Wiederholung geplant')).toBeTruthy()
      // Generic retry button is present
      expect(screen.getByTitle('Titel jetzt wiederholen')).toBeTruthy()
    })
  })

  it('6. terminal failed preserves existing failed presentation and affords retry', async () => {
    const job = mockJob({
      status: 'failed',
      failed: 1,
      error_code: 'DOWNLOAD_FAILED',
      error_message: 'Der Download ist fehlgeschlagen.',
    })
    const item = mockItem({
      status: 'failed',
      error_code: 'DOWNLOAD_FAILED',
      error_message: 'Der Download ist fehlgeschlagen.',
    })

    globalThis.fetch = (async () => {
      const detail: JobDetail = {
        job,
        items: [item],
        summary: { total: 1, completed: 0, failed: 1, skipped: 0 },
      }
      return new Response(JSON.stringify({ data: detail }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    }) as typeof fetch

    render(<JobCard job={job} />)

    // Job badge shows "Fehlgeschlagen"
    expect(screen.getByText('Fehlgeschlagen')).toBeTruthy()
    // "Fehlgeschlagene wiederholen" button is present
    expect(screen.getByRole('button', { name: /Fehlgeschlagene wiederholen/i })).toBeTruthy()

    fireEvent.click(screen.getByRole('button', { name: /Details/i }))

    await waitFor(() => {
      // Item badge shows "Fehlgeschlagen"
      const itemBadges = screen.getAllByText('Fehlgeschlagen')
      expect(itemBadges.length).toBeGreaterThanOrEqual(2)
      // Track retry button is present
      expect(screen.getByTitle('Titel jetzt wiederholen')).toBeTruthy()
    })
  })

  it('7. cancelled and completed jobs remain unchanged', () => {
    const completedJob = mockJob({ status: 'completed', completed: 1 })
    const { unmount } = render(<JobCard job={completedJob} />)
    expect(screen.getByText('Abgeschlossen')).toBeTruthy()
    unmount()

    const cancelledJob = mockJob({ status: 'cancelled' })
    render(<JobCard job={cancelledJob} />)
    expect(screen.getByText('Abgebrochen')).toBeTruthy()
  })

  it('8. Download global counts and section semantics remain unchanged', () => {
    const waitingJob = mockJob({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
    })
    // In canonical section model, retry_wait belongs to 'active' section, NOT failed
    expect(section(waitingJob)).toBe('active')
    expect(isWaitingForProvider(waitingJob)).toBe(true)

    const failedJob = mockJob({ status: 'failed' })
    expect(section(failedJob)).toBe('failed')
  })

  it('9. recovery SSE event clears waiting state from "Wartet auf Provider" to normal active/downloading UI without refresh', () => {
    const waitingJob = mockJob({
      status: 'retry_wait',
      error_code: 'SESSION_UNAVAILABLE',
      error_message: 'Provider vorübergehend nicht verfügbar',
    })

    const { rerender } = render(<JobCard job={waitingJob} />)

    // Verify initial waiting state is shown correctly
    expect(screen.getAllByText('Wartet auf Provider').length).toBeGreaterThanOrEqual(1)
    expect(screen.getByText('Wartet auf eine verfügbare Musikquelle')).toBeTruthy()

    // Receive recovery SSE event
    const recoveryEvent: JobEvent = {
      type: 'job.status',
      time: new Date().toISOString(),
      job_id: waitingJob.id,
      status: 'downloading',
      error_code: '',
      error_message: '',
    }

    // Client state is updated from SSE stream without reload
    const recoveredJob = patchJob(waitingJob, recoveryEvent)
    expect(recoveredJob.error_code).toBeUndefined()
    expect(recoveredJob.error_message).toBeUndefined()

    // Rerender component with live patched state
    rerender(<JobCard job={recoveredJob} />)

    // Verify waiting label and amber banner disappeared without refresh
    expect(screen.queryByText('Wartet auf Provider')).toBeNull()
    expect(screen.queryByText('Wartet auf eine verfügbare Musikquelle')).toBeNull()
    expect(screen.getAllByText('Wird heruntergeladen').length).toBeGreaterThanOrEqual(1)
  })
})

describe('JobCard – Failed Job Error Presentation', () => {
  it('marks partial completion and opens only failed tracks without starting a retry', async () => {
    const job = mockJob({ status: 'completed', total: 2, completed: 1, failed: 1 })
    const calls: { url: string; method: string }[] = []
    globalThis.fetch = (async (input, init) => {
      calls.push({ url: String(input), method: init?.method || 'GET' })
      return new Response(JSON.stringify({ data: {
        job,
        items: [mockItem({ id: 'good', status: 'completed', label: 'Successful recording', track: undefined }), mockItem({ id: 'bad', status: 'failed', error_code: 'MATCH_FAILED', error_message: 'raw tool output', label: 'Missing recording', track: undefined })],
        summary: { total: 2, completed: 1, failed: 1, skipped: 0 },
      } }), { status: 200 })
    }) as typeof fetch
    render(<JobCard job={job} />)
    expect(screen.getByText('Abgeschlossen mit Problemen')).toBeDefined()
    fireEvent.click(screen.getByRole('button', { name: /1 Titel braucht Prüfung/ }))
    expect(await screen.findByText('Missing recording')).toBeDefined()
    expect(screen.queryByText('Successful recording')).toBeNull()
    expect(screen.getByText('Aufnahme passt nicht sicher zum Titel')).toBeDefined()
    expect(document.body.textContent).not.toContain('raw tool output')
    expect(calls).toEqual([{ url: '/api/v1/jobs/job-1', method: 'GET' }])
    fireEvent.click(screen.getByRole('button', { name: 'Alle Titel' }))
    expect(screen.getByText('Successful recording')).toBeDefined()
  })

  it('allows a failed detail request to be loaded again without changing the job', async () => {
    let calls = 0
    const job = mockJob()
    globalThis.fetch = (async () => {
      calls++
      if (calls === 1) return new Response(JSON.stringify({ error: { code: 'INTERNAL_ERROR', message: 'private diagnostic' } }), { status: 500 })
      return new Response(JSON.stringify({ data: { job, items: [mockItem()], summary: { total: 1, completed: 0, failed: 0, skipped: 0 } } }), { status: 200 })
    }) as typeof fetch
    render(<JobCard job={job} />)
    fireEvent.click(screen.getByRole('button', { name: 'Details' }))
    expect(await screen.findByText('Unerwarteter Fehler')).toBeDefined()
    expect(document.body.textContent).not.toContain('private diagnostic')
    fireEvent.click(screen.getByRole('button', { name: 'Erneut versuchen' }))
    expect(await screen.findByText('In The End')).toBeDefined()
    expect(calls).toBe(2)
  })

  it('identifies the individual title when its processing time expires', () => {
    const job = mockJob({ status: 'failed', failed: 1, error_code: 'TRACK_TIMEOUT' })
    render(<JobCard job={job} />)
    expect(screen.getByText('Zeitlimit für diesen Titel überschritten')).toBeDefined()
    expect(screen.getByText('Die Verarbeitung dieses Titels hat zu lange gedauert.')).toBeDefined()
  })

  it('explains a failed download without exposing raw provider output', () => {
    const job = mockJob({
      status: 'failed',
      failed: 1,
      error_code: 'DOWNLOAD_FAILED',
      error_message: 'Video unavailable',
    })

    render(<JobCard job={job} />)

    expect(screen.getByText('Titel konnte nicht heruntergeladen werden')).toBeTruthy()
    expect(screen.queryByText('Video unavailable')).toBeNull()
    expect(
      screen.queryByText('Mindestens ein Titel ist fehlgeschlagen. Details aufklappen.'),
    ).toBeNull()
  })

  it('TEST F: historical failed job without error_message renders safe fallback', () => {
    const job = mockJob({
      status: 'failed',
      failed: 1,
      error_code: '',
      error_message: '',
    })

    render(<JobCard job={job} />)

    expect(
      screen.getByText('Aktion konnte nicht abgeschlossen werden'),
    ).toBeTruthy()
  })

  it('TEST G: non-failed job does not render failure banner or fallback', () => {
    const job = mockJob({
      status: 'downloading',
      completed: 0,
      failed: 0,
    })

    render(<JobCard job={job} />)

    expect(
      screen.queryByText('Mindestens ein Titel ist fehlgeschlagen. Details aufklappen.'),
    ).toBeNull()
  })
})

describe('JobCard – copies-only backfill jobs', () => {
  it('labels a copies-only job and shows its expected skips calmly', async () => {
    const job = mockJob({
      type: 'release',
      status: 'completed',
      total: 3,
      completed: 1,
      skipped: 2,
      options: { ...mockJob().options, copies_only: true },
    })
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ data: {
        job,
        items: [
          mockItem({ id: 'copied', status: 'completed', label: 'Copied', track: undefined }),
          mockItem({ id: 'held', status: 'skipped', error_code: 'ALREADY_EXISTS', label: 'Held', track: undefined }),
          mockItem({ id: 'unknown', status: 'skipped', error_code: 'TRACK_NOT_FOUND', label: 'Unknown', track: undefined }),
        ],
        summary: { total: 3, completed: 1, failed: 0, skipped: 2 },
      } }), { status: 200 })) as typeof fetch

    render(<JobCard job={job} />)
    expect(screen.getByText('Kopien')).toBeDefined()

    fireEvent.click(screen.getByRole('button', { name: 'Details' }))
    expect(await screen.findByText('Nicht in der Bibliothek, wird von diesem Auftrag nicht geladen.')).toBeDefined()
    expect(screen.getByText('Liegt schon in der Bibliothek.')).toBeDefined()
    // Neither skip reads like a failure.
    expect(screen.queryByText('Keine passende Audioquelle gefunden')).toBeNull()
    expect(screen.queryByText('Eintrag ist bereits vorhanden')).toBeNull()
  })

  it('keeps the problem notice for a not-found track in an ordinary job', async () => {
    const job = mockJob({ status: 'completed', total: 1, skipped: 1 })
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ data: {
        job,
        items: [mockItem({ status: 'skipped', error_code: 'TRACK_NOT_FOUND' })],
        summary: { total: 1, completed: 0, failed: 0, skipped: 1 },
      } }), { status: 200 })) as typeof fetch

    render(<JobCard job={job} />)
    expect(screen.queryByText('Kopien')).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Details' }))
    expect(await screen.findByText('Keine passende Audioquelle gefunden')).toBeDefined()
  })
})

describe('checked download causes', () => {
 for (const [code, title] of [
  ['MEDIA_AGE_RESTRICTED', 'Altersfreigabe für diese Aufnahme fehlt'],
  ['MEDIA_PREMIUM_REQUIRED', 'Premium-Zugang für diese Aufnahme erforderlich'],
  ['MEDIA_UNAVAILABLE', 'Quelle derzeit nicht verfügbar'],
 ]) {
  it(`shows ${code} without raw provider output`, () => {
   render(<JobCard job={mockJob({ status: 'failed', failed: 1, error_code: code, error_message: 'SECRET provider output' })} />)
   expect(screen.getByText(title!)).toBeTruthy()
   expect(screen.queryByText(/SECRET/)).toBeNull()
   expect(screen.getByRole('button', { name: /Erneut|Wiederholen/i })).toBeTruthy()
  })
 }
 it('shows announcements only while failures remain', () => {
  const options = { ...mockJob().options, release_announcement: { date: '2099-10-23', source: 'Labelkatalog', checked_at: '2026-10-07T12:00:00Z' } }
  const { rerender } = render(<JobCard job={mockJob({ status: 'failed', failed: 1, options })} />)
  expect(screen.getByText(/Veröffentlichung angekündigt/)).toBeTruthy()
  rerender(<JobCard job={mockJob({ status: 'completed', completed: 1, options })} />)
  expect(screen.queryByText(/Veröffentlichung angekündigt/)).toBeNull()
 })
})

describe('JobCard – jobs of other people', () => {
  function serveDetail(job: Job, items: JobItem[]) {
    globalThis.fetch = (async () => {
      const detail: JobDetail = {
        job,
        items,
        summary: { total: items.length, completed: 0, failed: 1, skipped: 0 },
      }
      return new Response(JSON.stringify({ data: detail }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      })
    }) as typeof fetch
  }

  it('shows no change buttons and a quiet note for a job the user may not manage', async () => {
    const job = mockJob({ status: 'downloading', failed: 1, total: 2, can_manage: false, own: false })
    serveDetail(job, [mockItem({ status: 'failed', error_code: 'DOWNLOAD_FAILED' })])
    render(<JobCard job={job} />)

    expect(screen.getByText('Nicht dein Auftrag – nur zur Ansicht.')).toBeDefined()
    expect(screen.queryByRole('button', { name: /Pausieren|Fortsetzen/ })).toBeNull()
    expect(screen.queryByLabelText('Priorität ändern')).toBeNull()
    expect(screen.queryByRole('button', { name: /Abbrechen/ })).toBeNull()
    expect(screen.queryByRole('button', { name: /Fehlgeschlagene wiederholen/ })).toBeNull()

    // The details stay readable, the item rows offer no retry.
    fireEvent.click(screen.getByRole('button', { name: /^Details/ }))
    await waitFor(() => expect(screen.getByText('In The End')).toBeDefined())
    expect(screen.queryByRole('button', { name: /erneut versuchen/ })).toBeNull()
  })

  it('keeps every change button on an own job', async () => {
    const job = mockJob({ status: 'downloading', failed: 1, total: 2, can_manage: true, own: true })
    serveDetail(job, [mockItem({ status: 'failed', error_code: 'DOWNLOAD_FAILED' })])
    render(<JobCard job={job} />)

    expect(screen.queryByText('Nicht dein Auftrag – nur zur Ansicht.')).toBeNull()
    expect(screen.getByRole('button', { name: /Pausieren/ })).toBeDefined()
    expect(screen.getByLabelText('Priorität ändern')).toBeDefined()
    expect(screen.getByRole('button', { name: /Abbrechen/ })).toBeDefined()
    expect(screen.getByRole('button', { name: /Fehlgeschlagene wiederholen/ })).toBeDefined()
    fireEvent.click(screen.getByRole('button', { name: /^Details/ }))
    await waitFor(() => expect(screen.getByRole('button', { name: /In The End erneut versuchen/ })).toBeDefined())
  })

  it('treats a job from an older server without the flag as manageable', () => {
    render(<JobCard job={mockJob()} />)
    expect(screen.getByRole('button', { name: /Pausieren/ })).toBeDefined()
  })

  it('names the creator for administrators', () => {
    render(<JobCard job={mockJob({ can_manage: true, own: false, created_by_name: 'Anna' })} />)
    expect(screen.getByText(/von Anna/)).toBeDefined()
  })

  it('an event never drops or fakes the manage flags', () => {
    const job = mockJob({ can_manage: false, own: false, created_by_name: 'Anna' })
    const patched = patchJob(job, {
      type: 'job.paused',
      job_id: job.id,
      status: 'queued',
      paused: true,
      time: new Date().toISOString(),
    })
    expect(patched.paused).toBe(true)
    expect(patched.can_manage).toBe(false)
    expect(patched.own).toBe(false)
    expect(patched.created_by_name).toBe('Anna')

    // Even an event that carried such fields would not be merged.
    const forged = patchJob(job, {
      type: 'job.status',
      job_id: job.id,
      status: 'downloading',
      can_manage: true,
    } as unknown as Parameters<typeof patchJob>[1])
    expect(forged.can_manage).toBe(false)
  })
})
