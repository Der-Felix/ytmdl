import { expect, test } from 'bun:test'

import { libraryCover, trackCover } from './artwork'

test('a cover address is permanent only with its hash', () => {
  expect(libraryCover('releases', 'r/1', 384, 'abc')).toBe('/api/v1/library/releases/r%2F1/cover/384?v=abc')
  expect(libraryCover('artists', 'a1', 128)).toBe('/api/v1/library/artists/a1/cover/128')
})

test('all titles of an album share one cover address', () => {
  const first = trackCover({ id: 't1', release_id: 'r1', cover_hash: 'abc' }, 128)
  expect(trackCover({ id: 't2', release_id: 'r1', cover_hash: 'abc' }, 128)).toBe(first)
  expect(trackCover({ id: 't3' }, 128)).toBe('/api/v1/library/tracks/t3/artwork')
})
