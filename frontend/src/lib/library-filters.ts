/** The library's state in the address: view, filters and order. */
export interface LibraryFilters {
  q: string
  genre: string
  genreMissing: boolean
  sort: string
  order: string
  type: string
  lyrics: string
  year: number | undefined
  favorite: boolean
  artistId: string
  releaseId: string
}

/** The orders each list knows; the server refuses any other. */
const SORTS: Record<string, readonly string[]> = {
  artists: ['name', 'recent', 'release_count'],
  releases: ['recent', 'year', 'title', 'artist'],
  tracks: ['relevance', 'recent', 'title', 'artist', 'album', 'year', 'duration', 'track_number'],
}

/** Whether a view can be sorted this way. */
export function knowsSort(view: string, sort: string): boolean {
  return SORTS[view]?.includes(sort) ?? false
}

/** Reads the address. An order the view does not know counts as none. */
export function parseLibraryFilters(params: URLSearchParams): LibraryFilters {
  const known = knowsSort(params.get('view') || 'releases', params.get('sort') || '')
  const year = params.get('year') ? parseInt(params.get('year')!, 10) : undefined
  return {
    q: params.get('q') || '',
    genre: params.get('genre') || '',
    genreMissing: params.get('genre_missing') === 'true',
    sort: known ? params.get('sort')! : '',
    order: known || !params.get('sort') ? params.get('order') || '' : '',
    type: params.get('type') || '',
    lyrics: params.get('lyrics') || '',
    year: year !== undefined && Number.isFinite(year) ? year : undefined,
    favorite: params.get('favorite') === 'true' || params.get('favorite') === '1',
    artistId: params.get('artist') || '',
    releaseId: params.get('release') || '',
  }
}

/** Changes parameters of the library's address; empty values are removed. */
export type UpdateLibraryUrl = (
  params: Record<string, string | number | boolean | undefined>,
  replace?: boolean,
) => void

/**
 * The order a list has when the address names none, as the server has it:
 * names and numbers ascend; dates, years, durations and counts descend.
 */
export function defaultOrder(sort: string): 'asc' | 'desc' {
  return sort === 'recent' || sort === 'year' || sort === 'duration' || sort === 'release_count' ? 'desc' : 'asc'
}
