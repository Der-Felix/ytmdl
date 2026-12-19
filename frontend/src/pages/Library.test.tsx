import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'

import { Library } from './Library'
import { PlayerProvider } from '@/contexts/PlayerContext'
import { navigate } from '@/lib/router'
import type { LibraryArtist, LibraryRelease, LibraryStats, LibraryTrack, ScanResult } from '@/types/api'

interface Call {
  url: string
  method: string
  body: unknown
}

let calls: Call[] = []
let originalFetch: typeof fetch

type Routes = Record<string, () => { status?: number; body: unknown }>

function setTestURL(to: string) {
  const fullUrl = to.startsWith('http') ? to : `http://localhost${to}`
  if ((window as any).happyDOM?.setURL) {
    ;(window as any).happyDOM.setURL(fullUrl)
  }
  navigate(to, { replace: true })
}

function renderLibrary() {
  return render(
    <PlayerProvider>
      <Library />
    </PlayerProvider>
  )
}

function stubFetch(routes: Routes): Call[] {
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input.toString()
    const method = init?.method ?? 'GET'
    calls.push({
      url,
      method,
      body: init?.body ? JSON.parse(init.body as string) : undefined,
    })

    let pathname = url.split('?')[0]
    try {
      pathname = new URL(url, 'http://localhost').pathname
    } catch {}

    const key = `${method} ${pathname}`
    const route = routes[key] ?? routes[`${method} *`]
    if (!route) {
      if (originalFetch) return originalFetch(input, init)
      throw new Error(`no route for ${key}`)
    }

    const { status = 200, body } = route()
    return new Response(status === 204 ? null : JSON.stringify(body), {
      status,
      headers: { 'Content-Type': 'application/json' },
    })
  }) as typeof fetch
  return calls
}

function listIndex(total: number, letters: { letter: string; start: number; count: number }[] = []) {
  return { total, step: 1000, positions: [], letters }
}

function baseRoutes(): Routes {
  const artists: LibraryArtist[] = [
    {
      id: 'art-1',
      name: 'Daft Punk',
      provider: 'deezer',
      source_id: '27',
      source_url: '',
      release_count: 1,
      track_count: 14,
      total_size_bytes: 150_000_000,
      created_at: new Date().toISOString(),
    },
  ]
  const releases: LibraryRelease[] = [
    {
      id: 'rel-1',
      title: 'Discovery',
      artists: ['Daft Punk'],
      album_artist: 'Daft Punk',
      release_type: 'album',
      year: 2001,
      track_count: 14,
      track_count_in_library: 14,
      total_size_bytes: 150_000_000,
      created_at: new Date().toISOString(),
    },
  ]
  const tracks: LibraryTrack[] = [
    {
      id: 'trk-1',
      release_id: 'rel-1',
      title: 'One More Time',
      artists: ['Daft Punk'],
      album: 'Discovery',
      duration_ms: 320000,
      lyrics_state: 'available_synced',
      codec: 'opus',
      bitrate_kbps: 160,
      created_at: new Date().toISOString(),
    },
  ]
  const stats: LibraryStats = {
    total_artists: 1,
    total_releases: 1,
    total_tracks: 14,
    total_files: 14,
    total_bytes: 150_000_000,
    healthy_count: 14,
    issue_count: 0,
    codec_breakdown: { opus: 14 },
    lyrics_coverage: {
      available_synced: 10,
      available_plain: 2,
      instrumental: 1,
      not_found: 1,
      unknown: 0,
    },
  }
  const scanResult: ScanResult = {
    id: 'scan-1',
    status: 'completed',
    started_at: new Date().toISOString(),
    duration_ms: 450,
    files_scanned: 14,
    summary: {
      total_files_scanned: 14,
      healthy: 14,
      missing_files: 0,
      orphan_files: 0,
      invalid_files: 0,
      metadata_mismatches: 0,
      duplicate_files: 0,
    },
    issues: [],
  }

  return {
    'GET /api/v1/library/artists': () => ({ body: { data: artists, meta: { count: 1, total: 1 } } }),
    'GET /api/v1/library/releases': () => ({ body: { data: releases, meta: { count: 1, total: 1 } } }),
    'GET /api/v1/library/tracks': () => ({ body: { data: tracks, meta: { count: 1, total: 1 } } }),
    // The lists load by position: the index tells their length and letters.
    'GET /api/v1/library/index/artists': () => ({ body: { data: listIndex(1, [{ letter: 'D', start: 0, count: 1 }]) } }),
    'GET /api/v1/library/index/releases': () => ({ body: { data: listIndex(1) } }),
    'GET /api/v1/library/index/tracks': () => ({ body: { data: listIndex(1) } }),
    'GET /api/v1/library/genres': () => ({ body: { data: [] } }),
    'GET /api/v1/library/stats': () => ({ body: { data: stats } }),
    'GET /api/v1/library/scan': () => ({ body: { data: scanResult } }),
    'POST /api/v1/library/scan': () => ({ body: { data: scanResult } }),
    'GET /api/v1/library/audits/current': () => ({
      body: {
        data: {
          id: 'run-1',
          mode: 'quick',
          status: 'completed',
          started_at: new Date().toISOString(),
          scanned: 14,
          total: 14,
          findings_count: 0,
          created_at: new Date().toISOString(),
        },
      },
    }),
    'GET /api/v1/library/audits/run-1/findings': () => ({
      body: { data: [], meta: { count: 0, total: 0 } },
    }),
  }
}

