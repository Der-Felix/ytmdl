import { describe, expect, it } from 'bun:test'

import { ApiError } from '@/lib/api/client'
import type { ListWindow } from '@/lib/api/library'
import { BLOCK_SIZE, WindowedList } from '@/lib/windowed-list'
import type { WindowRequest } from '@/lib/windowed-list'
import type { ListIndex } from '@/types/api'

/*
 * The block store of the library lists, against a fake server: rows are
 * numbers, the position "p{n}" names row n (counted from one), and every
 * answer waits until the test releases it, so order and timing are the
 * test's to choose.
 */

interface Pending<T> {
  resolve: (value: T) => void
  reject: (error: unknown) => void
}

function deferred<T>() {
  let pending!: Pending<T>
  const promise = new Promise<T>((resolve, reject) => {
    pending = { resolve, reject }
  })
  return { promise, ...pending }
}

class FakeServer {
  total: number
  step = 1000
  indexCalls: Array<{ signal: AbortSignal } & Pending<ListIndex>> = []
  windowCalls: Array<WindowRequest & Pending<ListWindow<number>>> = []

  constructor(total: number) {
    this.total = total
  }

  index(): ListIndex {
    const positions: string[] = []
    for (let n = this.step; n <= this.total; n += this.step) positions.push(`p${n}`)
    return { total: this.total, step: this.step, positions, letters: [] }
  }

  /** The rows a request names, as the server would answer them. */
  rows(request: WindowRequest): ListWindow<number> {
    const base = request.after === '' ? 0 : Number(request.after.slice(1))
    const start = base + request.offset
    const items: number[] = []
    for (let i = start; i < Math.min(this.total, start + request.limit); i++) items.push(i)
    return { items, hasMore: start + items.length < this.total }
  }

  source = {
    loadIndex: (signal: AbortSignal) => {
      const d = deferred<ListIndex>()
      this.indexCalls.push({ signal, ...d })
      return d.promise
    },
    loadWindow: (request: WindowRequest) => {
      const d = deferred<ListWindow<number>>()
      this.windowCalls.push({ ...request, ...d })
      return d.promise
    },
  }

  async answerIndex(i = this.indexCalls.length - 1) {
    this.indexCalls[i]!.resolve(this.index())
    await settle()
  }

  /** Answers every open window request as the server would. */
  async answerWindows() {
    for (const call of this.windowCalls.splice(0)) {
      if (!call.signal.aborted) call.resolve(this.rows(call))
    }
    await settle()
  }
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0))
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

function open(server: FakeServer, options: ConstructorParameters<typeof WindowedList<number>>[1] = {}) {
  return new WindowedList<number>(server.source, { settleMs: 5, maxWaitMs: 50, ...options })
}

