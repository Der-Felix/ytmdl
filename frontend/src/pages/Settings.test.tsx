import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'

import { Settings } from './Settings'
import { ApiError } from '@/lib/api/client'

// Switches the mocked API into its failure or empty variants for one test.
const variant: {
  settingsFail: boolean
  noProviders: boolean
  includeAppearances?: boolean
  completeReleases?: boolean
  workers?: { auto_workers: boolean; max_workers: number; effective_workers: number }
  waitingLimit?: number
  updates: Record<string, unknown>[]
} = { settingsFail: false, noProviders: false, updates: [] }

// Mock APIs used by Settings
mock.module('@/lib/api/settings', () => ({
  getHealth: async () => ({
    version: '0.17.3',
    schema_version: 9,
    status: 'ok',
    checks: {
      application: 'ok',
      database: 'ok',
      ffmpeg: 'ok',
      ffprobe: 'ok',
      'yt-dlp': 'ok',
    },
  }),
  getSettings: async () => {
    if (variant.settingsFail) {
      throw new ApiError({ status: 500, code: 'INTERNAL_ERROR', message: 'Datenbankfehler.' })
    }
    return {
    concurrent_downloads: 2,
    rate_limit_kbs: 0,
    download_window_start: '',
    download_window_end: '',
    skip_existing: true,
    default_metadata_provider: 'ytmusic',
    preferred_audio_format: 'opus',
    default_release_filter: ['album', 'single', 'ep'],
    library_path: '/music',
    match_min_score: 80,
    match_duration_tolerance_ms: 5000,
    allow_transcode: true,
    ...(variant.includeAppearances !== undefined && {
      subscription_include_appearances: variant.includeAppearances,
    }),
    ...(variant.completeReleases !== undefined && {
      complete_releases: variant.completeReleases,
    }),
    ...variant.workers,
    ...(variant.waitingLimit !== undefined && { max_waiting_jobs_per_user: variant.waitingLimit }),
    }
  },
  listProviders: async () => variant.noProviders ? [] : [
    {
      id: 'ytmusic',
      name: 'YouTube Music',
      kind: 'media',
      enabled: true,
      authenticated: false,
    },
  ],
  updateSettings: async (update: Record<string, unknown>) => {
    variant.updates.push(update)
  },
}))

mock.module('@/lib/api/storage', () => ({
  getStorageStatus: async () => ({
    library: {
      path: '/music',
      guard_configured: true,
      guard_status: 'verified',
      status: 'healthy',
      fs_type: 'NFS',
      total_bytes: 1000000,
      free_bytes: 500000,
      used_bytes: 500000,
      free_percent: 50,
      min_free_bytes: 1000,
      is_network_fs: true,
      last_checked_at: new Date().toISOString(),
    },
    staging: {
      path: '/data/staging',
      total_bytes: 1000000,
      free_bytes: 500000,
      used_bytes: 500000,
      min_free_bytes: 1000,
      max_bytes: 10000,
      current_staged_bytes: 500,
      active_items: 0,
      active_partials: 0,
    },
    queue: {
      paused: false,
      waiting_storage_items: 0,
      waiting_space_items: 0,
      retry_wait_items: 0,
    },
  }),
}))

mock.module('@/lib/api/system', () => ({
  getUpdateStatus: async () => ({
    current_version: '0.17.3',
    latest_version: '0.17.3',
    state: 'up_to_date',
    checked_at: new Date().toISOString(),
    cached: true,
  }),
}))

