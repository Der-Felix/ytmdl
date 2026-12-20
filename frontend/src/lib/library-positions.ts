/**
 * Where the library's lists were left: the first visible entry of each list,
 * kept for the browser tab (sessionStorage), so Back from a detail page and a
 * reload open the list where it was, even deep down and before its rows
 * have loaded. A list is named by its key (view, filters and order) and kept
 * for its history entry, so following a link to the library starts at the top.
 */

import { historyEntryId } from '@/lib/router'

const STORAGE_KEY = 'ytmdl:library-positions'
/** Lists remembered at most; the oldest is forgotten first. */
const MAX_LISTS = 20

/** An entry of a list and how far its row was scrolled past the top. */
export interface ListPosition {
  item: number
  /** Pixels of the entry's row above the visible area. */
  offset: number
}

type Stored = Record<string, ListPosition & { at: number }>

function readAll(): Stored {
  try {
    const raw = window.sessionStorage.getItem(STORAGE_KEY)
    const parsed: unknown = raw ? JSON.parse(raw) : {}
    return parsed && typeof parsed === 'object' ? (parsed as Stored) : {}
  } catch {
    return {}
  }
}

const stored = (key: string) => `${historyEntryId()} ${key}`

export function readListPosition(key: string): ListPosition | null {
  const entry = readAll()[stored(key)]
  if (!entry || !Number.isFinite(entry.item) || entry.item < 0) return null
  return { item: Math.floor(entry.item), offset: Number.isFinite(entry.offset) ? Math.max(0, entry.offset) : 0 }
}

export function saveListPosition(key: string, position: ListPosition): void {
  try {
    const all = readAll()
    all[stored(key)] = { ...position, at: Date.now() }
    const keys = Object.keys(all)
    if (keys.length > MAX_LISTS) {
      keys
        .sort((a, b) => (all[a]?.at ?? 0) - (all[b]?.at ?? 0))
        .slice(0, keys.length - MAX_LISTS)
        .forEach((k) => delete all[k])
    }
    window.sessionStorage.setItem(STORAGE_KEY, JSON.stringify(all))
  } catch {
    // Storage full or disabled: the list simply opens at its top next time.
  }
}

/** The list opens at the top of the page again. */
export function forgetListPosition(key: string): void {
  try {
    const all = readAll()
    if (!(stored(key) in all)) return
    delete all[stored(key)]
    window.sessionStorage.setItem(STORAGE_KEY, JSON.stringify(all))
  } catch {
    // Storage disabled: there was nothing to forget.
  }
}

/** URL parameters that do not change which list is shown. */
const NOT_LIST_PARAMS = new Set(['track', 'page'])

/** The key of the list a library URL shows: its view, filters and order. */
export function listKeyOf(params: URLSearchParams): string {
  const entries = [...params.entries()].filter(([k, v]) => !NOT_LIST_PARAMS.has(k) && v !== '')
  entries.sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))
  const view = params.get('view') || 'releases'
  return `${view}?${new URLSearchParams(entries.filter(([k]) => k !== 'view')).toString()}`
}

/** Entries per page in the paged lists before: 24 cards or 50 titles. */
export function rowOfOldPage(view: string, page: number): number {
  const size = view === 'tracks' ? 50 : 24
  return Math.max(0, Math.floor(page) - 1) * size
}
