import { afterEach, beforeEach, describe, expect, it, mock } from 'bun:test'
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react'

import { useContext } from 'react'

import * as player from '@/contexts/PlayerContext'
import { usePlayerProgressSelector } from '@/contexts/player-progress-store'
import { AudioEngine } from '@/lib/audio/engine'
import type { ListLetter } from '@/types/api'

// Other test files replace the player's hooks with fakes for the whole run
// (and with them the exports of PlayerContext). These tests play through
// the real player: its provider and contexts, read directly.
const { PlayerProvider, PlayerStateContext, PlayerActionsContext, PlayerProgressContext, PlayerContext } = player
const usePlayerState = () => useContext(PlayerStateContext)!
mock.module('@/hooks/usePlayer', () => ({
  ...player,
  usePlayer: () => useContext(PlayerContext)!,
  usePlayerState,
  usePlayerActions: () => useContext(PlayerActionsContext)!,
  usePlayerProgress: () => useContext(PlayerProgressContext)!,
  usePlayerProgressSelector,
}))

const { ListLayoutContext } = await import('@/components/library/list-layout')
const { readListPosition, saveListPosition } = await import('@/lib/library-positions')
const { navigate } = await import('@/lib/router')
const { parseLibraryFilters } = await import('@/lib/library-filters')
const { LibraryTracksList } = await import('@/components/library/LibraryTracksList')
const { Library } = await import('@/pages/Library')

/*
 * The library's long lists against a fake server that answers by position:
 * "p{n}" names row n (counted from one), as the index hands it out. The DOM
 * has no layout, so the list's sizes come from ListLayoutContext; the window
 * is 1024 × 768, which makes title rows 48 px and grids 4 columns wide.
 */

const TRACKS = 2500
const ARTISTS = 400
const CARD = 200 // card height; rows are 216 px apart with the gap
const ROW = 48

interface Call {
  path: string
  params: URLSearchParams
}
let calls: Call[] = []
let originalFetch: typeof fetch
const originalScrollTo = window.scrollTo.bind(window)

function positions(total: number) {
  const out: string[] = []
  for (let n = 1000; n <= total; n += 1000) out.push(`p${n}`)
  return out
}

/** Artists A to D, 100 each; nothing under '#' or E to Z. */
const ARTIST_LETTERS: ListLetter[] = ['A', 'B', 'C', 'D'].map((letter, i) => ({ letter, start: i * 100, count: 100 }))

function row(kind: string, i: number) {
  if (kind === 'artists') {
    const letter = 'ABCD'[Math.floor(i / 100)]
    return { id: `a${i}`, name: `${letter}rtist ${i}`, provider: 'deezer', release_count: 1, track_count: 3, total_size_bytes: 0, created_at: '' }
  }
  return {
    id: `t${i}`,
    release_id: `r${i}`,
    title: `Titel ${i}`,
    artists: ['Band'],
    album: 'Platte',
    duration_ms: 200000,
    lyrics_state: 'unknown',
    created_at: '',
  }
}

function json(data: unknown, meta?: unknown) {
  return new Response(JSON.stringify(meta ? { data, meta } : { data }), {
    status: 200,
    headers: { 'Content-Type': 'application/json' },
  })
}