describe('Settings Page Local Tabs', () => {
  const originalLocation = window.location

  beforeEach(() => {
    window.location.hash = ''
  })

  afterEach(() => {
    window.location.hash = ''
    variant.settingsFail = false
    variant.noProviders = false
    variant.includeAppearances = undefined
    variant.completeReleases = undefined
    variant.workers = undefined
    variant.waitingLimit = undefined
    variant.updates = []
  })

  it('edits the complete-releases setting in the Downloads tab', async () => {
    window.location.hash = '#downloads'
    render(<Settings />)

    const toggle = await screen.findByRole('checkbox', { name: /^Alben vollständig halten/ })
    // An older backend without the field counts as on.
    expect(toggle.getAttribute('aria-checked')).toBe('true')
    expect(screen.getByText(/wird in jeden Albumordner kopiert/)).toBeDefined()
    expect(screen.getByText(/Ausschalten gilt nur für neue Aufträge und entfernt nichts/)).toBeDefined()

    fireEvent.click(screen.getByText('Alben vollständig halten'))
    await waitFor(() =>
      expect(
        screen.getByRole('checkbox', { name: /^Alben vollständig halten/ }).getAttribute('aria-checked'),
      ).toBe('false'),
    )
    fireEvent.click(screen.getByRole('button', { name: /Speichern/ }))

    await waitFor(() => expect(variant.updates.length).toBe(1))
    expect(variant.updates[0].complete_releases).toBe(false)
    // The neighbouring setting stays untouched.
    expect('subscription_include_appearances' in variant.updates[0]).toBe(false)
  })

  it('shows the automatic worker count and switches to a fixed one', async () => {
    variant.workers = { auto_workers: true, max_workers: 4, effective_workers: 5 }
    window.location.hash = '#downloads'
    render(<Settings />)

    const select = (await screen.findByLabelText('Parallele Verarbeitung')) as HTMLSelectElement
    expect(select.value).toBe('auto')
    expect(screen.getByText(/Mit eingerichteten Konten richtet sich die Zahl der Worker nach den gleichzeitig möglichen Downloads/)).toBeDefined()
    expect(screen.getByText('5')).toBeDefined()

    fireEvent.change(select, { target: { value: '8' } })
    fireEvent.click(screen.getByRole('button', { name: /Speichern/ }))

    await waitFor(() => expect(variant.updates.length).toBe(1))
    expect(variant.updates[0].auto_workers).toBe(false)
    expect(variant.updates[0].max_workers).toBe(8)
  })

  it('offers no automatic workers on an older backend', async () => {
    window.location.hash = '#downloads'
    render(<Settings />)

    const select = (await screen.findByLabelText('Parallele Verarbeitung')) as HTMLSelectElement
    expect(Array.from(select.options).some((o) => o.value === 'auto')).toBe(false)
    expect(select.options.length).toBe(16)
  })

  it('edits the limit of waiting jobs per user next to the workers', async () => {
    variant.waitingLimit = 50
    variant.workers = { auto_workers: true, max_workers: 4, effective_workers: 4 }
    window.location.hash = '#downloads'
    render(<Settings />)

    const input = (await screen.findByLabelText('Wartende Aufträge pro Benutzer')) as HTMLInputElement
    expect(input.value).toBe('50')
    expect(screen.getByText(/0 = unbegrenzt. Administratoren sind ausgenommen/)).toBeDefined()

    fireEvent.change(input, { target: { value: '1001' } })
    expect(input.getAttribute('aria-invalid')).toBe('true')
    expect(screen.getByText(/ganze Zahl von 0 bis 1000/)).toBeDefined()
    expect((screen.getByRole('button', { name: /Speichern/ }) as HTMLButtonElement).disabled).toBe(true)

    fireEvent.change(input, { target: { value: '0' } })
    fireEvent.click(screen.getByRole('button', { name: /Speichern/ }))
    await waitFor(() => expect(variant.updates.length).toBe(1))
    expect(variant.updates[0].max_waiting_jobs_per_user).toBe(0)
    expect('max_workers' in variant.updates[0]).toBe(false)
  })

  it('offers no waiting-job limit on an older backend', async () => {
    window.location.hash = '#downloads'
    render(<Settings />)
    await screen.findByLabelText('Parallele Verarbeitung')
    expect(screen.queryByLabelText('Wartende Aufträge pro Benutzer')).toBeNull()
  })

  it('shows a stored "off" for complete releases and turns it back on', async () => {
    variant.completeReleases = false
    window.location.hash = '#downloads'
    render(<Settings />)

    const toggle = await screen.findByRole('checkbox', { name: /^Alben vollständig halten/ })
    expect(toggle.getAttribute('aria-checked')).toBe('false')

    fireEvent.click(screen.getByText('Alben vollständig halten'))
    await waitFor(() =>
      expect(
        screen.getByRole('checkbox', { name: /^Alben vollständig halten/ }).getAttribute('aria-checked'),
      ).toBe('true'),
    )
    fireEvent.click(screen.getByRole('button', { name: /Speichern/ }))

    await waitFor(() => expect(variant.updates.length).toBe(1))
    expect(variant.updates[0].complete_releases).toBe(true)
  })

  it('edits the server-wide appearance setting in the Downloads tab', async () => {
    window.location.hash = '#downloads'
    render(<Settings />)

    const toggle = await screen.findByRole('checkbox', { name: /^Beteiligungen laden/ })
    // An older backend without the field counts as on.
    expect(toggle.getAttribute('aria-checked')).toBe('true')
    expect(
      screen.getByText(
        'Lädt bei Abos auch Releases anderer Künstler, an denen der abonnierte Künstler beteiligt ist. Gilt für alle Abos ohne eigene Einstellung.',
      ),
    ).toBeDefined()

    fireEvent.click(screen.getByText('Beteiligungen laden'))
    await waitFor(() =>
      expect(
        screen.getByRole('checkbox', { name: /^Beteiligungen laden/ }).getAttribute('aria-checked'),
      ).toBe('false'),
    )
    fireEvent.click(screen.getByRole('button', { name: /Speichern/ }))

    await waitFor(() => expect(variant.updates.length).toBe(1))
    expect(variant.updates[0].subscription_include_appearances).toBe(false)
  })

  it('shows a stored "off" and turns it back on', async () => {
    variant.includeAppearances = false
    window.location.hash = '#downloads'
    render(<Settings />)

    const toggle = await screen.findByRole('checkbox', { name: /^Beteiligungen laden/ })
    expect(toggle.getAttribute('aria-checked')).toBe('false')

    fireEvent.click(screen.getByText('Beteiligungen laden'))
    await waitFor(() =>
      expect(
        screen.getByRole('checkbox', { name: /^Beteiligungen laden/ }).getAttribute('aria-checked'),
      ).toBe('true'),
    )
    fireEvent.click(screen.getByRole('button', { name: /Speichern/ }))

    await waitFor(() => expect(variant.updates.length).toBe(1))
    expect(variant.updates[0].subscription_include_appearances).toBe(true)
  })

  it('marks the open section in the section navigation', async () => {
    render(<Settings />)

    const nav = screen.getByRole('navigation', { name: 'Einstellungsbereiche' })
    expect(nav.querySelector('[aria-current="page"]')?.textContent).toContain('Allgemein')
    expect(nav.querySelectorAll('[aria-current]').length).toBe(1)

    fireEvent.click(screen.getByRole('button', { name: /Speicher/i }))
    await waitFor(() =>
      expect(nav.querySelector('[aria-current="page"]')?.textContent).toContain('Speicher'),
    )
  })

  it('shows the startup configuration while loading and as soon as it arrived', async () => {
    render(<Settings />)

    expect(screen.getByText('Serverkonfiguration wird geladen')).toBeDefined()
    expect(await screen.findByText('Beim Start festgelegt')).toBeDefined()
    expect(screen.queryByText('Serverkonfiguration wird geladen')).toBeNull()
  })

  it('explains a failed configuration load and offers a retry on Allgemein', async () => {
    variant.settingsFail = true
    render(<Settings />)

    const alert = await screen.findByRole('alert')
    expect(alert.textContent).toContain('Unerwarteter Fehler')
    expect(screen.getByRole('button', { name: /Erneut versuchen/ })).toBeDefined()
    expect(screen.queryByText('Beim Start festgelegt')).toBeNull()
  })

  it('says so when the server reports no providers', async () => {
    variant.noProviders = true
    window.location.hash = '#providers'
    render(<Settings />)

    expect(await screen.findByText('Keine Provider gemeldet')).toBeDefined()
  })

  it('renders Servereinstellungen header and 4 local tabs', async () => {
    render(<Settings />)

    expect(screen.getByRole('heading', { level: 1, name: 'Servereinstellungen' })).toBeDefined()
    expect(screen.getByText('Konfiguration, Diagnose und Dienste verwalten.')).toBeDefined()

    // 4 Local Tabs
    expect(screen.getByRole('button', { name: /Allgemein/i })).toBeDefined()
    expect(screen.getByRole('button', { name: /Downloads/i })).toBeDefined()
    expect(screen.getByRole('button', { name: /Speicher/i })).toBeDefined()
    expect(screen.getByRole('button', { name: /Provider/i })).toBeDefined()
  })

  it('defaults to Allgemein tab showing Systemdiagnose', async () => {
    render(<Settings />)

    expect(screen.getByText('Systemdiagnose')).toBeDefined()
    expect(screen.queryByText('Downloads und Automatisierung')).toBeNull()
    expect(screen.queryByText('Speicher & Netzwerk-Storage')).toBeNull()
  })

  it('switches to Downloads tab when clicked', async () => {
    render(<Settings />)

    const downloadsTab = screen.getByRole('button', { name: /Downloads/i })
    fireEvent.click(downloadsTab)

    expect(window.location.hash).toBe('#downloads')
    expect(await screen.findByText('Downloads und Automatisierung')).toBeDefined()
    expect(screen.getByText('Bandbreite pro Titel')).toBeDefined()
    expect(screen.getByText(/Das Limit gilt für jeden yt-dlp-Aufruf pro Titel/)).toBeDefined()
    expect(screen.queryByText('Systemdiagnose')).toBeNull()
  })

  it('switches to Speicher tab when clicked', async () => {
    render(<Settings />)

    const storageTab = screen.getByRole('button', { name: /Speicher/i })
    fireEvent.click(storageTab)

    expect(window.location.hash).toBe('#storage')
    expect(await screen.findByText('Speicher & Netzwerk-Storage')).toBeDefined()
    expect(screen.queryByText('Systemdiagnose')).toBeNull()
  })

  it('switches to Provider tab when clicked', async () => {
    render(<Settings />)

    const providersTab = screen.getByRole('button', { name: /Provider/i })
    fireEvent.click(providersTab)

    expect(window.location.hash).toBe('#providers')
    expect(await screen.findByText('Woher Metadaten kommen und woher die Audioquellen.')).toBeDefined()
    expect(screen.getByText('YouTube Music')).toBeDefined()
    expect(screen.queryByText('Downloads und Automatisierung')).toBeNull()
  })

  it('respects initial hashes: #health, #updates, #startup, #downloads, #storage, #providers', async () => {
    // #updates -> general tab
    window.location.hash = '#updates'
    const { unmount: u1 } = render(<Settings />)
    expect(screen.getByText('System & Updates')).toBeDefined()
    u1()

    // #startup -> general tab
    window.location.hash = '#startup'
    const { unmount: u2 } = render(<Settings />)
    expect(screen.getByText('Systemdiagnose')).toBeDefined()
    u2()

    // #health -> general tab
    window.location.hash = '#health'
    const { unmount: u3 } = render(<Settings />)
    expect(screen.getByText('Systemdiagnose')).toBeDefined()
    u3()

    // #downloads -> downloads tab
    window.location.hash = '#downloads'
    const { unmount: u4 } = render(<Settings />)
    expect(await screen.findByText('Downloads und Automatisierung')).toBeDefined()
    u4()

    // #storage -> storage tab
    window.location.hash = '#storage'
    const { unmount: u5 } = render(<Settings />)
    expect(await screen.findByText('Speicher & Netzwerk-Storage')).toBeDefined()
    u5()

    // #providers -> providers tab
    window.location.hash = '#providers'
    const { unmount: u6 } = render(<Settings />)
    expect(await screen.findByText('Woher Metadaten kommen und woher die Audioquellen.')).toBeDefined()
    u6()
  })

  it('supports browser back/forward popstate navigation between tabs', async () => {
    window.location.hash = '#general'
    render(<Settings />)
    expect(screen.getByText('Systemdiagnose')).toBeDefined()

    // Simulate browser back/forward to #downloads
    window.location.hash = '#downloads'
    fireEvent(window, new Event('popstate'))
    expect(await screen.findByText('Downloads und Automatisierung')).toBeDefined()
    expect(screen.queryByText('Systemdiagnose')).toBeNull()

    // Simulate browser back to #general
    window.location.hash = '#health'
    fireEvent(window, new Event('popstate'))
    expect(await screen.findByText('Systemdiagnose')).toBeDefined()
    expect(screen.queryByText('Downloads und Automatisierung')).toBeNull()
  })
})
