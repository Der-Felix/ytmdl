import { ApiError } from '@/lib/api/client'
import type { ListWindow } from '@/lib/api/library'
import type { ListIndex } from '@/types/api'

/**
 * The rows of a long library list, held in blocks around what is on screen.
 *
 * The server hands out a list by position: an index with the total and the
 * position of every `step`-th row, and windows of rows behind a position. A
 * block is BLOCK_SIZE rows; `step` is a multiple of it, so every block starts
 * at a known position plus an offset below `step`. Only the blocks near the
 * visible rows are requested and kept, never the whole list.
 *
 * One store belongs to one list: one set of filters and one order. Another
 * filter is another store, so rows of the old list can never show under the
 * new one; the old store is disposed and its late answers are dropped.
 */

/** Rows per block. The index's step must be a multiple of it. */
export const BLOCK_SIZE = 100

/** The most rows a request may leave out behind a position. */
const MAX_OFFSET = 999

export interface WindowRequest {
  after: string
  offset: number
  limit: number
  signal: AbortSignal
}

export interface WindowedListSource<T> {
  loadIndex: (signal: AbortSignal) => Promise<ListIndex>
  loadWindow: (request: WindowRequest) => Promise<ListWindow<T>>
}

export interface WindowedListOptions {
  /** The row the list opens at (a restored scroll position or an old page link). */
  initialRow?: number
  /** Quiet time after the visible range last changed before blocks are requested. */
  settleMs?: number
  /** Blocks requested at the latest this long after the range began to move. */
  maxWaitMs?: number
  /** Blocks kept in memory at most (the ones on screen are never dropped). */
  maxBlocks?: number
  /** Rows beyond the visible ones that are loaded as well. */
  overscanRows?: number
  /** Reloads after a change underneath, at most this many in a row. */
  maxReloads?: number
}

export type RowState = 'loaded' | 'loading' | 'error' | 'idle'

interface Block<T> {
  state: 'loading' | 'loaded' | 'error'
  rows: T[]
  /** The server had more rows behind these. */
  hasMore: boolean
  controller: AbortController | null
}

export interface WindowedListSnapshot {
  /** Changes whenever anything visible changed; the React hook renders on it. */
  version: number
  /** The index is loading for the first time (nothing to show yet). */
  loading: boolean
  /** The index could not be loaded. */
  indexError: unknown
  index: ListIndex | null
  /** Rows of the list: the index's total, or the first block's rows before it. */
  count: number
  /** A block near the visible rows failed and waits for retry(). */
  failed: boolean
}

function isRefusedPosition(error: unknown): boolean {
  return error instanceof ApiError && error.status === 400
}

function isAbort(error: unknown): boolean {
  return (
    (error instanceof DOMException && error.name === 'AbortError') ||
    (error instanceof Error && error.name === 'AbortError')
  )
}

export class WindowedList<T> {
  private readonly source: WindowedListSource<T>
  private readonly settleMs: number
  private readonly maxWaitMs: number
  private readonly maxBlocks: number
  private readonly overscanRows: number
  private readonly maxReloads: number

  private blocks = new Map<number, Block<T>>()
  /** Blocks of the list before a reload, each shown until its new version arrives. */
  private stale = new Map<number, T[]>()
  private index: ListIndex | null = null
  private indexError: unknown = null
  private indexController: AbortController | null = null
  private firstRows: number | null = null
  private range: [number, number]
  /** A row kept loaded wherever the visible range is (the focused one). */
  private kept: number | null = null
  private settleTimer: ReturnType<typeof setTimeout> | null = null
  private waitTimer: ReturnType<typeof setTimeout> | null = null
  private reloads = 0
  /** A reload waits for its index; no block is requested before. */
  private reloading = false
  private disposed = false
  private listeners = new Set<() => void>()
  private snapshot: WindowedListSnapshot

  constructor(source: WindowedListSource<T>, options: WindowedListOptions = {}) {
    this.source = source
    this.settleMs = options.settleMs ?? 120
    this.maxWaitMs = options.maxWaitMs ?? 400
    this.maxBlocks = Math.max(4, options.maxBlocks ?? 30)
    this.overscanRows = options.overscanRows ?? 30
    this.maxReloads = options.maxReloads ?? 3
    const initial = Math.max(0, Math.floor(options.initialRow ?? 0))
    this.range = [initial, initial + 1]
    this.snapshot = this.makeSnapshot(0)
    this.loadIndex()
    // The first block needs no index: it is requested together with it, so
    // the top of the list shows as soon as the cheap window is there.
    if (initial < BLOCK_SIZE) this.requestBlock(0)
  }

  /* ------------------------------------------------------------ store API */

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  getSnapshot = (): WindowedListSnapshot => this.snapshot

  /** The row, when its block is loaded (or, during a reload, was). */
  row(index: number): T | undefined {
    const b = Math.floor(index / BLOCK_SIZE)
    const block = this.blocks.get(b)
    if (block?.state === 'loaded') return block.rows[index - b * BLOCK_SIZE]
    return this.stale.get(b)?.[index - b * BLOCK_SIZE]
  }

