import { createContext, useContext, useEffect, useLayoutEffect, useState } from 'react'
import type { RefObject } from 'react'

/**
 * Sizes the library lists take from the layout. The browser measures them;
 * tests, whose DOM has no layout, provide them through ListLayoutContext.
 */
export interface ListLayout {
  /** Width of the list's content box in px. */
  width?: number
  /** Height of one card in px (without the gap). */
  cardHeight?: number
  /** Height of the sticky page header in px. */
  headerHeight?: number
  /** Height of what is fixed to the bottom edge (player and navigation) in px. */
  bottomChrome?: number
}

export const ListLayoutContext = createContext<ListLayout | null>(null)

export function useListLayoutOverride(): ListLayout | null {
  return useContext(ListLayoutContext)
}

/** Width of an element, kept up to date. */
export function useElementWidth(ref: RefObject<HTMLElement | null>): number {
  const override = useListLayoutOverride()?.width
  const [width, setWidth] = useState(0)
  useLayoutEffect(() => {
    const el = ref.current
    if (!el || override !== undefined) return
    setWidth(el.clientWidth)
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => setWidth(el.clientWidth))
    observer.observe(el)
    return () => observer.disconnect()
  }, [ref, override])
  return override ?? width
}

/** Height of an element, kept up to date (0 while it is not rendered). */
export function useElementHeight(ref: RefObject<HTMLElement | null>, enabled = true): number {
  const [height, setHeight] = useState(0)
  useLayoutEffect(() => {
    const el = ref.current
    if (!el || !enabled) {
      setHeight(0)
      return
    }
    setHeight(el.offsetHeight)
    if (typeof ResizeObserver === 'undefined') return
    const observer = new ResizeObserver(() => setHeight(el.offsetHeight))
    observer.observe(el)
    return () => observer.disconnect()
  }, [ref, enabled])
  return height
}

/**
 * True while a sticky element is held at the top: its place in the page, marked
 * by an empty element right before it, has scrolled past `top` pixels.
 */
export function useStuck(marker: RefObject<HTMLElement | null>, top: number, enabled = true): boolean {
  const [stuck, setStuck] = useState(false)
  useEffect(() => {
    const el = marker.current
    if (!el || !enabled || typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(
      ([entry]) => setStuck(entry !== undefined && !entry.isIntersecting && entry.boundingClientRect.top < top + 1),
      { rootMargin: `-${top + 1}px 0px 0px 0px` },
    )
    observer.observe(el)
    return () => observer.disconnect()
  }, [marker, top, enabled])
  return stuck && enabled
}

/** True while the media query matches. */
export function useMediaQuery(query: string): boolean {
  const get = () => typeof window !== 'undefined' && typeof window.matchMedia === 'function' && window.matchMedia(query).matches
  const [matches, setMatches] = useState(get)
  useEffect(() => {
    if (typeof window.matchMedia !== 'function') return
    const mql = window.matchMedia(query)
    const update = () => setMatches(mql.matches)
    update()
    mql.addEventListener?.('change', update)
    return () => mql.removeEventListener?.('change', update)
  }, [query])
  return matches
}

/**
 * The card columns of the library grids. From md on the sidebar takes a part of
 * the width, so the next step follows later: a card never gets narrower than
 * about 130 px, which a title needs.
 */
export function useGridColumns(): number {
  const sm = useMediaQuery('(min-width: 40rem)')
  const lg = useMediaQuery('(min-width: 64rem)')
  const xl = useMediaQuery('(min-width: 80rem)')
  const full = useMediaQuery('(min-width: 90rem)')
  return full ? 6 : xl ? 5 : lg ? 4 : sm ? 3 : 2
}
