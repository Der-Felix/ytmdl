import { describe, expect, it, mock } from 'bun:test'
import { fireEvent, render, screen, within } from '@testing-library/react'

import { LetterBar } from '@/components/library/LetterBar'
import { letterAt, letterEntries } from '@/lib/letters'
import type { ListLetter } from '@/types/api'

/*
 * The letter bar beside a list sorted by a name. The bar is 280 px tall in
 * these tests (its rectangle is given, the DOM has no layout): 28 letters of
 * 10 px each, '#' first and '…' last.
 */

const letters: ListLetter[] = [
  { letter: '#', start: 0, count: 3 },
  { letter: 'A', start: 3, count: 10 },
  { letter: 'C', start: 13, count: 1 },
  { letter: 'Z', start: 14, count: 2 },
  { letter: '…', start: 16, count: 4 },
]

function renderBar(current: string | null = 'A') {
  const onJump = mock((_group: ListLetter) => {})
  render(<LetterBar letters={letters} current={current} onJump={onJump} noun={['Künstler', 'Künstler']} />)
  const bar = screen.getByRole('toolbar', { name: 'Zu Anfangsbuchstabe springen' })
  bar.getBoundingClientRect = () => DOMRect.fromRect({ x: 0, y: 100, width: 24, height: 280 })
  return { bar, onJump }
}

describe('letterEntries', () => {
  it('always has # and A to Z, … only when names of other scripts exist', () => {
    expect(letterEntries(letters).map((e) => e.letter).join('')).toBe('#ABCDEFGHIJKLMNOPQRSTUVWXYZ…')
    expect(letterEntries(letters.slice(0, 2)).map((e) => e.letter)).not.toContain('…')
    expect(letterEntries(letters).find((e) => e.letter === 'B')?.group).toBeNull()
  })

  it('runs from Z to A for a descending list', () => {
    const desc = [...letters].reverse().map((l, i) => ({ ...l, start: i }))
    expect(letterEntries(desc)[0]!.letter).toBe('…')
    expect(letterEntries(desc).at(-1)!.letter).toBe('#')
  })

  it('finds the group of an entry', () => {
    expect(letterAt(letters, 0)).toBe('#')
    expect(letterAt(letters, 12)).toBe('A')
    expect(letterAt(letters, 13)).toBe('C')
    expect(letterAt(letters, 19)).toBe('…')
  })
})

describe('LetterBar', () => {
  it('labels every letter for screen readers and greys out letters without names', () => {
    const { bar } = renderBar()
    expect(within(bar).getByRole('button', { name: 'Ziffern und Zeichen: 3 Künstler' })).toBeTruthy()
    expect(within(bar).getByRole('button', { name: 'C: 1 Künstler' })).toBeTruthy()
    expect(within(bar).getByRole('button', { name: 'Andere Schriften: 4 Künstler' })).toBeTruthy()
    const b = within(bar).getByRole('button', { name: 'B: keine Künstler' })
    expect(b.getAttribute('aria-disabled')).toBe('true')
    expect(within(bar).getByRole('button', { name: 'A: 10 Künstler' }).getAttribute('aria-current')).toBe('true')
  })

  it('jumps on a click, never to a letter without names', () => {
    const { bar, onJump } = renderBar()
    fireEvent.click(within(bar).getByRole('button', { name: 'C: 1 Künstler' }))
    expect(onJump).toHaveBeenLastCalledWith(letters[2]!)
    fireEvent.click(within(bar).getByRole('button', { name: 'B: keine Künstler' }))
    expect(onJump).toHaveBeenCalledTimes(1)
  })

  it('is one Tab stop; the arrows skip letters without names, Enter jumps', () => {
    const { bar, onJump } = renderBar()
    const stops = within(bar).getAllByRole('button').filter((b) => b.tabIndex === 0)
    expect(stops).toHaveLength(1)
    expect(stops[0]!.textContent).toBe('A')
    stops[0]!.focus()
    fireEvent.keyDown(stops[0]!, { key: 'ArrowDown' })
    expect(document.activeElement?.textContent).toBe('C')
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' })
    expect(document.activeElement?.textContent).toBe('Z')
    fireEvent.keyDown(document.activeElement!, { key: 'Home' })
    expect(document.activeElement?.textContent).toBe('#')
    fireEvent.keyDown(document.activeElement!, { key: 'End' })
    expect(document.activeElement?.textContent).toBe('…')
    fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' })
    expect(document.activeElement?.textContent).toBe('Z')
    // Enter on a button is a click.
    fireEvent.click(document.activeElement!)
    expect(onJump).toHaveBeenLastCalledWith(letters[3]!)
  })

  it('scrubs through the letters while a finger drags along it', () => {
    const { bar, onJump } = renderBar()
    // Letter i spans y = 100 + 10 i to 110 + 10 i.
    fireEvent.pointerDown(bar, { pointerId: 1, button: 0, clientY: 115 })
    expect(onJump).toHaveBeenLastCalledWith(letters[1]!)
    // Over B (no names) the next letter with names is taken: C.
    fireEvent.pointerMove(bar, { pointerId: 1, clientY: 125 })
    expect(onJump).toHaveBeenLastCalledWith(letters[2]!)
    // Staying on a letter does not jump again.
    fireEvent.pointerMove(bar, { pointerId: 1, clientY: 136 })
    expect(onJump).toHaveBeenCalledTimes(2)
    fireEvent.pointerMove(bar, { pointerId: 1, clientY: 365 })
    expect(onJump).toHaveBeenLastCalledWith(letters[3]!)
    fireEvent.pointerUp(bar, { pointerId: 1 })
    // Moving without a pressed pointer does nothing.
    fireEvent.pointerMove(bar, { pointerId: 1, clientY: 105 })
    expect(onJump).toHaveBeenCalledTimes(3)
  })
})
