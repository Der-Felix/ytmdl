import { describe, expect, it } from 'bun:test'
import { act, renderHook, waitFor } from '@testing-library/react'

import { useWindowedList } from '@/hooks/useWindowedList'
import type { ListWindow } from '@/lib/api/library'
import type { WindowRequest } from '@/lib/windowed-list'
import type { ListIndex } from '@/types/api'

/*
 * A new filter is a new list: while the old list's answers are still on the
 * way, nothing of it may show under the new filter, whatever order the
 * answers arrive in.
 */

function slowSource(name: string) {
  const index: Array<(value: ListIndex) => void> = []
  const windows: Array<{ request: WindowRequest; resolve: (value: ListWindow<string>) => void }> = []
  return {
    index,
    windows,
    source: {
      loadIndex: () => new Promise<ListIndex>((resolve) => index.push(resolve)),
      loadWindow: (request: WindowRequest) =>
        new Promise<ListWindow<string>>((resolve) => windows.push({ request, resolve })),
    },
    rows: (n: number) => Array.from({ length: n }, (_, i) => `${name}-${i}`),
  }
}

describe('useWindowedList', () => {
  it('never shows rows of the previous filter, even when they arrive late', async () => {
    const a = slowSource('a')
    const b = slowSource('b')
    const { result, rerender } = renderHook(({ k, s }) => useWindowedList<string>(k, s.source), {
      initialProps: { k: 'genre=Rock', s: a },
    })
    await waitFor(() => expect(a.index).toHaveLength(1))
    expect(a.windows).toHaveLength(1)

    rerender({ k: 'genre=Jazz', s: b })
    await waitFor(() => expect(b.index).toHaveLength(1))

    // The old list answers after the switch, first the block, then the index.
    await act(async () => {
      a.windows[0]!.resolve({ items: a.rows(100), hasMore: true })
      a.index[0]!({ total: 5000, step: 1000, positions: [], letters: [] })
    })
    expect(result.current.snapshot.count).toBe(0)
    expect(result.current.list?.row(0)).toBeUndefined()

    await act(async () => {
      b.index[0]!({ total: 3, step: 1000, positions: [], letters: [] })
      b.windows[0]!.resolve({ items: b.rows(3), hasMore: false })
    })
    expect(result.current.snapshot.count).toBe(3)
    expect(result.current.list?.row(0)).toBe('b-0')
    // The old list's requests were dropped with it.
    expect(a.windows[0]!.request.signal.aborted).toBe(true)
  })
})
