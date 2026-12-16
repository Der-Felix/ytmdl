import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { FocusEvent, KeyboardEvent, ReactNode } from 'react'
import { defaultRangeExtractor, useWindowVirtualizer } from '@tanstack/react-virtual'
import type { Range } from '@tanstack/react-virtual'

import { LetterBar } from '@/components/library/LetterBar'
import { Button } from '@/components/ui/button'
import { useElementHeight, useElementWidth, useListLayoutOverride } from '@/components/library/list-layout'
import { letterAt } from '@/lib/letters'
import { listKeyOf, forgetListPosition, saveListPosition } from '@/lib/library-positions'
import type { ListPosition } from '@/lib/library-positions'
import { cn } from '@/lib/utils'
import { formatNumber } from '@/lib/utils/format'
import type { RowState, WindowedList, WindowedListSnapshot } from '@/lib/windowed-list'
import type { ListLetter } from '@/types/api'

/**
 * Browsers stop drawing an element taller than this: Firefox at about 17.9
 * million pixels. A list stays below it with room to spare; beyond it only
 * its first part is shown, with a note.
 */
export const MAX_LIST_PIXELS = 16_000_000

/** Elements inside an entry that Tab would otherwise reach. */
const FOCUSABLE = 'a[href], button, input, select, textarea, [tabindex]'

/**
 * Where an element begins in the document: the sum of its offsets. Unlike
 * the viewport rectangle plus the scroll position it does not move while
 * the page scrolls (no ancestor of a list is transformed).
 */
function documentTop(el: HTMLElement): number {
  let top = 0
  for (let node: HTMLElement | null = el; node; node = node.offsetParent as HTMLElement | null) top += node.offsetTop
  return Math.round(top)
}

export interface VirtualListProps<T> {
  list: WindowedList<T> | null
  snapshot: WindowedListSnapshot
  /** Names the list (view, filters, order); positions are saved under it. */
  listKey: string
  /** Where the list opens: a saved position or an old page link. */
  opening: ListPosition | null
  /** Entries side by side: 1 for rows, 2 to 6 for cards. */
  columns: number
  /** Height of a row of entries in px (rows of fixed height). */
  rowHeight?: number
  /**
   * Cards: an entry with the most content it can have, measured hidden at the
   * width of a column to give every row the same height; `estimate` stands in
   * while nothing is measured.
   */
  probe?: { node: ReactNode; estimate: (columnWidth: number) => number }
  /** Space between two rows and two columns in px. */
  gap?: number
  /** What the list is, for screen readers. */
  label: string
  /** What its entries are: [one, many]. */
  noun: [string, string]
  /** Height of what sticks to the top above the rows, besides the page header. */
  stickyHeight?: number
  /** A change reloads the list (after a deletion or an edit). */
  refreshToken?: number
  /** Rows before the entries inside the grid, e.g. column headers (aria-rowindex 1). */
  header?: ReactNode
  /** Class of a row of entries (the grid of the columns). */
  rowClassName?: string
  /** Class of an entry's own element (cards only; a row is the entry when columns is 1). */
  itemClassName?: string
  renderItem: (item: T, index: number) => ReactNode
  renderPlaceholder: (index: number, state: RowState, retry: () => void) => ReactNode
  /** Enter on an entry: what a click on it does. */
  onActivate: (item: T, index: number, element: HTMLElement) => void
  /** Whether an entry is selected, for lists with a selection. */
  isSelected?: (item: T) => boolean
  /** The rows on screen changed (for callers that act on visible entries). */
  onVisibleChange?: (first: number, last: number) => void
}

/**
 * A long list of entries in rows of equal height: only the rows on screen (and
 * a few more) are in the page, the page itself scrolls. Rows that are not
 * loaded yet show placeholders of the same size, so nothing moves when they
 * arrive. A list sorted by a name gets the letter bar beside it.
 *
 * Keyboard: the list is one Tab stop. ↑/↓ (and ←/→ between cards), Home, End,
 * Page Up and Page Down move the focus and scroll along; Enter does what a click
 * on the entry does. Letters are left to the player's shortcuts.
 */