describe('WindowedList', () => {
  it('requests the first block together with the index, not after it', () => {
    const server = new FakeServer(5000)
    const list = open(server)
    expect(server.indexCalls).toHaveLength(1)
    expect(server.windowCalls.map(({ after, offset, limit }) => ({ after, offset, limit }))).toEqual([
      { after: '', offset: 0, limit: BLOCK_SIZE },
    ])
    list.dispose()
  })

  it('opens deep in a list with the block of that row, found through the index', async () => {
    const server = new FakeServer(5000)
    const list = open(server, { initialRow: 2350, overscanRows: 0 })
    expect(server.windowCalls).toHaveLength(0)
    await server.answerIndex()
    // Row 2300 is position p2000 plus 300 rows; blocks start at multiples of 100.
    expect(server.windowCalls.map(({ after, offset, limit }) => ({ after, offset, limit }))).toEqual([
      { after: 'p2000', offset: 300, limit: 100 },
    ])
    await server.answerWindows()
    expect(list.row(2350)).toBe(2350)
    expect(list.row(2399)).toBe(2399)
    list.dispose()
  })

  it('asks for the last block only for the rows that exist', async () => {
    const server = new FakeServer(2450)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    list.setVisibleRange(2420, 2450)
    await sleep(20)
    const last = server.windowCalls.at(-1)!
    expect({ after: last.after, offset: last.offset, limit: last.limit }).toEqual({ after: 'p2000', offset: 400, limit: 50 })
    list.dispose()
  })

  it('waits for scrolling to settle instead of requesting every block passed', async () => {
    const server = new FakeServer(50_000)
    const list = open(server, { settleMs: 15, maxWaitMs: 1000, overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    for (let row = 0; row < 20_000; row += 500) list.setVisibleRange(row, row + 20)
    expect(server.windowCalls).toHaveLength(0)
    await sleep(40)
    // Only the block where the scrolling stopped.
    expect(server.windowCalls.map((c) => c.after + '+' + c.offset)).toEqual(['p19000+500'])
    list.dispose()
  })

  it('aborts requests for blocks that are no longer wanted', async () => {
    const server = new FakeServer(50_000)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    list.setVisibleRange(5000, 5020)
    await sleep(20)
    const far = server.windowCalls[0]!
    expect(far.signal.aborted).toBe(false)
    list.setVisibleRange(30_000, 30_020)
    await sleep(20)
    expect(far.signal.aborted).toBe(true)
    // A late answer for it changes nothing.
    far.resolve(server.rows(far))
    await settle()
    expect(list.row(5000)).toBeUndefined()
    list.dispose()
  })

  it('keeps a bounded number of blocks in memory', async () => {
    const server = new FakeServer(100_000)
    const list = open(server, { maxBlocks: 6, overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    for (let row = 0; row < 5000; row += 100) {
      list.setVisibleRange(row, row + 50)
      await sleep(10)
      await server.answerWindows()
      expect(list.blockCount).toBeLessThanOrEqual(6)
    }
    // The visible rows are always kept; far ones are gone.
    expect(list.row(4950)).toBe(4950)
    expect(list.row(0)).toBeUndefined()
    list.dispose()
  })

  it('reads contiguous loaded rows across blocks', async () => {
    const server = new FakeServer(1000)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    list.setVisibleRange(100, 199)
    await sleep(20)
    await server.answerWindows()
    expect(list.rowsFrom(50, 500)).toHaveLength(150)
    expect(list.rowsFrom(50, 500)[149]).toBe(199)
    list.dispose()
  })

  it('reloads index and blocks when a block is shorter than the index says, keeping its rows meanwhile', async () => {
    const server = new FakeServer(1000)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    list.setVisibleRange(300, 350)
    await sleep(20)
    // Rows were deleted underneath: the block comes back short.
    const call = server.windowCalls.shift()!
    call.resolve({ items: [300, 301, 302], hasMore: false })
    await settle()
    expect(server.indexCalls).toHaveLength(2)
    // The rows of the first block stay visible until the new index arrives.
    expect(list.row(10)).toBe(10)
    server.total = 950
    await server.answerIndex()
    expect(list.getSnapshot().count).toBe(950)
    await server.answerWindows()
    expect(list.row(320)).toBe(320)
    list.dispose()
  })

  it.each([0, 40, 100])('loads a list of %i rows once when its rows arrive before the index', async (total) => {
    const server = new FakeServer(total)
    const list = open(server)
    await server.answerWindows()
    expect(list.getSnapshot().count).toBe(total)
    await server.answerIndex()
    await sleep(20)
    expect(server.indexCalls).toHaveLength(1)
    expect(server.windowCalls).toHaveLength(0)
    expect(list.getSnapshot().count).toBe(total)
    list.dispose()
  })

  it('keeps every row on screen during a reload until its new block is there', async () => {
    const server = new FakeServer(1000)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    list.reload()
    await server.answerIndex()
    expect(server.windowCalls).toHaveLength(1)
    expect(list.row(10)).toBe(10)
    expect(list.rowsFrom(0, 5)).toEqual([0, 1, 2, 3, 4])
    await server.answerWindows()
    expect(list.row(10)).toBe(10)
    list.dispose()
  })

  it('goes on with the old index when a reload fails, and reloads on retry', async () => {
    const server = new FakeServer(5000)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    await server.answerWindows()
    list.reload()
    server.indexCalls.at(-1)!.reject(new Error('timeout'))
    await settle()
    expect(list.getSnapshot().indexError).toBeTruthy()
    await server.answerWindows()
    expect(list.rowState(10)).toBe('loaded')
    list.setVisibleRange(2300, 2350)
    await sleep(20)
    await server.answerWindows()
    expect(list.row(2310)).toBe(2310)
    list.retry()
    expect(server.indexCalls).toHaveLength(3)
    await server.answerIndex()
    expect(list.getSnapshot().indexError).toBeNull()
    list.dispose()
  })

  it('does not reload when the filter itself is refused (400 without a position)', async () => {
    const server = new FakeServer(5000)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    server.windowCalls.shift()!.reject(new ApiError({ code: 'INVALID_REQUEST', message: 'bad filter', status: 400 }))
    await settle()
    expect(server.indexCalls).toHaveLength(1)
    expect(list.rowState(0)).toBe('error')
    list.dispose()
  })

  it('keeps the block of the focused row however far the list scrolls', async () => {
    const server = new FakeServer(50_000)
    const list = open(server, { overscanRows: 0, maxBlocks: 4 })
    await server.answerIndex()
    await server.answerWindows()
    list.keepRow(5)
    for (let row = 1000; row <= 8000; row += 1000) {
      list.setVisibleRange(row, row + 10)
      await sleep(10)
      await server.answerWindows()
    }
    expect(list.row(5)).toBe(5)
    expect(list.row(1005)).toBeUndefined()
    list.dispose()
  })

  it('reloads when the server refuses a position (400)', async () => {
    const server = new FakeServer(5000)
    const list = open(server, { initialRow: 1500, overscanRows: 0 })
    await server.answerIndex()
    const call = server.windowCalls.shift()!
    call.reject(new ApiError({ code: 'INVALID_REQUEST', message: 'bad position', status: 400 }))
    await settle()
    expect(server.indexCalls).toHaveLength(2)
    await server.answerIndex()
    expect(server.windowCalls.some((c) => c.after === 'p1000' && c.offset === 500)).toBe(true)
    list.dispose()
  })

  it('gives up after repeated changes and lets the user retry', async () => {
    const server = new FakeServer(1000)
    const list = open(server, { overscanRows: 0, maxReloads: 1 })
    await server.answerIndex()
    server.windowCalls.shift()!.resolve({ items: [0], hasMore: false })
    await settle()
    await server.answerIndex()
    server.windowCalls.shift()!.resolve({ items: [0], hasMore: false })
    await settle()
    expect(server.indexCalls).toHaveLength(2)
    expect(list.rowState(0)).toBe('error')
    expect(list.getSnapshot().failed).toBe(true)
    list.retry()
    expect(server.windowCalls).toHaveLength(1)
    list.dispose()
  })

  it('marks a failed block and requests it again on retry', async () => {
    const server = new FakeServer(500)
    const list = open(server, { overscanRows: 0 })
    await server.answerIndex()
    server.windowCalls.shift()!.reject(new ApiError({ code: 'INTERNAL_ERROR', message: 'kaputt', status: 500 }))
    await settle()
    expect(list.rowState(0)).toBe('error')
    expect(list.getSnapshot().failed).toBe(true)
    list.retry()
    await server.answerWindows()
    expect(list.row(0)).toBe(0)
    expect(list.getSnapshot().failed).toBe(false)
    list.dispose()
  })

  it('drops every answer once disposed', async () => {
    const server = new FakeServer(500)
    const list = open(server)
    let calls = 0
    list.subscribe(() => calls++)
    list.dispose()
    expect(server.indexCalls[0]!.signal.aborted).toBe(true)
    expect(server.windowCalls[0]!.signal.aborted).toBe(true)
    server.windowCalls[0]!.resolve(server.rows(server.windowCalls[0]!))
    await settle()
    expect(calls).toBe(0)
  })
})
