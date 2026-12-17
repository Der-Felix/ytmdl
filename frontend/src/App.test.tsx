import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test'
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react'

import { AppContent } from './App'
import { Toaster } from '@/components/ui/toast'
import { AuthContext } from '@/contexts/auth-context'
import { loadArea, resetStoredArea, saveArea } from '@/lib/areas'
import { navigate } from '@/lib/router'

// Mock sub-page APIs. Keep the job hooks real so other tests can verify requests.
mock.module('@/hooks/usePlayer', () => ({
  usePlayer: () => ({
    currentTrack: null,
  }),
  usePlayerState: () => ({
    currentTrack: null,
  }),
  usePlayerProgress: () => ({
    currentTime: 0,
    duration: 0,
  }),
  usePlayerActions: () => ({}),
}))

mock.module('@/lib/api/users', () => ({
  listUsers: async () => ({ items: [], meta: { count: 0 } }),
}))

mock.module('@/lib/api/settings', () => ({
  getHealth: async () => ({
    version: '0.17.3',
    status: 'ok',
    checks: {},
  }),
  getSettings: async () => ({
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
  }),
  listProviders: async () => [],
}))

mock.module('@/lib/api/storage', () => ({
  getStorageStatus: async () => ({
    library: { status: 'healthy' },
    staging: {},
    queue: {},
  }),
}))

mock.module('@/lib/api/system', () => ({
  getUpdateStatus: async () => ({
    current_version: '0.17.3',
    latest_version: '0.17.3',
    state: 'up_to_date',
  }),
}))

mock.module('@/lib/api/playlists', () => ({
  listPlaylists: async () => [],
  getPlaylist: async () => ({
    id: 'pl-test',
    user_id: 'usr-admin',
    name: 'Test Playlist',
    description: '',
    track_count: 0,
    duration_ms: 0,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    tracks: [],
  }),
  createPlaylist: async () => ({}),
  updatePlaylist: async () => ({}),
  deletePlaylist: async () => ({}),
  addPlaylistTrack: async () => ({}),
  removePlaylistTrack: async () => ({}),
  reorderPlaylistTracks: async () => ({}),
  listFavorites: async () => [],
  listFavoriteIDs: async () => [],
  favoriteTrack: async () => {},
  unfavoriteTrack: async () => {},
}))

