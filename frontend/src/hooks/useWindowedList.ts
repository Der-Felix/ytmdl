import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'

import { WindowedList } from '@/lib/windowed-list'
import type { WindowedListOptions, WindowedListSnapshot, WindowedListSource } from '@/lib/windowed-list'

const EMPTY: WindowedListSnapshot = {
  version: -1,
  loading: true,
  indexError: null,
  index: null,
  count: 0,
  failed: false,
}

const noop = () => () => {}

/**
 * A long library list loaded in blocks around the visible rows (see
 * WindowedList). `key` names the list: its filters and order. A new key is a
 * new list; until its store exists the hook reports nothing loaded, so rows
 * of the previous list never show under the new filters.
 *
 * `source` and `options` are read when a list starts; `options.initialRow`
 * is where it opens.
 */
export function useWindowedList<T>(
  key: string,
  source: WindowedListSource<T>,
  options: WindowedListOptions = {},
): { list: WindowedList<T> | null; snapshot: WindowedListSnapshot } {
  const [current, setCurrent] = useState<{ key: string; list: WindowedList<T> } | null>(null)
  const latest = useRef({ source, options })
  useLayoutEffect(() => {
    latest.current = { source, options }
  })

  useEffect(() => {
    const { source: src, options: opts } = latest.current
    const list = new WindowedList<T>(src, opts)
    setCurrent({ key, list })
    return () => list.dispose()
  }, [key])

  const list = current && current.key === key ? current.list : null
  const snapshot = useSyncExternalStore(
    list ? list.subscribe : noop,
    list ? list.getSnapshot : () => EMPTY,
    () => EMPTY,
  )
  return { list, snapshot: list ? snapshot : EMPTY }
}