describe('Library Page', () => {
  beforeEach(() => {
    calls = []
    originalFetch = globalThis.fetch
    setTestURL('/')
  })

  afterEach(() => {
    globalThis.fetch = originalFetch
  })

  it('renders library overview, stats and release cards', async () => {
    stubFetch(baseRoutes())

    renderLibrary()

    try {
      await waitFor(() => {
        expect(screen.getByText('Discovery')).toBeTruthy()
      })
    } catch (e) {
      console.error('INNER HTML IS:\n', document.body.innerHTML)
      throw e
    }
  })

  it('triggers a library scan when clicking the scan button', async () => {
    stubFetch(baseRoutes())

    renderLibrary()

    await waitFor(() => {
      expect(screen.getByText('Discovery')).toBeTruthy()
    })

    const manage = screen.getByRole('button', { name: 'Verwalten' })
    expect(manage.getAttribute('aria-expanded')).toBe('false')
    fireEvent.click(manage)
    expect(manage.getAttribute('aria-expanded')).toBe('true')
    const scanBtn = screen.getByRole('button', { name: /^Scan$/i })
    fireEvent.click(scanBtn)

    await waitFor(() => {
      const scanCalls = calls.filter((c) => c.method === 'POST' && c.url.includes('/library/scan'))
      expect(scanCalls.length).toBeGreaterThan(0)
    })
  })

  it('displays maintenance audit results and findings', async () => {
    const routes = baseRoutes()
    routes['GET /api/v1/library/audits/current'] = () => ({
      body: {
        data: {
          id: 'run-2',
          mode: 'deep',
          status: 'completed',
          started_at: new Date().toISOString(),
          scanned: 15,
          total: 15,
          findings_count: 1,
          created_at: new Date().toISOString(),
        },
      },
    })
    routes['GET /api/v1/library/audits/run-2/findings'] = () => ({
      body: {
        data: [
          {
            id: 'find-1',
            run_id: 'run-2',
            finding_code: 'PATH_MISMATCH',
            severity: 'info',
            relative_path: 'Daft Punk/Discovery/02 - Aerodynamic.opus',
            track_id: 'trk-2',
            artist_name: 'Daft Punk',
            track_title: 'Aerodynamic',
            suggested_action: 'MOVE_CANONICAL',
            evidence: {
              level: 'EXACT_CATALOG_ID',
              expected_path: 'Daft Punk/2001 - Discovery/02 - Aerodynamic.opus',
              details: 'File path differs from current canonical library layout.',
            },
            created_at: new Date().toISOString(),
          },
        ],
        meta: { count: 1, total: 1 },
      },
    })

    routes['GET /api/v1/library/complete-releases'] = () => ({
      body: { data: { state: 'idle', setting_enabled: true, progress: { done: 0, total: 0 } } },
    })

    stubFetch(routes)

    renderLibrary()

    fireEvent.click(screen.getByRole('button', { name: 'Verwalten' }))
    const wartungBtn = screen.getByRole('button', { name: /Wartung/i })
    fireEvent.click(wartungBtn)

    await waitFor(() => {
      expect(screen.getByText('Bibliotheks-Integritätsprüfung')).toBeTruthy()
      expect(screen.getByText('Daft Punk/Discovery/02 - Aerodynamic.opus')).toBeTruthy()
      expect(screen.getAllByText('PATH_MISMATCH').length).toBeGreaterThan(0)
      expect(screen.getByText('Pfad korrigieren')).toBeTruthy()
      expect(screen.getByRole('heading', { name: 'Alben vervollständigen' })).toBeTruthy()
    })
  })

  it('switches to tracks tab with query on search submit', async () => {
    stubFetch(baseRoutes())

    renderLibrary()

    const searchInput = screen.getByRole('searchbox')
    fireEvent.change(searchInput, { target: { value: 'Discovery' } })
    const form = searchInput.closest('form')!
    fireEvent.submit(form)

    await waitFor(() => {
      expect(screen.getByText(/Suche: „Discovery“/i)).toBeTruthy()
      const trackCalls = calls.filter((c) => c.url.includes('/library/tracks') && c.url.includes('q=Discovery'))
      expect(trackCalls.length).toBeGreaterThan(0)
    })
  })

  it('toggles favorites filter in tracks tab', async () => {
    stubFetch(baseRoutes())

    renderLibrary()

    // Switch to Titel tab
    const tracksBtn = screen.getByRole('button', { name: /Titel/i })
    fireEvent.click(tracksBtn)

    await waitFor(() => {
      expect(screen.getByText('One More Time')).toBeTruthy()
    })

    const favToggle = screen.getByRole('button', { name: /Nur Favoriten/i })
    fireEvent.click(favToggle)

    await waitFor(() => {
      const favCalls = calls.filter((c) => c.url.includes('/library/tracks') && c.url.includes('favorite=true'))
      expect(favCalls.length).toBeGreaterThan(0)
    })
  })

  it('renders filter chips and resets filters when clicking Filter zurücksetzen', async () => {
    stubFetch(baseRoutes())

    // Start with a filtered URL
    setTestURL('/library?view=tracks&q=Daft&favorite=true')

    renderLibrary()

    await waitFor(() => {
      expect(screen.getByText(/Suche: „Daft“/i)).toBeTruthy()
      expect(screen.getAllByText(/Nur Favoriten/i).length).toBeGreaterThan(0)
    })

    const resetBtn = screen.getByRole('button', { name: /Filter zurücksetzen/i })
    fireEvent.click(resetBtn)

    await waitFor(() => {
      expect(screen.queryByText(/Suche: „Daft“/i)).toBeNull()
      const cleanCalls = calls.filter((c) => c.url.includes('/library/tracks') && !c.url.includes('favorite=true') && !c.url.includes('q='))
      expect(cleanCalls.length).toBeGreaterThan(0)
    })
  })

  it('displays empty state with reset button when search has no results', async () => {
    const routes = baseRoutes()
    routes['GET /api/v1/library/tracks'] = () => ({
      body: { data: [], meta: { count: 0, total: 0 } },
    })
    routes['GET /api/v1/library/index/tracks'] = () => ({ body: { data: listIndex(0) } })
    stubFetch(routes)

    setTestURL('/library?view=tracks&q=Nonexistent')

    renderLibrary()

    await waitFor(() => {
      expect(screen.getByText('Keine Treffer für deine Suche')).toBeTruthy()
      expect(screen.getByText('Keine Titel für „Nonexistent“ mit den ausgewählten Filtern gefunden.')).toBeTruthy()
    })

    const resetBtns = screen.getAllByRole('button', { name: /Filter zurücksetzen/i })
    expect(resetBtns.length).toBeGreaterThan(0)
    fireEvent.click(resetBtns[0])

    await waitFor(() => {
      expect(screen.queryByText('Keine Titel für „Nonexistent“ mit den ausgewählten Filtern gefunden.')).toBeNull()
    })
  })
})