  rowState(index: number): RowState {
    const block = this.blocks.get(Math.floor(index / BLOCK_SIZE))
    if (block) return block.state
    return this.row(index) !== undefined ? 'loaded' : 'idle'
  }

  /** The rows there are from `start` on without a gap, at most `max`. */
  rowsFrom(start: number, max: number): T[] {
    const out: T[] = []
    for (let i = start; out.length < max; i++) {
      const row = this.row(i)
      if (row === undefined) break
      out.push(row)
    }
    return out
  }

  /** Where row `row` is for the server: a position and the rows to leave out. */
  positionOf(row: number): { after: string; offset: number } | null {
    const index = this.index
    if (!index) return row < BLOCK_SIZE ? { after: '', offset: row } : null
    const step = index.step > 0 ? index.step : 1000
    const n = Math.floor(row / step)
    const after = n === 0 ? '' : index.positions[n - 1]
    const offset = row - n * step
    if (after === undefined || offset > MAX_OFFSET) return null
    return { after, offset }
  }

  /** The rows on screen, end exclusive. Blocks follow once it settles. */
  setVisibleRange(start: number, end: number): void {
    if (this.disposed) return
    const s = Math.max(0, Math.floor(start))
    const e = Math.max(s + 1, Math.ceil(end))
    if (s === this.range[0] && e === this.range[1]) return
    this.range = [s, e]
    // Fast scrolling passes many blocks: wait for a pause instead of asking
    // for each, but never longer than maxWaitMs while it keeps moving.
    if (this.settleTimer) clearTimeout(this.settleTimer)
    this.settleTimer = setTimeout(() => this.flush(), this.settleMs)
    if (!this.waitTimer) this.waitTimer = setTimeout(() => this.flush(), this.maxWaitMs)
  }

  /** Keeps the block of this row loaded too, or of none. */
  keepRow(row: number | null): void {
    if (this.disposed || this.kept === row) return
    this.kept = row
    const block = this.keptBlock()
    if (block !== null && !this.blocks.has(block)) this.ensure()
  }

  /** Requests failed blocks (or the failed index) again. */
  retry(): void {
    if (this.disposed) return
    this.reloads = 0
    if (this.indexError) {
      if (this.index) {
        // It was a reload that failed: the blocks since then came from the old index.
        this.reload()
        return
      }
      this.indexError = null
      this.loadIndex()
      if (this.range[0] < BLOCK_SIZE && !this.blocks.has(0)) this.requestBlock(0)
      this.emit()
      return
    }
    for (const [b, block] of this.blocks) if (block.state === 'error') this.blocks.delete(b)
    this.ensure()
    this.emit()
  }

  /**
   * The list changed underneath (a deletion, an edit, a short block): the
   * index and the blocks load anew. The rows on screen stay until the new
   * version of their block arrives, so the list keeps its place and nothing
   * flashes.
   */
  reload(): void {
    if (this.disposed) return
    for (const [b, block] of this.blocks) {
      block.controller?.abort()
      if (block.state === 'loaded') this.stale.set(b, block.rows)
    }
    this.blocks.clear()
    this.indexController?.abort()
    this.indexError = null
    this.reloading = true
    this.loadIndex()
    this.emit()
  }

  dispose(): void {
    this.disposed = true
    if (this.settleTimer) clearTimeout(this.settleTimer)
    if (this.waitTimer) clearTimeout(this.waitTimer)
    this.indexController?.abort()
    for (const block of this.blocks.values()) block.controller?.abort()
    this.blocks.clear()
    this.stale.clear()
    this.listeners.clear()
  }

  /** Blocks in memory, for tests and diagnostics. */
  get blockCount(): number {
    return this.blocks.size
  }

  /* ------------------------------------------------------------ internals */

  private flush(): void {
    if (this.settleTimer) clearTimeout(this.settleTimer)
    if (this.waitTimer) clearTimeout(this.waitTimer)
    this.settleTimer = null
    this.waitTimer = null
    this.ensure()
  }

  private loadIndex(): void {
    const controller = new AbortController()
    this.indexController = controller
    this.source
      .loadIndex(controller.signal)
      .then((index) => {
        if (this.disposed || controller.signal.aborted) return
        this.indexController = null
        this.index = index
        this.reloading = false
        const first = this.blocks.get(0)
        if (first?.state === 'loaded' && !this.fits(0, first.rows.length, first.hasMore)) {
          this.changedUnderneath()
          return
        }
        this.ensure()
        this.emit()
      })
      .catch((error: unknown) => {
        if (this.disposed || controller.signal.aborted || isAbort(error)) return
        this.indexController = null
        this.reloading = false
        this.indexError = error
        // After a failed reload the rows still come from the old index.
        this.ensure()
        this.emit()
      })
  }

  /** The number of rows block `b` should have, when the total is known. */
  private expected(b: number): number | null {
    if (!this.index) return null
    return Math.max(0, Math.min(BLOCK_SIZE, this.index.total - b * BLOCK_SIZE))
  }