export function VirtualList<T>({
  list,
  snapshot,
  listKey,
  opening,
  columns,
  rowHeight: fixedRowHeight,
  probe,
  gap = 0,
  label,
  noun,
  stickyHeight = 0,
  refreshToken,
  header,
  rowClassName,
  itemClassName,
  renderItem,
  renderPlaceholder,
  onActivate,
  isSelected,
  onVisibleChange,
}: VirtualListProps<T>) {
  const override = useListLayoutOverride()
  const gridRef = useRef<HTMLDivElement>(null)
  const rowsRef = useRef<HTMLDivElement>(null)
  const headerProbe = useRef<HTMLDivElement>(null)
  const bottomProbe = useRef<HTMLDivElement>(null)
  const measuredHeader = useElementHeight(headerProbe)
  const measuredBottom = useElementHeight(bottomProbe)
  const headerHeight = override?.headerHeight ?? measuredHeader
  const bottomChrome = override?.bottomChrome ?? measuredBottom
  const stickyOffset = headerHeight + stickyHeight

  // Cards: the row height follows the column width.
  const contentRef = useRef<HTMLDivElement>(null)
  const probeRef = useRef<HTMLDivElement>(null)
  const width = useElementWidth(contentRef)
  const columnWidth = Math.max(0, (width - gap * (columns - 1)) / columns)
  const probeHeight = useElementHeight(probeRef, probe !== undefined)
  const itemHeight =
    fixedRowHeight ??
    override?.cardHeight ??
    (probeHeight > 0 ? probeHeight : Math.round(probe?.estimate(columnWidth) ?? 48))
  const rowHeight = Math.max(1, Math.ceil(itemHeight) + gap)

  const count = snapshot.count
  const maxRows = Math.max(1, Math.floor(MAX_LIST_PIXELS / Math.max(1, rowHeight)))
  const fullRows = Math.ceil(count / columns)
  const rowCount = Math.min(fullRows, maxRows)
  const shownItems = Math.min(count, rowCount * columns)
  const headerRows = header ? 1 : 0

  // Where the rows begin in the document; the window's scroll counts from there.
  const [scrollMargin, setScrollMargin] = useState(0)
  useLayoutEffect(() => {
    const el = rowsRef.current
    if (!el) return
    const top = documentTop(el)
    if (top !== scrollMargin) setScrollMargin(top)
  })

  const [focusWithin, setFocusWithin] = useState(false)
  const [active, setActive] = useState(0)
  const activeRow = focusWithin ? Math.floor(active / columns) : null

  // The focused row stays in the page even when it scrolls out of view, and its
  // entries stay loaded, so Enter still works on it.
  useEffect(() => {
    list?.keepRow(activeRow === null ? null : active)
  }, [list, activeRow, active])
  const rangeExtractor = useCallback(
    (range: Range) => {
      const indexes = defaultRangeExtractor(range)
      if (activeRow === null || activeRow >= range.count || indexes.includes(activeRow)) return indexes
      return [...indexes, activeRow].sort((a, b) => a - b)
    },
    [activeRow],
  )

  const virtualizer = useWindowVirtualizer({
    count: rowCount,
    estimateSize: () => rowHeight,
    overscan: 3,
    scrollMargin,
    scrollPaddingStart: stickyOffset,
    scrollPaddingEnd: bottomChrome,
    rangeExtractor,
  })

  useEffect(() => {
    virtualizer.measure()
  }, [virtualizer, rowHeight, columns])

  /* -------------------------------------------- visible rows and blocks */

  const scrollY = typeof window === 'undefined' ? 0 : window.scrollY
  const offsetInList = scrollY + stickyOffset - scrollMargin
  const firstRow = Math.max(0, Math.min(Math.max(0, rowCount - 1), Math.floor(offsetInList / rowHeight)))
  const firstItem = Math.min(firstRow * columns, Math.max(0, shownItems - 1))
  const range = virtualizer.range
  const visibleStart = range ? range.startIndex * columns : firstItem
  const visibleEnd = range ? Math.min(shownItems, (range.endIndex + 1) * columns) : firstItem + columns

  useEffect(() => {
    if (!list || shownItems === 0) return
    list.setVisibleRange(visibleStart, Math.max(visibleStart + 1, visibleEnd))
    onVisibleChange?.(visibleStart, visibleEnd)
  }, [list, visibleStart, visibleEnd, shownItems, onVisibleChange])

  /* ------------------------------------------------ opening and returning */

  // The position to open at belongs to the list it was given for. Without one
  // (a new filter or order) the list opens at its top.
  const pending = useRef<{ key: string; position: ListPosition } | null>(
    opening ? { key: listKey, position: opening } : null,
  )
  const restored = useRef(opening === null)
  // None at first, so that a list replacing another one (a tab) opens at its
  // top too, however far the window was scrolled.
  const previousKey = useRef<string | null>(null)
  useLayoutEffect(() => {
    if (previousKey.current === listKey) return
    previousKey.current = listKey
    pending.current = opening ? { key: listKey, position: opening } : null
    restored.current = opening === null
    setActive(0)
    if (opening) return
    const grid = gridRef.current
    if (!grid) return
    const top = Math.max(0, documentTop(grid) - headerHeight - 16)
    if (window.scrollY > top) window.scrollTo({ top, left: 0 })
  }, [listKey, opening, headerHeight])

  useLayoutEffect(() => {
    const target = pending.current
    if (!target || target.key !== listKey || snapshot.loading || !snapshot.index) return
    pending.current = null
    const item = Math.min(target.position.item, Math.max(0, shownItems - 1))
    const row = Math.floor(item / columns)
    const rows = rowsRef.current
    const listTop = rows ? documentTop(rows) : scrollMargin
    const top = Math.max(0, listTop + row * rowHeight + target.position.offset - stickyOffset)
    window.scrollTo({ top, left: 0 })
    setActive(item)
    restored.current = true
  })

  // Saving reads the window at that moment: what was rendered may be a row behind.
  const saveState = useRef({ listKey, rowHeight, columns, scrollMargin, stickyOffset, shownItems })
  useLayoutEffect(() => {
    saveState.current = { listKey, rowHeight, columns, scrollMargin, stickyOffset, shownItems }
  })
  const savePosition = useCallback(() => {
    const st = saveState.current
    if (!restored.current || st.shownItems === 0) return
    // Only while this list is what the address shows: not after leaving it,
    // when the window may already be back at the top of the next page.
    if (window.location.pathname !== '/library') return
    if (listKeyOf(new URLSearchParams(window.location.search)) !== st.listKey) return
    const offset = window.scrollY + st.stickyOffset - st.scrollMargin
    if (offset <= 0) {
      // The list's first row is below the top: the page opens as usual, with
      // its heading and filters.
      forgetListPosition(st.listKey)
      return
    }
    const row = Math.min(Math.floor(offset / st.rowHeight), Math.ceil(st.shownItems / st.columns) - 1)
    saveListPosition(st.listKey, {
      item: Math.min(row * st.columns, st.shownItems - 1),
      offset: Math.round(offset - row * st.rowHeight),
    })
  }, [])

  // Saved shortly after scrolling stops, and at once when the page unloads.
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout> | null = null
    const onScroll = () => {
      if (timer) clearTimeout(timer)
      timer = setTimeout(savePosition, 150)
    }
    window.addEventListener('scroll', onScroll, { passive: true })
    window.addEventListener('pagehide', savePosition)
    return () => {
      if (timer) clearTimeout(timer)
      window.removeEventListener('scroll', onScroll)
      window.removeEventListener('pagehide', savePosition)
    }
  }, [savePosition])

  // A list that opened (or was restored) remembers where it starts.
  useEffect(() => {
    if (shownItems > 0) savePosition()
  }, [listKey, shownItems, savePosition])

  // A new column count or row height (the window was resized) keeps the
  // first visible entry at the top instead of drifting through the list.
  const geometry = useRef({ rowHeight, columns, firstItem, stickyOffset })
  useLayoutEffect(() => {
    const before = geometry.current
    geometry.current = { rowHeight, columns, firstItem, stickyOffset }
    const rows = rowsRef.current
    if (!restored.current || !rows) return
    const listTop = documentTop(rows)
    if (before.rowHeight === rowHeight && before.columns === columns) {
      // What sticks above the rows got another height. It is measured only
      // after a list opened deep down, which would leave it that much too low.
      const moved = stickyOffset - before.stickyOffset
      if (moved !== 0 && window.scrollY + before.stickyOffset - listTop >= 0 && window.scrollY > 0) {
        window.scrollTo({ top: Math.max(0, window.scrollY - moved), left: 0 })
      }
      return
    }
    if (offsetInList <= 0) return
    const top = listTop + Math.floor(before.firstItem / columns) * rowHeight - stickyOffset
    window.scrollTo({ top: Math.max(0, top), left: 0 })
  })

  const refreshed = useRef(refreshToken)
  useEffect(() => {
    if (refreshed.current === refreshToken) return
    refreshed.current = refreshToken
    list?.reload()
  }, [refreshToken, list])

  /* ------------------------------------------------------------ keyboard */

  const focusTarget = useRef<number | null>(null)
  const moveTo = (item: number) => {
    const next = Math.max(0, Math.min(shownItems - 1, item))
    setActive(next)
    focusTarget.current = next
    virtualizer.scrollToIndex(Math.floor(next / columns), { align: 'auto' })
  }

  // The entry Tab lands on: the focused one, else the first one on screen.
  const tabItem = focusWithin ? active : firstItem

  useLayoutEffect(() => {
    const grid = gridRef.current
    if (!grid) return
    if (focusTarget.current !== null) {
      const el = grid.querySelector<HTMLElement>(`[data-item-index="${focusTarget.current}"]`)
      if (el) {
        el.focus({ preventScroll: true })
        focusTarget.current = null
      }
    }
    // Controls inside entries are reachable by Tab in the active entry only,
    // so the list stays one stop however long it is.
    for (const entry of grid.querySelectorAll<HTMLElement>('[data-item-index]')) {
      const isActive = Number(entry.dataset.itemIndex) === tabItem
      for (const inner of entry.querySelectorAll<HTMLElement>(FOCUSABLE)) {
        if (isActive) {
          if (inner.dataset.rovingOff !== undefined) {
            inner.removeAttribute('tabindex')
            delete inner.dataset.rovingOff
          }
        } else if (inner.getAttribute('tabindex') !== '-1') {
          inner.setAttribute('tabindex', '-1')
          inner.dataset.rovingOff = ''
        }
      }
    }
  })

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    const target = event.target as HTMLElement
    // Menus and dialogs opened from a row render in a portal; their keys are theirs.
    if (!event.currentTarget.contains(target)) return
    if (target.closest('input:not([type=checkbox]), select, textarea')) return
    const entry = target.closest<HTMLElement>('[data-item-index]')
    if (!entry && !rowsRef.current?.contains(target)) return
    const current = entry ? Number(entry.dataset.itemIndex) : active
    const perPage = Math.max(1, Math.floor((window.innerHeight - stickyOffset - bottomChrome) / rowHeight)) * columns
    let next: number | null = null
    switch (event.key) {
      case 'ArrowDown':
        next = current + columns
        break
      case 'ArrowUp':
        next = current - columns
        break
      case 'ArrowRight':
        if (columns > 1) next = current + 1
        break
      case 'ArrowLeft':
        if (columns > 1) next = current - 1
        break
      case 'Home':
        next = 0
        break
      case 'End':
        next = shownItems - 1
        break
      case 'PageDown':
        next = current + perPage
        break
      case 'PageUp':
        next = current - perPage
        break
      case 'Enter': {
        if (!entry || target !== entry) return
        const item = list?.row(current)
        if (item === undefined) return
        event.preventDefault()
        onActivate(item, current, entry)
        return
      }
    }
    if (next === null || shownItems === 0) return
    event.preventDefault()
    moveTo(next)
  }

  const handleFocus = (event: FocusEvent<HTMLDivElement>) => {
    setFocusWithin(true)
    const entry = (event.target as HTMLElement).closest<HTMLElement>('[data-item-index]')
    if (entry && event.currentTarget.contains(entry)) setActive(Number(entry.dataset.itemIndex))
  }
  const handleBlur = (event: FocusEvent<HTMLDivElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocusWithin(false)
  }

  /* ---------------------------------------------------------- letter bar */

  const letters = snapshot.index?.letters ?? []
  // A row where a new letter begins counts as that letter: after a jump to C
  // the bar shows C even when the row starts with the last names under B.
  const currentLetter =
    letters.length > 0 ? letterAt(letters, Math.min(firstItem + columns - 1, Math.max(0, shownItems - 1))) : null
  const jumpToLetter = (group: ListLetter) => {
    const item = Math.min(group.start, Math.max(0, shownItems - 1))
    setActive(item)
    virtualizer.scrollToIndex(Math.floor(item / columns), { align: 'start' })
  }

  /* -------------------------------------------------------------- render */

  const retry = useCallback(() => list?.retry(), [list])
  const virtualRows = virtualizer.getVirtualItems()
  const rowsHeight = virtualizer.getTotalSize()
  const barTop = stickyOffset + 8

  return (
    <div className="flex items-start gap-1.5 sm:gap-3">
      {/* Probes: the sticky header's and the bottom bars' heights come from CSS. */}
      <div ref={headerProbe} aria-hidden className="pointer-events-none invisible absolute h-(--app-header-height) w-0" />
      <div ref={bottomProbe} aria-hidden className="pointer-events-none invisible absolute h-(--bottom-chrome) w-0" />

      <div ref={contentRef} className="relative min-w-0 flex-1">
        {probe && (
          <div
            ref={probeRef}
            aria-hidden
            inert
            className="pointer-events-none invisible absolute top-0 left-0 -z-10"
            style={{ width: columnWidth || undefined }}
          >
            {probe.node}
          </div>
        )}
        <div
          ref={gridRef}
          role="grid"
          aria-label={label}
          aria-rowcount={snapshot.index ? rowCount + headerRows : -1}
          aria-colcount={columns > 1 ? columns : undefined}
          aria-multiselectable={isSelected ? true : undefined}
          aria-busy={snapshot.loading || undefined}
          onKeyDown={handleKeyDown}
          onFocus={handleFocus}
          onBlur={handleBlur}
        >
          {header}
          <div ref={rowsRef} role="rowgroup" className="relative w-full" style={{ height: rowsHeight }}>
            {virtualRows.map((virtualRow) => {
              const r = virtualRow.index
              const top = virtualRow.start - scrollMargin
              const style = {
                transform: `translateY(${top}px)`,
                height: rowHeight - gap,
                ...(columns > 1
                  ? { display: 'grid', gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`, columnGap: gap }
                  : {}),
              }
              if (columns === 1) {
                const item = list?.row(r)
                const state: RowState = item !== undefined ? 'loaded' : (list?.rowState(r) ?? 'loading')
                return (
                  <div
                    key={virtualRow.key}
                    role="row"
                    aria-rowindex={r + 1 + headerRows}
                    aria-busy={item === undefined || undefined}
                    aria-selected={isSelected && item !== undefined ? isSelected(item) : undefined}
                    data-item-index={r}
                    tabIndex={r === tabItem ? 0 : -1}
                    style={style}
                    className={cn('absolute top-0 left-0 w-full outline-none', rowClassName)}
                  >
                    {item !== undefined ? renderItem(item, r) : renderPlaceholder(r, state, retry)}
                  </div>
                )
              }
              const cells: ReactNode[] = []
              for (let c = 0; c < columns; c++) {
                const i = r * columns + c
                if (i >= shownItems) break
                const item = list?.row(i)
                const state: RowState = item !== undefined ? 'loaded' : (list?.rowState(i) ?? 'loading')
                cells.push(
                  <div
                    key={i}
                    role="gridcell"
                    aria-colindex={c + 1}
                    aria-busy={item === undefined || undefined}
                    data-item-index={i}
                    tabIndex={i === tabItem ? 0 : -1}
                    className={cn('min-w-0 outline-none', itemClassName)}
                  >
                    {item !== undefined ? renderItem(item, i) : renderPlaceholder(i, state, retry)}
                  </div>,
                )
              }
              return (
                <div
                  key={virtualRow.key}
                  role="row"
                  aria-rowindex={r + 1 + headerRows}
                  style={style}
                  className={cn('absolute top-0 left-0 w-full', rowClassName)}
                >
                  {cells}
                </div>
              )
            })}
          </div>
        </div>
        {snapshot.indexError !== null && (
          // Rows may still be there (the first ones, or those before a failed
          // reload), but the list does not go on without its index.
          <div
            role="alert"
            className="sticky z-10 mt-3 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-destructive/40 bg-card px-3 py-2 text-sm"
            style={{ bottom: bottomChrome + 12 }}
          >
            <span>Die Liste konnte nicht vollständig geladen werden.</span>
            <Button variant="secondary" size="sm" onClick={retry}>
              Erneut versuchen
            </Button>
          </div>
        )}
        {fullRows > rowCount && (
          <p className="mt-4 text-center text-xs text-muted-foreground">
            Die Liste zeigt die ersten {formatNumber(shownItems)} von {formatNumber(count)} {noun[1]}. Grenze sie mit
            Filtern ein, um den Rest zu sehen.
          </p>
        )}
      </div>

      {letters.length > 0 && (
        <LetterBar
          letters={letters}
          current={currentLetter}
          onJump={jumpToLetter}
          noun={noun}
          className="sticky self-start"
          style={{
            top: barTop,
            height: `min(${Math.max(rowsHeight + (header ? 48 : 0), 240)}px, calc(100dvh - ${barTop + 8}px - ${bottomChrome}px))`,
          }}
        />
      )}
    </div>
  )
}
