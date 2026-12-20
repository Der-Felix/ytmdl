import type { ListLetter } from '@/types/api'

/** The letters a list sorted by a name can have, in ascending order. */
const ALPHABET = ['#', ...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'.split(''), '…']

export interface LetterEntry {
  letter: string
  /** The group in the list, or null when no name starts with the letter. */
  group: ListLetter | null
}

/**
 * Every letter of the bar in the list's order: '#' and A to Z always, so the
 * bar keeps its shape, '…' only when the list has names in other scripts.
 * Letters without names are there but have no group.
 */
export function letterEntries(letters: ListLetter[]): LetterEntry[] {
  const byLetter = new Map(letters.map((l) => [l.letter, l]))
  const entries = ALPHABET.filter((letter) => letter !== '…' || byLetter.has('…')).map((letter) => ({
    letter,
    group: byLetter.get(letter) ?? null,
  }))
  // Letters the server knows and the bar does not: kept, at the end.
  for (const l of letters) if (!ALPHABET.includes(l.letter)) entries.push({ letter: l.letter, group: l })
  // A descending list (Z to A) gets a descending bar.
  const first = letters[0]
  const last = letters[letters.length - 1]
  if (first && last && first !== last && ALPHABET.indexOf(first.letter) > ALPHABET.indexOf(last.letter)) {
    entries.reverse()
  }
  return entries
}

/** The group an entry of the list belongs to. */
export function letterAt(letters: ListLetter[], item: number): string | null {
  let current: string | null = null
  for (const l of letters) {
    if (l.start <= item && item < l.start + l.count) return l.letter
    if (l.start <= item) current = l.letter
  }
  return current
}