function stubServer() {
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = new URL(String(input), 'http://localhost')
    calls.push({ path: url.pathname, params: url.searchParams })
    const index = url.pathname.match(/^\/api\/v1\/library\/index\/(\w+)$/)
    if (index) {
      if (failIndex) return new Response(JSON.stringify({ error: { code: 'INTERNAL', message: 'kaputt' } }), { status: 500 })
      const kind = index[1]!
      const total = kind === 'artists' ? ARTISTS : TRACKS
      const letters = kind === 'artists' && (url.searchParams.get('sort') ?? 'name') === 'name' ? ARTIST_LETTERS : []
      return json({ total, step: 1000, positions: positions(total), letters })
    }
    const list = url.pathname.match(/^\/api\/v1\/library\/(artists|releases|tracks)$/)
    if (list) {
      const kind = list[1]!
      const total = kind === 'artists' ? ARTISTS : kind === 'tracks' ? TRACKS : 0
      const after = url.searchParams.get('after') ?? ''
      const start = (after ? Number(after.slice(1)) : 0) + Number(url.searchParams.get('offset') ?? 0)
      const limit = Number(url.searchParams.get('limit') ?? 50)
      const items = []
      for (let i = start; i < Math.min(total, start + limit); i++) items.push(row(kind, i))
      return json(items, { count: items.length, limit, has_more: start + items.length < total })
    }
    if (url.pathname === '/api/v1/library/genres') return json([])
    if (url.pathname === '/api/v1/library/stats') return json({ total_artists: ARTISTS, total_releases: 0, total_tracks: TRACKS, total_bytes: 0 })
    return new Response(JSON.stringify({ error: { code: 'NOT_FOUND', message: 'nicht da' } }), { status: 404 })
  }) as typeof fetch
}

let failIndex = false
let queueIds: string[] = []
function QueueProbe() {
  const { queue } = usePlayerState()
  queueIds = queue.map((t) => t.id)
  return null
}

function open(url: string) {
  navigate(url, { replace: true })
  return render(
    <ListLayoutContext.Provider value={{ width: 1000, cardHeight: CARD, headerHeight: 0, bottomChrome: 0 }}>
      <PlayerProvider>
        <QueueProbe />
        <Library />
      </PlayerProvider>
    </ListLayoutContext.Provider>,
  )
}

/** happy-dom moves the window but fires no scroll event; a browser fires it soon after. */
function scrollToWithEvent(...args: [ScrollToOptions?] | [number, number]) {
  ;(originalScrollTo as (...a: unknown[]) => void)(...args)
  setTimeout(() => window.dispatchEvent(new Event('scroll')), 0)
}

async function scrollWindow(top: number) {
  await act(async () => {
    window.scrollTo({ top, left: 0 })
    await new Promise((resolve) => setTimeout(resolve, 5))
  })
}

// The player plays nothing here: the queue is what the tests look at.
const engine = AudioEngine.getInstance()
const engineMethods = { loadAndPlay: engine.loadAndPlay, load: engine.load, play: engine.play, pause: engine.pause }

const windowCalls = (kind: string) => calls.filter((c) => c.path === `/api/v1/library/${kind}` && c.params.has('after'))
const focused = () => document.activeElement as HTMLElement | null

beforeEach(async () => {
  calls = []
  failIndex = false
  queueIds = []
  originalFetch = globalThis.fetch
  window.sessionStorage.clear()
  window.scrollTo = scrollToWithEvent as typeof window.scrollTo
  engine.loadAndPlay = async () => {}
  engine.load = () => {}
  engine.play = async () => {}
  engine.pause = () => {}
  // Without layout the document has no height, and nothing could scroll.
  Object.defineProperty(document.documentElement, 'scrollHeight', { configurable: true, get: () => 10_000_000 })
  stubServer()
  await scrollWindow(0)
})

afterEach(() => {
  globalThis.fetch = originalFetch
  window.scrollTo = originalScrollTo
  delete (document.documentElement as { scrollHeight?: number }).scrollHeight
  Object.assign(engine, engineMethods)
})

