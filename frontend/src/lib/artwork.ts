/** Same-origin artwork from catalog-owned local files. Never proxies an arbitrary URL. */
export function libraryArtwork(kind: 'artists' | 'releases' | 'tracks', id: string): string {
  return `/api/v1/library/${kind}/${encodeURIComponent(id)}/artwork`
}

/** The longest side in pixels of the covers the server offers: rows, grids, album pages. */
export type CoverSize = 128 | 384 | 800

/**
 * A small version of a local cover. With the hash from a list the browser keeps
 * it for good; without one, the server is asked again each time.
 */
export function libraryCover(kind: 'artists' | 'releases', id: string, size: CoverSize, hash?: string): string {
  const address = `/api/v1/library/${kind}/${encodeURIComponent(id)}/cover/${size}`
  return hash ? `${address}?v=${hash}` : address
}

/** The cover of a library track is that of its release, so an album loads one image. */
export function trackCover(track: { id: string; release_id?: string; cover_hash?: string }, size: CoverSize): string {
  return track.release_id
    ? libraryCover('releases', track.release_id, size, track.cover_hash)
    : libraryArtwork('tracks', track.id)
}