describe('library genre navigation', () => {
  it('filters on the server, resets pagination and preserves genre across tabs', async () => {
    setTestURL('/library?view=artists&page=2')
    stubFetch({ ...baseRoutes(), 'GET /api/v1/library/genres': () => ({ body: { data: ['Hip-Hop'] } }) })
    renderLibrary()
    await waitFor(() => expect(screen.getByRole('option', { name: 'Hip-Hop' })).toBeTruthy())
    fireEvent.change(screen.getByRole('combobox', { name: 'Genre' }), { target: { value: 'genre:Hip-Hop' } })
    await waitFor(() => expect(calls.some((call) => call.url.includes('/library/artists?') && call.url.includes('genre=Hip-Hop') && !call.url.includes('offset=24'))).toBe(true))
    expect(window.location.search).not.toContain('page=')
    fireEvent.click(screen.getByRole('button', { name: /^Titel/ }))
    await waitFor(() => expect(calls.some((call) => call.url.includes('/library/tracks?') && call.url.includes('genre=Hip-Hop'))).toBe(true))
    fireEvent.change(screen.getByRole('combobox', { name: 'Genre' }), { target: { value: 'missing' } })
    await waitFor(() => expect(calls.some((call) => call.url.includes('/library/tracks?') && call.url.includes('genre_missing=true') && !call.url.includes('genre=Hip-Hop'))).toBe(true))
  })
})
