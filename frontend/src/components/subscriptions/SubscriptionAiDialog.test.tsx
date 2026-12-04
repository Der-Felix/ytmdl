import { afterEach, beforeEach, describe, expect, it } from 'bun:test'
import { fireEvent, render, screen, waitFor } from '@testing-library/react'

import { SubscriptionAiDialog } from './SubscriptionAiDialog'
import type { NameMatchResult } from '@/types/api'

interface Call {
  url: string
  method: string
  body: unknown
}

let calls: Call[] = []
let originalFetch: typeof fetch

function stubFetch(match: NameMatchResult) {
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input.toString()
    const method = init?.method ?? 'GET'
    const body = init?.body ? JSON.parse(init.body as string) : undefined
    calls.push({ url, method, body })

    if (method === 'POST' && url.endsWith('/subscriptions/match')) {
      return Response.json({ data: match })
    }
    if (method === 'POST' && url.endsWith('/subscriptions')) {
      return Response.json({ data: { id: 'new', ...body } }, { status: 201 })
    }
    throw new Error(`no route for ${method} ${url}`)
  }) as typeof fetch
}

const sampleMatch: NameMatchResult = {
  provider: 'deezer',
  duplicates: 0,
  matches: [
    {
      name: 'Casper',
      status: 'matched',
      selected: 0,
      candidates: [{ source_id: '11', name: 'Casper', fans: 900_000, exact: true }],
    },
    {
      name: 'Nova',
      status: 'ambiguous',
      selected: 0,
      candidates: [
        { source_id: '21', name: 'Nova', fans: 2_000, exact: true },
        { source_id: '22', name: 'Nova', fans: 1_500, exact: true },
      ],
    },
    {
      name: 'Daft Punk',
      status: 'subscribed',
      selected: 0,
      candidates: [{ source_id: '27', name: 'Daft Punk', exact: true, subscription_id: 'sub-1' }],
    },
    { name: 'Niemand', status: 'not_found', selected: -1, candidates: [] },
  ],
}

beforeEach(() => {
  calls = []
  originalFetch = globalThis.fetch
})

afterEach(() => {
  globalThis.fetch = originalFetch
})

function renderDialog(onSubscribed: () => void = () => {}) {
  return render(
    <SubscriptionAiDialog
      open
      onOpenChange={() => {}}
      artistNames={['Daft Punk', 'ABBA']}
      onSubscribed={onSubscribed}
    />,
  )
}

describe('SubscriptionAiDialog', () => {
  it('copies the prompt with the subscribed artists', async () => {
    let copied = ''
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: async (text: string) => void (copied = text) },
    })
    renderDialog()

    fireEvent.click(screen.getByRole('button', { name: /Für KI kopieren/ }))

    await screen.findByRole('button', { name: /Kopiert/ })
    expect(copied).toContain('Meine Künstler:\nABBA\nDaft Punk')
  })

  it('shows the matches and subscribes only the chosen artists', async () => {
    stubFetch(sampleMatch)
    let subscribed = 0
    renderDialog(() => (subscribed += 1))

    fireEvent.change(screen.getByLabelText('Antwort der KI'), {
      target: { value: '1. Casper\n2. Nova\n3. Daft Punk\n4. Niemand' },
    })
    fireEvent.click(screen.getByRole('button', { name: '4 Namen prüfen' }))

    await screen.findByText('1 gefunden')
    expect(screen.getByText('1 zur Auswahl')).toBeTruthy()
    expect(screen.getByText('1 schon abonniert')).toBeTruthy()
    expect(screen.getByText('1 nicht gefunden')).toBeTruthy()
    const match = calls.find((call) => call.url.endsWith('/subscriptions/match'))
    expect(match?.body).toEqual({ provider: 'deezer', names: ['Casper', 'Nova', 'Daft Punk', 'Niemand'] })

    // The clear match is chosen; the ambiguous one waits for a decision.
    const subscribeButton = screen.getByRole('button', { name: '1 Künstler abonnieren' })

    // Picking the second Nova chooses it.
    fireEvent.change(screen.getByLabelText('Künstler für Nova wählen'), { target: { value: '1' } })
    await screen.findByRole('button', { name: '2 Künstler abonnieren' })
    expect(subscribeButton).toBeTruthy()

    fireEvent.click(screen.getByRole('button', { name: '2 Künstler abonnieren' }))

    await screen.findByText('2 Künstler abonniert')
    const created = calls.filter((call) => call.method === 'POST' && call.url.endsWith('/subscriptions'))
    expect(created.map((call) => (call.body as { artist_source_id: string }).artist_source_id)).toEqual([
      '22',
      '11',
    ])
    await waitFor(() => expect(subscribed).toBe(1))
  })

  it('does nothing without a recognised name', () => {
    renderDialog()
    expect(
      (screen.getByRole('button', { name: 'Namen prüfen' }) as HTMLButtonElement).disabled,
    ).toBe(true)
  })
})
