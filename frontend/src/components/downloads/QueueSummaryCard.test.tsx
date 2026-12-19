import { describe, expect, it } from 'bun:test'
import { render, screen } from '@testing-library/react'

import { QueueSummaryCard } from './QueueSummaryCard'
import type { QueueSummary } from '@/types/api'

const sampleSummary: QueueSummary = {
  active_items: 2,
  remaining_items: 7261,
  paused_jobs: 32,
  retry_wait_items: 0,
  completed_last_hour: 154,
  throughput_items_per_hour: 154.0,
  eta_seconds: 169865,
  eta_confidence: 'high',
  eta_text: 'ca. 2 Tage',
  total_relevant: 7415,
  completed_relevant: 154,
  storage_healthy: true,
  current: [],
  next: [],
}

describe('QueueSummaryCard', () => {
  it('renders open tracks, active items, and throughput correctly', () => {
    render(<QueueSummaryCard summary={sampleSummary} />)

    // Open tracks: 7.261 with de-DE formatting
    expect(screen.getByText('7.261')).toBeDefined()
    expect(screen.getByText('Offene Titel')).toBeDefined()

    // In Bearbeitung: 2
    expect(screen.getByText('2')).toBeDefined()
    expect(screen.getByText('In Bearbeitung')).toBeDefined()

    // Durchsatz: ~154
    expect(screen.getByText('~154')).toBeDefined()
    expect(screen.getByText('Titel pro Stunde (gemessen)')).toBeDefined()

    // ETA text: ca. 2 Tage
    expect(screen.getByText('ca. 2 Tage')).toBeDefined()
  })

  it('strictly isolates paused jobs as separate count', () => {
    render(<QueueSummaryCard summary={sampleSummary} />)

    expect(screen.getByText('32')).toBeDefined()
    expect(screen.getByText('Pausiert')).toBeDefined()
    expect(screen.getByText('Aufträge außerhalb der Schätzung')).toBeDefined()
  })

  it('displays calculation fallback when throughput is not established', () => {
    const fallbackSummary: QueueSummary = {
      ...sampleSummary,
      throughput_items_per_hour: 0,
      eta_seconds: null,
      eta_confidence: 'none',
      eta_text: 'Berechnung läuft …',
    }
    render(<QueueSummaryCard summary={fallbackSummary} />)

    expect(screen.getAllByText('Berechnung läuft …').length).toBeGreaterThanOrEqual(1)
  })

  it('renders warning banner when storage is unhealthy', () => {
    const unhealthySummary: QueueSummary = {
      ...sampleSummary,
      storage_healthy: false,
      eta_confidence: 'waiting_for_storage',
      eta_text: 'Auf Speicher warten',
    }
    render(<QueueSummaryCard summary={unhealthySummary} />)

    expect(screen.getByText('Auf Speicher warten')).toBeDefined()
    // Without offline staging a track waits before its download; with it, the
    // downloaded file waits and is moved into the library later.
    expect(
      screen.getByText(
        'Der Bibliotheksspeicher ist aktuell nicht schreibbar oder nicht erreichbar. Titel warten, bis er wieder bereit ist. Bereits geladene Titel übernimmt YTMDL dann in die Bibliothek.',
      ),
    ).toBeDefined()
  })

  const pausedSummary: QueueSummary = {
    ...sampleSummary,
    throughput_items_per_hour: 0,
    eta_seconds: null,
    eta_confidence: 'provider_paused',
    eta_text: 'YouTube pausiert bis 14:32',
    provider_pauses: [
      {
        provider: 'youtube',
        reason_code: 'SESSION_BOT_CHALLENGE',
        phase: 'paused',
        message: 'YouTube verlangt eine Bot-Prüfung. Downloads pausieren bis 14:32, dann wird erneut geprüft.',
        resumes_at: '2026-11-27T13:32:00Z',
        since: '2026-11-27T13:27:00Z',
        level: 1,
      },
    ],
    blocked_failed_items: 312,
  }

  // The owner reads the card in Germany; the server composes in UTC.
  const berlin = { timeZone: 'Europe/Berlin', now: new Date('2026-11-27T13:28:00Z') }

  it('explains a provider pause instead of an estimate', () => {
    render(<QueueSummaryCard summary={pausedSummary} {...berlin} />)

    expect(screen.getByText('YouTube pausiert bis 14:32')).toBeDefined()
    expect(screen.getByText(/YouTube verlangt eine Bot-Prüfung/)).toBeDefined()
    expect(screen.getByText('Anbieter pausiert')).toBeDefined()
    expect(screen.queryByText('Berechnung läuft …')).toBeNull()
    // Without the right to manage the queue, no actions are offered.
    expect(screen.queryByText('Jetzt erneut prüfen')).toBeNull()
    expect(screen.queryByText('Wieder einreihen')).toBeNull()
  })

  it('offers the probe and the requeue to admins', () => {
    render(<QueueSummaryCard summary={pausedSummary} canManage />)

    expect(screen.getByRole('button', { name: /Jetzt erneut prüfen/ })).toBeDefined()
    expect(screen.getByRole('button', { name: /Wieder einreihen/ })).toBeDefined()
    expect(screen.getByText('312')).toBeDefined()
  })

  it('offers no probe while the probe already runs', () => {
    const probing: QueueSummary = {
      ...pausedSummary,
      provider_pauses: [{ ...pausedSummary.provider_pauses![0], phase: 'probing', resumes_at: undefined }],
    }
    render(<QueueSummaryCard summary={probing} canManage />)

    expect(screen.queryByText('Jetzt erneut prüfen')).toBeNull()
  })

  // 2026-11-27: the server (UTC) said "bis 11:57" for 12:57 in Germany.
  const extractionSummary: QueueSummary = {
    ...pausedSummary,
    eta_text: 'Keine Tonspuren, pausiert bis 11:57',
    provider_pauses: [
      {
        provider: 'youtube',
        reason_code: 'EXTRACTION_FAILING',
        phase: 'paused',
        message:
          'YouTube liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen). Downloads pausieren bis 11:57, dann wird erneut geprüft. Hilft meist ein Update des Servers.',
        resumes_at: '2026-11-27T11:57:00Z',
        since: '2026-11-27T11:52:00Z',
        level: 1,
      },
    ],
  }

  it('shows the resume time of a pause in the viewer’s time zone', () => {
    render(
      <QueueSummaryCard
        summary={extractionSummary}
        timeZone="Europe/Berlin"
        now={new Date('2026-11-27T11:53:00Z')}
      />,
    )

    expect(
      screen.getByText(
        'YouTube liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen). Downloads pausieren bis 12:57, dann wird erneut geprüft. Hilft meist ein Update des Servers.',
      ),
    ).toBeDefined()
    expect(screen.getByText('Keine Tonspuren, pausiert bis 12:57')).toBeDefined()
    expect(screen.queryByText(/11:57/)).toBeNull()
  })

  it('names the date when the pause ends on another local day', () => {
    const late: QueueSummary = {
      ...extractionSummary,
      provider_pauses: [{ ...extractionSummary.provider_pauses![0], resumes_at: '2026-11-27T23:10:00Z' }],
    }
    render(<QueueSummaryCard summary={late} timeZone="Europe/Berlin" now={new Date('2026-11-27T22:50:00Z')} />)

    expect(screen.getByText('Keine Tonspuren, pausiert bis 28.11. 00:10')).toBeDefined()
  })

  it('says that a probe checks for audio again', () => {
    const probing: QueueSummary = {
      ...extractionSummary,
      eta_text: 'Tonspuren werden erneut geprüft',
      provider_pauses: [{ ...extractionSummary.provider_pauses![0], phase: 'probing', resumes_at: undefined }],
    }
    render(<QueueSummaryCard summary={probing} />)

    expect(screen.getByText(/YTMDL prüft gerade an einem einzelnen Titel, ob wieder Tonspuren verfügbar sind/)).toBeDefined()
    expect(screen.getByText('Tonspuren werden erneut geprüft')).toBeDefined()
  })

  it('keeps the server’s words for a reason it does not know', () => {
    const unknown: QueueSummary = {
      ...pausedSummary,
      provider_pauses: [
        { ...pausedSummary.provider_pauses![0], reason_code: 'SOMETHING_NEW', message: 'Neuer Grund vom Server.' },
      ],
    }
    render(<QueueSummaryCard summary={unknown} />)

    expect(screen.getByText('Neuer Grund vom Server.')).toBeDefined()
  })
})