  /** True when a block's answer matches the index. */
  private fits(b: number, rows: number, hasMore: boolean): boolean {
    const expected = this.expected(b)
    if (expected === null) return true
    if (rows !== expected) return false
    // More rows behind the last one the index knows: rows were added.
    const end = b * BLOCK_SIZE + rows
    return !(hasMore && end >= (this.index?.total ?? 0))
  }

  /** Blocks wanted for the current range: the visible rows plus overscan. */
  private wanted(): [number, number] | null {
    const total = this.index?.total
    if (total === undefined) return null
    if (total === 0) return null
    const lastBlock = Math.floor((total - 1) / BLOCK_SIZE)
    const first = Math.max(0, Math.floor((this.range[0] - this.overscanRows) / BLOCK_SIZE))
    const last = Math.min(lastBlock, Math.floor((this.range[1] - 1 + this.overscanRows) / BLOCK_SIZE))
    return first > last ? null : [first, last]
  }

  private ensure(): void {
    if (this.disposed || this.reloading) return
    const wanted = this.wanted()
    if (!wanted) {
      this.stale.clear()
      return
    }
    const [first, last] = wanted
    for (const b of this.stale.keys()) if ((b < first || b > last) && b !== this.keptBlock()) this.stale.delete(b)
    // Requests for blocks scrolled past are no longer wanted.
    for (const [b, block] of this.blocks) {
      if (block.state === 'loading' && (b < first - 1 || b > last + 1) && b !== this.keptBlock()) {
        block.controller?.abort()
        this.blocks.delete(b)
      }
    }
    for (let b = first; b <= last && !this.reloading; b++) {
      if (!this.blocks.has(b)) this.requestBlock(b)
    }
    const kept = this.keptBlock()
    if (!this.reloading && kept !== null && !this.blocks.has(kept)) this.requestBlock(kept)
    if (this.reloading) return
    this.evict(first, last)
    this.emit()
  }

  private keptBlock(): number | null {
    return this.kept !== null && this.kept < (this.index?.total ?? 0) ? Math.floor(this.kept / BLOCK_SIZE) : null
  }

  /** Drops the loaded blocks farthest from the visible ones beyond maxBlocks. */
  private evict(first: number, last: number): void {
    if (this.blocks.size <= this.maxBlocks) return
    const centre = (first + last) / 2
    const kept = this.keptBlock()
    const candidates = [...this.blocks.keys()]
      .filter((b) => (b < first || b > last) && b !== kept)
      .sort((a, b) => Math.abs(b - centre) - Math.abs(a - centre))
    for (const b of candidates) {
      if (this.blocks.size <= this.maxBlocks) break
      this.blocks.get(b)?.controller?.abort()
      this.blocks.delete(b)
    }
  }

  private requestBlock(b: number): void {
    const start = b * BLOCK_SIZE
    const position = this.positionOf(start)
    if (!position) {
      // The index has no position this far down: it is older than the list.
      this.changedUnderneath()
      return
    }
    const expected = this.expected(b)
    const limit = expected === null ? BLOCK_SIZE : expected
    if (limit === 0) return
    const controller = new AbortController()
    const block: Block<T> = { state: 'loading', rows: [], hasMore: false, controller }
    this.blocks.set(b, block)
    this.source
      .loadWindow({ ...position, limit, signal: controller.signal })
      .then((window) => {
        if (this.disposed || controller.signal.aborted || this.blocks.get(b) !== block) return
        block.controller = null
        block.state = 'loaded'
        block.rows = window.items
        block.hasMore = window.hasMore
        if (b === 0 && !this.index) this.firstRows = window.items.length
        if (!this.fits(b, window.items.length, window.hasMore)) {
          this.changedUnderneath()
          return
        }
        this.stale.delete(b)
        this.reloads = 0
        this.emit()
      })
      .catch((error: unknown) => {
        if (this.disposed || controller.signal.aborted || isAbort(error) || this.blocks.get(b) !== block) return
        block.controller = null
        if (position.after !== '' && isRefusedPosition(error)) {
          // The position no longer belongs to this list. Without a position
          // the refusal is about the filter, which a reload cannot change.
          this.blocks.delete(b)
          this.changedUnderneath()
          return
        }
        block.state = 'error'
        this.stale.delete(b)
        this.emit()
      })
  }

  private changedUnderneath(): void {
    if (this.reloads >= this.maxReloads) {
      // The list keeps changing: stop and let the user retry.
      for (const block of this.blocks.values()) {
        if (block.state === 'loading') block.controller?.abort()
        block.state = 'error'
      }
      this.stale.clear()
      this.emit()
      return
    }
    this.reloads++
    this.reload()
  }

  private emit(): void {
    if (this.disposed) return
    this.snapshot = this.makeSnapshot(this.snapshot.version + 1)
    for (const listener of this.listeners) listener()
  }

  private makeSnapshot(version: number): WindowedListSnapshot {
    const index = this.index
    let failed = false
    const wanted = this.wanted()
    if (wanted) {
      for (let b = wanted[0]; b <= wanted[1]; b++) if (this.blocks.get(b)?.state === 'error') failed = true
    }
    return {
      version,
      loading: !index && !this.indexError,
      indexError: this.indexError,
      index,
      count: index ? index.total : (this.firstRows ?? 0),
      failed,
    }
  }
}
