import { describe, expect, it } from 'bun:test'

import type { QueueContext } from '@/lib/audio/types'
import { playFromList } from '@/lib/play-from-list'
import { WindowedList } from '@/lib/windowed-list'
import type { WindowRequest } from '@/lib/windowed-list'
import type { LibraryTrack, ListIndex } from '@/types/api'

/*
 * Play from a row: the rows already loaded start at once, the rest of the
 * list (up to 500 titles from that row) follows in requests by position and
 * is appended to the same queue.
 */

const TOTAL = 3000
const track = (i: number) => ({ id: `t${i}`, title: `Titel ${i}` }) as LibraryTrack

function server() {
  const requests: Array<Pick<WindowRequest, 'after' | 'offset' | 'limit'>> = []
  const index: ListIndex = { total: TOTAL, step: 1000, positions: ['p1000', 'p2000', 'p3000'], letters: [] }
  const loadWindow = async (request: WindowRequest) => {
    requests.push({ after: request.after, offset: request.offset, limit: request.limit })
    const start = (request.after ? Number(request.after.slice(1)) : 0) + request.offset
    const items = Array.from({ length: Math.min(request.limit, TOTAL - start) }, (_, i) => track(start + i))
    return { items, hasMore: start + items.length < TOTAL }
  }
  return { requests, loadIndex: async () => index, loadWindow }
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

describe('playFromList', () => {
  it('starts with the loaded rows of two blocks and appends the rest up to 500 titles', async () => {
    const s = server()
    const list = new WindowedList<LibraryTrack>(s, { settleMs: 1, overscanRows: 0 })
    await tick()
    list.setVisibleRange(950, 1050)
    await new Promise((resolve) => setTimeout(resolve, 20))
    // Blocks 9 and 10 are loaded (rows 900 to 1099), block 0 from the start.
    expect(list.rowsFrom(950, 500)).toHaveLength(150)
    s.requests.length = 0

    const played: Array<{ ids: string[]; context: QueueContext }> = []
    const appended: Array<{ ids: string[]; context: QueueContext }> = []
    const context: QueueContext = { kind: 'library', title: 'Bibliothek' }
    const done = playFromList(950, context, {
      list,
      total: TOTAL,
      loadWindow: s.loadWindow,
      playTrack: (_track, queue, index, ctx) => {
        expect(index).toBe(0)
        played.push({ ids: queue.map((t) => t.id), context: ctx })
      },
      appendToContext: (tracks, ctx) => appended.push({ ids: tracks.map((t) => t.id), context: ctx }),
    })

    // Playback starts at once, before anything else is fetched.
    expect(played).toHaveLength(1)
    expect(played[0]!.ids[0]).toBe('t950')
    expect(played[0]!.ids).toHaveLength(150)
    await done

    // Rows 1100 to 1449 come by position: p1000 plus 100, 200 … rows.
    expect(s.requests).toEqual([
      { after: 'p1000', offset: 100, limit: 100 },
      { after: 'p1000', offset: 200, limit: 100 },
      { after: 'p1000', offset: 300, limit: 100 },
      { after: 'p1000', offset: 400, limit: 50 },
    ])
    const all = [...played[0]!.ids, ...appended.flatMap((a) => a.ids)]
    expect(all).toHaveLength(500)
    expect(all.at(-1)).toBe('t1449')
    // Every append goes to the queue that was started: the same context object.
    for (const a of appended) expect(a.context).toBe(played[0]!.context)
    list.dispose()
  })

  it('stops fetching the rest when another list is started', async () => {
    const s = server()
    const list = new WindowedList<LibraryTrack>(s, { settleMs: 1 })
    await tick()
    const started: QueueContext[] = []
    const appendedTo: QueueContext[] = []
    const deps = {
      list,
      total: TOTAL,
      loadWindow: s.loadWindow,
      playTrack: (_t: LibraryTrack, _q: LibraryTrack[], _i: number, ctx: QueueContext) => {
        started.push(ctx)
      },
      appendToContext: (_tracks: LibraryTrack[], ctx: QueueContext) => {
        appendedTo.push(ctx)
      },
    }
    const first = playFromList(0, { kind: 'library', title: 'Bibliothek' }, deps)
    const second = playFromList(0, { kind: 'library', title: 'Bibliothek' }, deps)
    await Promise.all([first, second])
    expect(started).toHaveLength(2)
    expect(appendedTo.length).toBeGreaterThan(0)
    // Nothing reached the queue of the first start: it was cancelled.
    expect(appendedTo.every((ctx) => ctx === started[1])).toBe(true)
    list.dispose()
  })
})