describe('library lists', () => {
  it('opens an old page link at the first entry of that page and drops the parameter', async () => {
    open('/library?view=tracks&page=3')
    // Page 3 of 50 titles began with row 100: block 1, right behind the start.
    await waitFor(() => expect(windowCalls('tracks').some((c) => c.params.get('after') === '' && c.params.get('offset') === '100')).toBe(true))
    await waitFor(() => expect(window.location.search).not.toContain('page='))
    expect(window.location.search).toContain('view=tracks')
    await waitFor(() => expect(window.scrollY).toBe(100 * ROW))
    await waitFor(() => expect(screen.getByText('Titel 100')).toBeTruthy())
  })

  it('returns to where the list was left, deep down and before its rows have loaded', async () => {
    saveListPosition('tracks?', { item: 1500, offset: 12 })
    open('/library?view=tracks')
    await waitFor(() => expect(window.scrollY).toBe(1500 * ROW + 12))
    // The first requests for rows are the blocks around row 1500 (with a few
    // rows to spare above it), found through the index; none for the top.
    await waitFor(() => expect(windowCalls('tracks').length).toBeGreaterThan(1))
    const first = windowCalls('tracks')
      .slice(0, 2)
      .map((c) => `${c.params.get('after')}+${c.params.get('offset')}`)
    expect(first.sort()).toEqual(['p1000+400', 'p1000+500'])
    await waitFor(() => expect(screen.getByText('Titel 1500')).toBeTruthy())
    expect(screen.queryByText('Titel 0')).toBeNull()
  })

  it('remembers no position at the top of the page, so a reload shows heading and filters', async () => {
    open('/library?view=tracks')
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    expect(readListPosition('tracks?')).toBeNull()
    await scrollWindow(20 * ROW)
    await waitFor(() => expect(readListPosition('tracks?')?.item).toBe(20))
    await scrollWindow(0)
    await waitFor(() => expect(readListPosition('tracks?')).toBeNull())
  })

  it('starts at the top when a link leads to the library again, and returns on Back', async () => {
    const view = open('/library?view=tracks')
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    await scrollWindow(1500 * ROW)
    await waitFor(() => expect(readListPosition('tracks?')?.item).toBe(1500))
    view.unmount()
    navigate('/library/artists/a1')
    navigate('/library?view=tracks')
    expect(readListPosition('tracks?')).toBeNull()
    window.history.go(-2)
    await waitFor(() => expect(readListPosition('tracks?')?.item).toBe(1500))
  })

  it('returns to the place in the list on Back after a filter or another tab', async () => {
    open('/library?view=tracks&sort=title')
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    await scrollWindow(1500 * ROW)
    await waitFor(() => expect(readListPosition('tracks?sort=title')?.item).toBe(1500))
    fireEvent.click(screen.getByRole('button', { name: /Nur Favoriten/ }))
    await waitFor(() => expect(window.scrollY).toBe(0))
    window.history.back()
    await waitFor(() => expect(window.scrollY).toBe(1500 * ROW))
    await waitFor(() => expect(screen.getByText('Titel 1500')).toBeTruthy())

    fireEvent.click(screen.getByRole('button', { name: /^Künstler \(/ }))
    await waitFor(() => expect(screen.getByText('Artist 0', { exact: false })).toBeTruthy())
    // Artists cannot be sorted by title: the order stays behind.
    expect(window.location.search).toBe('?view=artists')
    expect(calls.some((c) => c.path.endsWith('/artists') && c.params.get('sort') === 'title')).toBe(false)
    window.history.back()
    await waitFor(() => expect(window.scrollY).toBe(1500 * ROW))
  })

  it('starts a list at the top when the filter changes', async () => {
    saveListPosition('tracks?', { item: 1500, offset: 0 })
    open('/library?view=tracks')
    await waitFor(() => expect(screen.getByText('Titel 1500')).toBeTruthy())
    fireEvent.click(screen.getByRole('button', { name: /Nur Favoriten/ }))
    await waitFor(() => expect(window.scrollY).toBe(0))
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
  })

  it('moves the focus with the keyboard and keeps the focused row in the page', async () => {
    open('/library?view=tracks')
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    const grid = screen.getByRole('grid', { name: 'Titel der Bibliothek' })
    expect(grid.getAttribute('aria-rowcount')).toBe(String(TRACKS + 1))
    // One Tab stop: the first row, nothing else in the rows.
    const stops = within(grid).getAllByRole('row').filter((r) => r.tabIndex === 0)
    expect(stops).toHaveLength(1)
    stops[0]!.focus()

    fireEvent.keyDown(focused()!, { key: 'ArrowDown' })
    await waitFor(() => expect(focused()?.getAttribute('aria-rowindex')).toBe('3'))
    fireEvent.keyDown(focused()!, { key: 'PageDown' })
    // 768 px of window hold 16 rows of 48 px.
    await waitFor(() => expect(focused()?.getAttribute('aria-rowindex')).toBe(String(1 + 16 + 2)))
    fireEvent.keyDown(focused()!, { key: 'End' })
    await waitFor(() => expect(focused()?.getAttribute('aria-rowindex')).toBe(String(TRACKS + 1)))
    expect(window.scrollY).toBeGreaterThan((TRACKS - 20) * ROW)
    fireEvent.keyDown(focused()!, { key: 'Home' })
    await waitFor(() => expect(focused()?.getAttribute('aria-rowindex')).toBe('2'))

    // Scrolled away with the mouse, the focused row stays in the page.
    await scrollWindow(1000 * ROW)
    expect(focused()?.getAttribute('aria-rowindex')).toBe('2')
    expect(document.body.contains(focused())).toBe(true)

    // Letters are the player's (M mutes): the list does not move on them.
    const before = focused()
    const letter = new KeyboardEvent('keydown', { key: 'm', bubbles: true, cancelable: true })
    before!.dispatchEvent(letter)
    expect(letter.defaultPrevented).toBe(true)
    expect(focused()).toBe(before)
  })

  it('plays from a row with Enter, from that title on in the list order', async () => {
    open('/library?view=tracks')
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    const rowEl = screen.getByText('Titel 5').closest('[role=row]') as HTMLElement
    rowEl.focus()
    fireEvent.keyDown(rowEl, { key: 'Enter' })
    // It starts with what is loaded and fetches the rest by position: 500 titles.
    await waitFor(() => expect(queueIds).toHaveLength(500))
    expect(queueIds[0]).toBe('t5')
    expect(queueIds[499]).toBe('t504')
  })

  it('keeps the selection by id when its rows leave the page', async () => {
    open('/library?view=tracks')
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    fireEvent.click(screen.getByRole('checkbox', { name: 'Titel 0 auswählen' }))
    fireEvent.click(screen.getByRole('checkbox', { name: 'Titel 3 auswählen' }))
    await scrollWindow(2000 * ROW)
    await waitFor(() => expect(screen.getByText('Titel 2000')).toBeTruthy())
    expect(screen.queryByText('Titel 0')).toBeNull()
    fireEvent.click(screen.getByRole('checkbox', { name: 'Titel 2001 auswählen' }))
    const region = screen.getByRole('region', { name: 'Ausgewählte Titel' })
    expect(within(region).getByText('3 ausgewählt')).toBeTruthy()
    fireEvent.click(within(region).getByRole('button', { name: 'Zur Warteschlange' }))
    await waitFor(() => expect(queueIds).toEqual(['t0', 't3', 't2001']))
  })

  it('marks selected rows and forgets a title once it is deleted', async () => {
    const list = (deletedTrackId: string | null) => (
      <ListLayoutContext.Provider value={{ width: 1000, cardHeight: CARD, headerHeight: 0, bottomChrome: 0 }}>
        <PlayerProvider>
          <LibraryTracksList
            filters={parseLibraryFilters(new URLSearchParams('view=tracks'))}
            updateUrl={() => {}}
            listKey="tracks?"
            opening={null}
            refreshToken={0}
            deletedTrackId={deletedTrackId}
            onTrackSelect={() => {}}
            onMetadataUpdated={() => {}}
          />
        </PlayerProvider>
      </ListLayoutContext.Provider>
    )
    navigate('/library?view=tracks', { replace: true })
    const view = render(list(null))
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    fireEvent.click(screen.getByRole('checkbox', { name: 'Titel 0 auswählen' }))
    fireEvent.click(screen.getByRole('checkbox', { name: 'Titel 3 auswählen' }))
    expect(document.querySelector('[data-item-index="3"]')?.getAttribute('aria-selected')).toBe('true')
    expect(document.querySelector('[data-item-index="2"]')?.getAttribute('aria-selected')).toBe('false')
    view.rerender(list('t3'))
    await waitFor(() => expect(screen.getByText('1 ausgewählt')).toBeTruthy())
  })

  it('says so when only the first rows could be loaded, and goes on after a retry', async () => {
    failIndex = true
    open('/library?view=tracks')
    await waitFor(() => expect(screen.getByText('Titel 0')).toBeTruthy())
    const alert = await screen.findByText('Die Liste konnte nicht vollständig geladen werden.')
    failIndex = false
    fireEvent.click(within(alert.parentElement!).getByRole('button', { name: 'Erneut versuchen' }))
    await waitFor(() => expect(screen.queryByText('Die Liste konnte nicht vollständig geladen werden.')).toBeNull())
    await waitFor(() => expect(screen.getByRole('grid').getAttribute('aria-rowcount')).not.toBe('-1'))
  })

  it('moves through a grid of cards with all four arrows', async () => {
    open('/library?view=artists')
    await waitFor(() => expect(screen.getByText('Artist 0', { exact: false })).toBeTruthy())
    const grid = screen.getByRole('grid', { name: /Künstler der Bibliothek/ })
    expect(grid.getAttribute('aria-colcount')).toBe('4')
    const first = grid.querySelector<HTMLElement>('[data-item-index="0"]')!
    first.focus()
    fireEvent.keyDown(first, { key: 'ArrowRight' })
    await waitFor(() => expect(focused()?.dataset.itemIndex).toBe('1'))
    fireEvent.keyDown(focused()!, { key: 'ArrowDown' })
    await waitFor(() => expect(focused()?.dataset.itemIndex).toBe('5'))
    fireEvent.keyDown(focused()!, { key: 'ArrowLeft' })
    await waitFor(() => expect(focused()?.dataset.itemIndex).toBe('4'))
    fireEvent.keyDown(focused()!, { key: 'ArrowUp' })
    await waitFor(() => expect(focused()?.dataset.itemIndex).toBe('0'))
  })

  it('jumps to a letter and marks the letter of the first visible entry', async () => {
    open('/library?view=artists')
    const bar = await screen.findByRole('toolbar', { name: 'Zu Anfangsbuchstabe springen' })
    const a = within(bar).getByRole('button', { name: 'A: 100 Künstler' })
    expect(a.getAttribute('aria-current')).toBe('true')
    // Letters without names stay, greyed out and without a jump.
    const z = within(bar).getByRole('button', { name: 'Z: keine Künstler' })
    expect(z.getAttribute('aria-disabled')).toBe('true')

    fireEvent.click(within(bar).getByRole('button', { name: 'C: 100 Künstler' }))
    // Entry 200 sits in row 50 of 4 columns; rows are 216 px apart.
    await waitFor(() => expect(window.scrollY).toBe(50 * (CARD + 16)))
    await waitFor(() =>
      expect(within(bar).getByRole('button', { name: 'C: 100 Künstler' }).getAttribute('aria-current')).toBe('true'),
    )
    expect(await screen.findByText('Crtist 200')).toBeTruthy()
  })

  it('has no letter bar for a list not sorted by a name', async () => {
    open('/library?view=artists&sort=recent')
    await waitFor(() => expect(screen.getByText('Artist 0', { exact: false })).toBeTruthy())
    expect(screen.queryByRole('toolbar', { name: 'Zu Anfangsbuchstabe springen' })).toBeNull()
  })
})
