import type { QueueContext } from '@/lib/audio/types'
import { PLAY_ALL_CAP } from '@/lib/library-play-all'
import type { WindowedList, WindowRequest } from '@/lib/windowed-list'
import type { ListWindow } from '@/lib/api/library'
import type { LibraryTrack } from '@/types/api'

/** Rows per request while the rest of a started list is fetched. */
const FETCH = 100

/** The one list whose rest is still being fetched; a new start cancels it. */
let pending: AbortController | null = null

export interface PlayFromListDeps {
  list: WindowedList<LibraryTrack>
  /** Rows of the whole list (the index's total). */
  total: number
  loadWindow: (request: WindowRequest) => Promise<ListWindow<LibraryTrack>>
  playTrack: (track: LibraryTrack, queue: LibraryTrack[], index: number, context: QueueContext) => void
  appendToContext: (tracks: LibraryTrack[], context: QueueContext) => void
  /** Whether the queue is still the one started with this context. */
  isCurrentContext?: (context: QueueContext) => boolean
  onError?: (error: unknown) => void
}

/**
 * Plays a list from row `start` on, in its filter and order, up to
 * PLAY_ALL_CAP titles: at once with the rows already loaded, then the rest is
 * fetched and appended to the queue without interrupting. The appends stop
 * when another list is started or the queue was started from elsewhere (the
 * player only appends while `context` is still the queue's context).
 *
 * Returns the request fetching the rest, or null when everything was loaded.
 */
export function playFromList(
  start: number,
  context: QueueContext,
  deps: PlayFromListDeps,
): Promise<void> | null {
  const { list, total, loadWindow, playTrack, appendToContext, isCurrentContext, onError } = deps
  const loaded = list.rowsFrom(start, PLAY_ALL_CAP)
  const first = loaded[0]
  if (!first) return null
  // A fresh object: the player recognises its queue by this very context.
  const ctx: QueueContext = { ...context }
  pending?.abort()
  pending = null
  // While the list reloads after a deletion, a block of before and a new one
  // can both hold the title at their border.
  playTrack(first, [...new Map(loaded.map((track) => [track.id, track])).values()], 0, ctx)

  const end = Math.min(total, start + PLAY_ALL_CAP)
  let next = start + loaded.length
  if (next >= end) return null

  const controller = new AbortController()
  pending = controller
  const run = async () => {
    while (next < end && !controller.signal.aborted) {
      const position = list.positionOf(next)
      if (!position) break
      const window = await loadWindow({ ...position, limit: Math.min(FETCH, end - next), signal: controller.signal })
      if (controller.signal.aborted || window.items.length === 0) break
      appendToContext(window.items, ctx)
      if (isCurrentContext && !isCurrentContext(ctx)) break
      next += window.items.length
      if (!window.hasMore) break
    }
  }
  return run()
    .catch((error: unknown) => {
      if (!controller.signal.aborted) onError?.(error)
    })
    .finally(() => {
      if (pending === controller) pending = null
    })
}