describe('App Layout Consolidation and Route Permissions', () => {
  const adminAuth = {
    user: {
      id: 'usr-admin',
      username: 'admin',
      display_name: 'Administrator',
      role: 'admin' as const,
      enabled: true,
      created_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
      last_login_at: null,
    },
    loading: false,
    setupRequired: false,
    isAdmin: true,
    login: async () => {},
    logout: async () => {},
    refresh: async () => {},
    checkSetup: async () => {},
  }

  const normalUserAuth = {
    ...adminAuth,
    user: {
      ...adminAuth.user,
      id: 'usr-member',
      username: 'member',
      display_name: 'Member',
      role: 'user' as const,
    },
    isAdmin: false,
  }

  const unauthenticatedAuth = {
    ...adminAuth,
    user: null,
    isAdmin: false,
  }

  let originalFetch: typeof fetch
  let originalEventSource: typeof EventSource

  beforeEach(() => {
    ;(window as any).happyDOM.setURL('http://localhost/')
    originalFetch = globalThis.fetch
    originalEventSource = globalThis.EventSource
    globalThis.EventSource = class {
      close() {}
      addEventListener() {}
      static readonly CLOSED = 2
    } as unknown as typeof EventSource
    globalThis.fetch = (async (input: RequestInfo | URL) => {
      const url = typeof input === 'string' ? input : input.toString()
      const parsed = new URL(url, 'http://localhost')
      if (parsed.pathname === '/api/v1/jobs') {
        return new Response(JSON.stringify({ data: [], meta: { count: 0, total: 0 } }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      }
      // The start pages and the subscriptions page: empty answers.
      if (['/api/v1/history', '/api/v1/library/mixes', '/api/v1/library/releases', '/api/v1/subscriptions'].includes(parsed.pathname)) {
        return new Response(JSON.stringify({ data: [], meta: { count: 0, total: 0 } }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      }
      if (parsed.pathname === '/api/v1/jobs/summary') {
        return new Response(JSON.stringify({ data: { active_jobs: 0, queued_jobs: 0 } }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        })
      }
      return originalFetch(input)
    }) as typeof fetch
  })

  afterEach(() => {
    globalThis.fetch = originalFetch
    globalThis.EventSource = originalEventSource
  })

  it('renders Users within AppShell (with sidebar and header) for admin on /users', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/users')

    render(
      <AuthContext.Provider value={adminAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )

    // Standard AppShell components should be present
    expect(screen.getByRole('navigation', { name: 'Hauptnavigation' })).toBeDefined()
    expect(screen.getByRole('link', { name: /Benutzerverwaltung/i }).getAttribute('aria-current')).toBe('page')

    // Users page content should be rendered
    expect(await screen.findByRole('heading', { level: 1, name: 'Benutzerverwaltung' })).toBeDefined()
    expect(screen.getByText('Erstelle und verwalte Benutzerkonten, Rollen und Zugriffsrechte.')).toBeDefined()

    // No old AdminLayout markers
    expect(screen.queryByText('Zurück zu YTMDL')).toBeNull()
  })

  it('renders NotFound within AppShell for non-admin on /users', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/users')

    render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )

    // Sidebar remains present
    expect(screen.getByRole('navigation', { name: 'Hauptnavigation' })).toBeDefined()

    // NotFound page should be rendered
    expect(await screen.findByRole('heading', { level: 1, name: 'Seite nicht gefunden' })).toBeDefined()
    expect(screen.queryByRole('heading', { level: 1, name: 'Benutzerverwaltung' })).toBeNull()
  })

  it('renders Settings within AppShell (with sidebar and header) for admin on /settings/server', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/settings/server')

    render(
      <AuthContext.Provider value={adminAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )

    expect(screen.getByRole('navigation', { name: 'Hauptnavigation' })).toBeDefined()
    expect(screen.getByRole('link', { name: /Servereinstellungen/i }).getAttribute('aria-current')).toBe('page')

    expect(await screen.findByRole('heading', { level: 1, name: 'Servereinstellungen' })).toBeDefined()
    expect(screen.getByText('Konfiguration, Diagnose und Dienste verwalten.')).toBeDefined()

    // No old AdminLayout markers
    expect(screen.queryByText('Zurück zu YTMDL')).toBeNull()
  })

  it('renders NotFound within AppShell for non-admin on /settings/server', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/settings/server')

    render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )

    expect(screen.getByRole('navigation', { name: 'Hauptnavigation' })).toBeDefined()
    expect(await screen.findByRole('heading', { level: 1, name: 'Seite nicht gefunden' })).toBeDefined()
    expect(screen.queryByRole('heading', { level: 1, name: 'Servereinstellungen' })).toBeNull()
  })

  it('renders Playlists page within AppShell on /playlists', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/playlists')

    render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )

    // The sidebar's entry; the bottom bar on phones names Playlists as well.
    const sidebar = screen.getByRole('navigation', { name: 'Hauptnavigation' })
    expect(within(sidebar).getByRole('link', { name: /Playlists/i }).getAttribute('aria-current')).toBe('page')
    expect(await screen.findByRole('heading', { level: 1, name: 'Playlists' })).toBeDefined()
  })

  it('renders Favorites page within AppShell on /favorites', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/favorites')

    render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )

    expect(screen.getByRole('navigation', { name: 'Hauptnavigation' })).toBeDefined()
    expect(screen.getByRole('link', { name: /Favoriten/i }).getAttribute('aria-current')).toBe('page')
    expect(await screen.findByRole('heading', { level: 1, name: 'Lieblingstitel' })).toBeDefined()
  })

  it('resolves / to the start page of the area last used', async () => {
    resetStoredArea()
    ;(window as any).happyDOM.setURL('http://localhost/')
    const first = render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )
    await waitFor(() => expect(window.location.pathname).toBe('/listen'))
    expect(await screen.findByRole('heading', { level: 1, name: 'Hören' })).toBeDefined()
    first.unmount()

    saveArea('download')
    ;(window as any).happyDOM.setURL('http://localhost/')
    render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )
    await waitFor(() => expect(window.location.pathname).toBe('/search'))
    expect(await screen.findByRole('heading', { level: 1, name: 'Übersicht' })).toBeDefined()
    resetStoredArea()
  })

  it('opens a deep link in its own area whatever was stored', async () => {
    saveArea('listen')
    ;(window as any).happyDOM.setURL('http://localhost/subscriptions')
    render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )
    const sidebar = screen.getByRole('navigation', { name: 'Hauptnavigation' })
    expect(within(sidebar).getByRole('link', { name: /Abonnements/ }).getAttribute('aria-current')).toBe('page')
    expect(within(sidebar).getByRole('link', { name: /Downloads/ })).toBeDefined()
    expect(within(sidebar).queryByRole('link', { name: /Für dich/ })).toBeNull()
    await waitFor(() => expect(loadArea()).toBe('download'))
    resetStoredArea()
  })

  it('renders standalone Login page without AppShell when not authenticated', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/dashboard')

    render(
      <AuthContext.Provider value={unauthenticatedAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )

    // No sidebar
    expect(screen.queryByRole('navigation', { name: 'Hauptnavigation' })).toBeNull()
    // Login form should be present
    expect(await screen.findByRole('heading', { level: 1, name: /Anmelden bei YTMDL/i })).toBeDefined()
  })

  it('makes no job request and opens no event stream on the sign-in screen', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/dashboard')
    const requested: string[] = []
    let streams = 0
    const baseFetch = globalThis.fetch
    const baseEventSource = globalThis.EventSource
    globalThis.fetch = ((input: RequestInfo | URL) => {
      requested.push(typeof input === 'string' ? input : input.toString())
      return baseFetch(input)
    }) as typeof fetch
    globalThis.EventSource = class {
      constructor() {
        streams++
      }
      close() {}
      addEventListener() {}
      static readonly CLOSED = 2
    } as unknown as typeof EventSource

    try {
      render(
        <AuthContext.Provider value={unauthenticatedAuth}>
          <Toaster>
            <AppContent />
          </Toaster>
        </AuthContext.Provider>,
      )
      await screen.findByRole('heading', { level: 1, name: /Anmelden bei YTMDL/i })
      const beforeShortcut = requested.length
      // The command menu belongs to the signed-in shell: its shortcut does
      // nothing here and asks the server for nothing.
      fireEvent.keyDown(window, { key: 'k', ctrlKey: true })
      await new Promise((resolve) => setTimeout(resolve, 50))

      expect(screen.queryByRole('dialog')).toBeNull()
      expect(requested.length).toBe(beforeShortcut)
      expect(requested.filter((url) => url.includes('/jobs'))).toEqual([])
      expect(streams).toBe(0)
    } finally {
      globalThis.fetch = baseFetch
      globalThis.EventSource = baseEventSource
    }
  })

  it('opens the command menu with Ctrl+K and offers the admin views only to admins', async () => {
    ;(window as any).happyDOM.setURL('http://localhost/playlists')

    const { unmount } = render(
      <AuthContext.Provider value={normalUserAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )
    await screen.findByRole('heading', { level: 1, name: 'Playlists' })
    fireEvent.keyDown(window, { key: 'k', ctrlKey: true })
    const dialog = await screen.findByRole('dialog')
    expect(within(dialog).getByRole('option', { name: 'Bibliothek' })).toBeDefined()
    expect(within(dialog).queryByRole('option', { name: 'Benutzerverwaltung' })).toBeNull()
    expect(within(dialog).queryByRole('option', { name: 'Servereinstellungen' })).toBeNull()
    unmount()

    render(
      <AuthContext.Provider value={adminAuth}>
        <AppContent />
      </AuthContext.Provider>,
    )
    await screen.findByRole('heading', { level: 1, name: 'Playlists' })
    fireEvent.click(screen.getAllByRole('button', { name: 'Suchen und Befehle' })[0]!)
    const adminDialog = await screen.findByRole('dialog')
    expect(within(adminDialog).getByRole('option', { name: 'Benutzerverwaltung' })).toBeDefined()

    // A search term becomes a library and a catalogue search.
    fireEvent.change(within(adminDialog).getByRole('combobox'), { target: { value: 'Radiohead' } })
    fireEvent.click(await within(adminDialog).findByRole('option', { name: /In der Bibliothek suchen/ }))
    expect(window.location.pathname + window.location.search).toBe('/library?q=Radiohead')
  })
})
