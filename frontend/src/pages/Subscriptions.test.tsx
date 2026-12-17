import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'

import { Subscriptions } from './Subscriptions'
import { AsRole } from '@/test/auth'
import type { Subscription } from '@/types/api'

function subscription(overrides: Partial<Subscription> = {}): Subscription {
  return {
    id: 'sub-1',
    provider: 'deezer',
    artist_source_id: '27',
    artist_name: 'Daft Punk',
    enabled: true,
    auto_download: false,
    last_sync_at: new Date(Date.now() - 3600_000).toISOString(),
    next_sync_at: new Date(Date.now() + 3600_000).toISOString(),
    last_sync_status: 'success',
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
    syncing: false,
    ...overrides,
  }
}

interface Call {
  url: string
  method: string
  body: unknown
}

let calls: Call[] = []
let originalFetch: typeof fetch
let originalEventSource: typeof EventSource

type Routes = Record<string, () => { status?: number; body: unknown }>

function stubFetch(routes: Routes): Call[] {
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input.toString()
    const method = init?.method ?? 'GET'
    calls.push({
      url,
      method,
      body: init?.body ? JSON.parse(init.body as string) : undefined,
    })

    const key = `${method} ${url.split('?')[0]}`
    const route = routes[key]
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

function listing(items: Subscription[]): Routes {
  return {
    'GET /api/v1/subscriptions': () => ({
      body: { data: items, meta: { count: items.length } },
    }),
  }
}

beforeEach(() => {
  calls = []
  originalFetch = globalThis.fetch
  originalEventSource = globalThis.EventSource
  globalThis.EventSource = class {
    close() {}
    addEventListener() {}
    onopen = null
    onerror = null
    readyState = 0
    static readonly CLOSED = 2
  } as unknown as typeof EventSource
})

afterEach(() => {
  globalThis.fetch = originalFetch
  globalThis.EventSource = originalEventSource
})

describe('Subscriptions page', () => {
  it('announces the loading state', () => {
    globalThis.fetch = (() => new Promise(() => {})) as unknown as typeof fetch

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    const region = screen.getByRole('status')
    expect(region.getAttribute('aria-busy')).toBe('true')
    expect(region.textContent).toContain('Abonnements werden geladen')
  })

  it('lists the watched artists with their state', async () => {
    stubFetch(
      listing([
        subscription(),
        subscription({
          id: 'sub-2',
          artist_source_id: '99',
          artist_name: 'Kevin MacLeod',
          provider: 'ytmusic',
          auto_download: true,
          enabled: false,
          last_sync_status: 'partial',
        }),
      ]),
    )

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    expect(await screen.findByText('Daft Punk')).toBeDefined()
    expect(screen.getByText('Kevin MacLeod')).toBeDefined()
    expect(screen.getByText('deezer')).toBeDefined()
    expect(screen.getByText('ytmusic')).toBeDefined()
    expect(screen.getByText('Erfolgreich')).toBeDefined()
    expect(screen.getByText('Teilweise')).toBeDefined()
    expect(screen.getByText('Pausiert')).toBeDefined()
    expect(screen.getByText('Automatische Downloads')).toBeDefined()
    expect(screen.getByRole('combobox', { name: 'Nach automatischen Downloads filtern' })).toBeDefined()
  })

  it('points at Discover when nothing is watched yet', async () => {
    stubFetch(listing([]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    expect(await screen.findByText('Noch keine Abonnements')).toBeDefined()
    expect(screen.getByRole('link', { name: 'Künstler entdecken' })).toBeDefined()
  })

  it('shows a failed listing with a retry', async () => {
    stubFetch({
      'GET /api/v1/subscriptions': () => ({
        status: 500,
        body: { error: { code: 'INTERNAL_ERROR', message: 'Datenbankfehler.' } },
      }),
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    const alert = await screen.findByRole('alert')
    expect(alert.textContent).toContain('Unerwarteter Fehler')
    expect(screen.getByRole('button', { name: /Erneut versuchen/ })).toBeDefined()
  })

  it('starts a check for one subscription', async () => {
    const recorded = stubFetch({
      ...listing([subscription()]),
      'POST /api/v1/subscriptions/sub-1/sync': () => ({
        status: 202,
        body: { data: subscription({ syncing: true }) },
      }),
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.click(await screen.findByRole('button', { name: /Jetzt prüfen/ }))

    await waitFor(() => {
      expect(
        recorded.some((call) => call.url.endsWith('/subscriptions/sub-1/sync')),
      ).toBe(true)
    })
    expect(await screen.findByText('Wird geprüft')).toBeDefined()
  })

  it('switches auto download on', async () => {
    const recorded = stubFetch({
      ...listing([subscription()]),
      'PATCH /api/v1/subscriptions/sub-1': () => ({
        body: { data: subscription({ auto_download: true }) },
      }),
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.click(await screen.findByRole('checkbox'))

    await waitFor(() => {
      expect(recorded.find((call) => call.method === 'PATCH')?.body).toEqual({
        auto_download: true,
      })
    })
    expect(await screen.findByText('Automatische Downloads')).toBeDefined()
  })

  it('offers the three-way appearance choice, naming the server-wide value', async () => {
    stubFetch(
      listing([
        subscription({ include_appearances: null, effective_include_appearances: false }),
      ]),
    )

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.click(
      await screen.findByRole('button', { name: 'Filter und Priorität für Daft Punk' }),
    )

    const choice = (await screen.findByLabelText('Beteiligungen laden:')) as HTMLSelectElement
    expect(choice.tagName).toBe('SELECT')
    expect(choice.value).toBe('setting')
    // A subscription that follows the setting already tells what it is.
    expect(Array.from(choice.options).map((option) => option.textContent)).toEqual([
      'Wie in den Einstellungen (aus)',
      'Immer laden',
      'Nie laden',
    ])
    const help = document.getElementById(choice.getAttribute('aria-describedby') ?? '')
    expect(help?.textContent).toBe(
      'Lädt auch Releases anderer Künstler, an denen dieser Künstler beteiligt ist.',
    )
  })

  it('treats a subscription from an older backend as following the setting', async () => {
    stubFetch(listing([subscription()]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    await screen.findByText('Daft Punk')
    expect(screen.queryByText(/nur eigene Releases/)).toBeNull()
    fireEvent.click(screen.getByRole('button', { name: 'Filter und Priorität für Daft Punk' }))

    const choice = (await screen.findByLabelText('Beteiligungen laden:')) as HTMLSelectElement
    expect(choice.value).toBe('setting')
    expect(choice.options[0].textContent).toBe('Wie in den Einstellungen')
  })

  it('shows "nur eigene Releases" in the summary when the effective value is off', async () => {
    stubFetch(
      listing([
        // Off through the server-wide setting, without a choice of its own.
        subscription({ include_appearances: null, effective_include_appearances: false }),
        // An own "Immer laden" wins over a setting that is off.
        subscription({
          id: 'sub-2',
          artist_source_id: '99',
          artist_name: 'Kevin MacLeod',
          include_appearances: true,
          effective_include_appearances: true,
        }),
      ]),
    )

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    expect((await screen.findAllByText('Standard, nur eigene Releases')).length).toBe(1)
    expect(screen.getByText('Kevin MacLeod')).toBeDefined()
  })

  it('selects the opening value of an own choice', async () => {
    stubFetch({
      ...listing([
        subscription({ include_appearances: false, effective_include_appearances: false }),
      ]),
      'GET /api/v1/settings': () => ({ body: { data: { subscription_include_appearances: true } } }),
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.click(
      await screen.findByRole('button', { name: 'Filter und Priorität für Daft Punk' }),
    )

    const choice = (await screen.findByLabelText('Beteiligungen laden:')) as HTMLSelectElement
    expect(choice.value).toBe('never')
    expect(choice.options[0].textContent).toMatch(/^Wie in den Einstellungen/)
  })

  for (const [option, sent] of [
    ['never', false],
    ['always', true],
  ] as const) {
    it(`saves include_appearances: ${sent} from the settings dialog`, async () => {
      const recorded = stubFetch({
        ...listing([
          subscription({ include_appearances: null, effective_include_appearances: true }),
        ]),
        'PATCH /api/v1/subscriptions/sub-1': () => ({
          body: {
            data: subscription({ include_appearances: sent, effective_include_appearances: sent }),
          },
        }),
      })

      render(<AsRole role="admin"><Subscriptions /></AsRole>)
      fireEvent.click(
        await screen.findByRole('button', { name: 'Filter und Priorität für Daft Punk' }),
      )
      fireEvent.change(await screen.findByLabelText('Beteiligungen laden:'), {
        target: { value: option },
      })
      fireEvent.click(screen.getByRole('button', { name: 'Speichern' }))

      await waitFor(() => {
        expect(
          (recorded.find((call) => call.method === 'PATCH')?.body as Record<string, unknown>)
            ?.include_appearances,
        ).toBe(sent)
      })
      if (!sent) {
        expect((await screen.findAllByText('Standard, nur eigene Releases')).length).toBe(1)
      }
    })
  }

  it('sends null to go back to following the setting', async () => {
    const recorded = stubFetch({
      ...listing([
        subscription({ include_appearances: false, effective_include_appearances: false }),
      ]),
      'GET /api/v1/settings': () => ({ body: { data: { subscription_include_appearances: true } } }),
      'PATCH /api/v1/subscriptions/sub-1': () => ({
        body: {
          data: subscription({ include_appearances: null, effective_include_appearances: true }),
        },
      }),
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.click(
      await screen.findByRole('button', { name: 'Filter und Priorität für Daft Punk' }),
    )
    fireEvent.change(await screen.findByLabelText('Beteiligungen laden:'), {
      target: { value: 'setting' },
    })
    fireEvent.click(screen.getByRole('button', { name: 'Speichern' }))

    await waitFor(() => {
      const body = recorded.find((call) => call.method === 'PATCH')?.body as Record<string, unknown>
      expect(body !== undefined && 'include_appearances' in body).toBe(true)
      expect(body.include_appearances).toBeNull()
    })
    await waitFor(() => expect(screen.queryByText(/nur eigene Releases/)).toBeNull())
  })

  it('pauses and resumes a subscription', async () => {
    let enabled = true
    const recorded = stubFetch({
      'GET /api/v1/subscriptions': () => ({
        body: { data: [subscription({ enabled })], meta: { count: 1 } },
      }),
      'PATCH /api/v1/subscriptions/sub-1': () => {
        enabled = !enabled
        return { body: { data: subscription({ enabled }) } }
      },
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.click(await screen.findByRole('button', { name: 'Pausieren' }))

    await waitFor(() => {
      expect(recorded.find((call) => call.method === 'PATCH')?.body).toEqual({
        enabled: false,
      })
    })
    expect(await screen.findByRole('button', { name: 'Fortsetzen' })).toBeDefined()
  })

  it('asks before removing a subscription, then removes it', async () => {
    let removed = false
    const recorded = stubFetch({
      'GET /api/v1/subscriptions': () => ({
        body: {
          data: removed ? [] : [subscription()],
          meta: { count: removed ? 0 : 1 },
        },
      }),
      // 204 No Content, exactly as the backend answers it.
      'DELETE /api/v1/subscriptions/sub-1': () => {
        removed = true
        return { status: 204, body: null }
      },
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    // The first click only arms the confirmation; nothing is sent yet.
    fireEvent.click(
      await screen.findByRole('button', { name: 'Daft Punk entfernen' }),
    )
    expect(recorded.some((call) => call.method === 'DELETE')).toBe(false)

    fireEvent.click(
      screen.getByRole('button', { name: 'Daft Punk wirklich entfernen' }),
    )

    await waitFor(() => {
      expect(recorded.some((call) => call.method === 'DELETE')).toBe(true)
    })

    // A body-less success is still a success: the row goes and no failure is
    // reported. Asserting only that the request was sent is what let a client
    // that rejected 204 pass this test before.
    expect(await screen.findByText('Noch keine Abonnements')).toBeDefined()
    expect(screen.queryByRole('alert')).toBeNull()
  })

  it('keeps a failed action next to the row it belongs to', async () => {
    stubFetch({
      ...listing([subscription()]),
      'POST /api/v1/subscriptions/sub-1/sync': () => ({
        status: 409,
        body: {
          error: {
            code: 'ALREADY_EXISTS',
            message: 'Eine Synchronisation läuft bereits.',
          },
        },
      }),
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.click(await screen.findByRole('button', { name: /Jetzt prüfen/ }))

    const alert = await screen.findByRole('alert')
    expect(alert.textContent).toContain('Eine Synchronisation läuft bereits.')
    // The row survives the failure.
    expect(screen.getByText('Daft Punk')).toBeDefined()
  })

  it('shows the stored error of a failed run', async () => {
    stubFetch(
      listing([
        subscription({
          last_sync_status: 'failed',
          last_error: 'Deezer hat nicht geantwortet.',
        }),
      ]),
    )

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    expect(await screen.findByText('Deezer hat nicht geantwortet.')).toBeDefined()
    expect(screen.getByText('Fehlgeschlagen')).toBeDefined()
  })
})

describe('Subscriptions header', () => {
  it('uses the German plural of "Künstler", which is "Künstler"', async () => {
    stubFetch(listing([subscription(), subscription({ id: 'sub-2' })]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    expect(
      await screen.findByText('2 Künstler werden auf neue Veröffentlichungen geprüft.'),
    ).toBeDefined()
  })

  it('uses the singular verb for a single subscription', async () => {
    stubFetch(listing([subscription()]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    expect(
      await screen.findByText('1 Künstler wird auf neue Veröffentlichungen geprüft.'),
    ).toBeDefined()
  })
})

describe('sync completion', () => {
  it('refreshes the finished row without blanking the list', async () => {
    // The page listens on the shared stream, so the test needs a real handle
    // on the EventSource it opens.
    let dispatch: ((type: string, data: unknown) => void) | null = null

    globalThis.EventSource = class {
      private listeners = new Map<string, ((e: MessageEvent) => void)[]>()
      constructor() {
        dispatch = (type, data) => {
          for (const fn of this.listeners.get(type) ?? []) {
            fn(new MessageEvent(type, { data: JSON.stringify(data) }))
          }
        }
      }
      addEventListener(type: string, fn: (e: MessageEvent) => void) {
        this.listeners.set(type, [...(this.listeners.get(type) ?? []), fn])
      }
      close() {}
      onopen = null
      onerror = null
      readyState = 1
      static readonly CLOSED = 2
    } as unknown as typeof EventSource

    const recorded = stubFetch({
      ...listing([subscription({ syncing: true }), subscription({ id: 'sub-2' })]),
      'GET /api/v1/subscriptions/sub-1': () => ({
        body: {
          data: { subscription: subscription({ last_sync_status: 'partial' }) },
        },
      }),
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    expect(await screen.findByText('Wird geprüft')).toBeDefined()

    dispatch?.('subscription.sync.completed', {
      type: 'subscription.sync.completed',
      time: new Date().toISOString(),
      subscription_id: 'sub-1',
    })

    // The finished row picks up its new status...
    expect(await screen.findByText('Teilweise')).toBeDefined()

    // ...through a single-row fetch, not a full listing reload, so the rest of
    // the list is never put back into its loading state.
    await waitFor(() => {
      expect(
        recorded.some((call) => call.url.includes('/subscriptions/sub-1')),
      ).toBe(true)
    })
    const listings = recorded.filter(
      (call) => call.method === 'GET' && /\/subscriptions(\?|$)/.test(call.url),
    )
    expect(listings.length).toBe(1)
    expect(screen.queryByRole('status')).toBeNull()
  })
})

describe('Subscriptions page filters and labels', () => {
  it('explains an empty filter result and resets the filters', async () => {
    stubFetch(listing([subscription()]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    fireEvent.change(await screen.findByLabelText('Künstler suchen'), {
      target: { value: 'zzz' },
    })

    expect(await screen.findByText('Keine passenden Abonnements')).toBeDefined()
    fireEvent.click(screen.getByRole('button', { name: 'Filter zurücksetzen' }))

    expect(await screen.findByText('Daft Punk')).toBeDefined()
    expect((screen.getByLabelText('Künstler suchen') as HTMLInputElement).value).toBe('')
  })

  it('labels the filter controls, the search reset and the row controls', async () => {
    stubFetch(listing([subscription()]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    const search = (await screen.findByLabelText('Künstler suchen')) as HTMLInputElement

    for (const name of [
      'Nach Status filtern',
      'Nach Zustand filtern',
      'Nach automatischen Downloads filtern',
      'Sortierung',
    ]) {
      expect(screen.getByLabelText(name).tagName).toBe('SELECT')
    }
    expect(screen.getAllByLabelText('Automatische Downloads für Daft Punk').length).toBeGreaterThan(0)
    expect(screen.getByRole('button', { name: 'Filter und Priorität für Daft Punk' })).toBeDefined()
    expect(screen.queryByRole('button', { name: 'Suche leeren' })).toBeNull()

    fireEvent.change(search, { target: { value: 'daft' } })
    fireEvent.click(screen.getByRole('button', { name: 'Suche leeren' }))
    expect(search.value).toBe('')
  })

  it('reports the selection state of the row and the select-all control', async () => {
    stubFetch(listing([subscription()]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    const row = await screen.findByRole('button', { name: 'Daft Punk auswählen' })
    const all = screen.getByRole('button', { name: 'Alle auswählen' })
    expect(row.getAttribute('aria-pressed')).toBe('false')

    fireEvent.click(row)

    expect(row.getAttribute('aria-pressed')).toBe('true')
    expect(all.getAttribute('aria-pressed')).toBe('true')
    expect(screen.getByRole('toolbar', { name: 'Aktionen für die Auswahl' })).toBeDefined()
  })

  it('gives the table a caption and column headers', async () => {
    stubFetch(listing([subscription()]))

    render(<AsRole role="admin"><Subscriptions /></AsRole>)
    await screen.findByText('Daft Punk')

    expect(screen.getByRole('table', { name: 'Abonnierte Künstler' })).toBeDefined()
    expect(screen.getAllByRole('columnheader').length).toBe(9)
  })

  it('gives a user the list to read, without changing anything', async () => {
    stubFetch(listing([subscription({ auto_download: true })]))

    render(<AsRole role="user"><Subscriptions /></AsRole>)

    expect(await screen.findByText('Daft Punk')).toBeDefined()
    expect(screen.getByText(/Abonnements verwaltet ein Administrator/)).toBeDefined()
    expect(screen.getByRole('button', { name: 'Exportieren' })).toBeDefined()
    for (const name of [
      'Mit KI ergänzen',
      'Importieren',
      'Alle auswählen',
      'Jetzt prüfen',
      'Filter und Priorität für Daft Punk',
      'Pausieren',
      'Daft Punk entfernen',
    ]) {
      expect(screen.queryByRole('button', { name })).toBeNull()
    }
    expect(screen.queryByRole('checkbox')).toBeNull()
    expect(screen.queryByRole('columnheader', { name: 'Aktionen' })).toBeNull()
    expect(screen.getByText('Automatisch')).toBeDefined()
  })

  it('reads every page of subscriptions', async () => {
    const firstPage = Array.from({ length: 500 }, (_, i) =>
      subscription({ id: `sub-${i}`, artist_source_id: String(i), artist_name: `Artist ${i}` }),
    )
    const secondPage = [subscription({ id: 'sub-last', artist_source_id: 'last', artist_name: 'Zebra' })]
    stubFetch({
      'GET /api/v1/subscriptions': () => {
        const offset = new URL(calls[calls.length - 1].url, 'http://x').searchParams.get('offset')
        const items = offset === '500' ? secondPage : firstPage
        return { body: { data: items, meta: { count: items.length } } }
      },
    })

    render(<AsRole role="admin"><Subscriptions /></AsRole>)

    expect(await screen.findByText(/501 Künstler werden/)).toBeDefined()
    expect(screen.getByRole('button', { name: 'Mit KI ergänzen' })).toBeDefined()
  })

  it('tells a user without subscriptions who creates them', async () => {
    stubFetch(listing([]))

    render(<AsRole role="user"><Subscriptions /></AsRole>)

    expect(await screen.findByText(/Abonnements legt ein Administrator an/)).toBeDefined()
    expect(screen.queryByRole('button', { name: 'Importieren' })).toBeNull()
  })
})
