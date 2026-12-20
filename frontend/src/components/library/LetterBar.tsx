import { useMemo, useRef, useState } from 'react'
import type { CSSProperties, KeyboardEvent, PointerEvent } from 'react'

import { cn } from '@/lib/utils'
import { formatNumber } from '@/lib/utils/format'
import { letterEntries } from '@/lib/letters'
import type { LetterEntry } from '@/lib/letters'
import type { ListLetter } from '@/types/api'

interface LetterBarProps {
  letters: ListLetter[]
  /** The letter of the first visible entry. */
  current: string | null
  onJump: (group: ListLetter) => void
  /** What the entries are, for the labels: [one, many]. */
  noun: [string, string]
  style?: CSSProperties
  className?: string
}

/**
 * The letters beside a list sorted by a name. A click, a tap or dragging a
 * finger along it jumps to the names with that initial; with the keyboard it
 * is one stop, ↑/↓ move between letters and Enter jumps. Letters without names
 * stay in place, greyed out, so the bar never changes shape.
 */
export function LetterBar({ letters, current, onJump, noun, style, className }: LetterBarProps) {
  const entries = useMemo(() => letterEntries(letters), [letters])
  const [focused, setFocused] = useState<number | null>(null)
  const [dragLetter, setDragLetter] = useState<string | null>(null)
  const buttons = useRef<(HTMLButtonElement | null)[]>([])
  const lastJump = useRef<string | null>(null)
  /** The pointer dragging along the bar, if one is. */
  const dragging = useRef<number | null>(null)

  const currentIndex = entries.findIndex((e) => e.letter === current)
  const firstEnabled = entries.findIndex((e) => e.group)
  // One tab stop: the letter last moved to, else the current one.
  const tabStop = focused ?? (currentIndex >= 0 && entries[currentIndex]?.group ? currentIndex : firstEnabled)

  const jump = (entry: LetterEntry | undefined) => {
    if (!entry?.group) return
    onJump(entry.group)
  }

  /** The nearest letter with names to entry i: i itself, else the next, else the previous. */
  const nearestEnabled = (i: number): number => {
    for (let j = i; j < entries.length; j++) if (entries[j]?.group) return j
    for (let j = i - 1; j >= 0; j--) if (entries[j]?.group) return j
    return -1
  }

  const entryAtPointer = (event: PointerEvent<HTMLDivElement>): number => {
    const rect = event.currentTarget.getBoundingClientRect()
    if (rect.height <= 0) return -1
    const i = Math.floor(((event.clientY - rect.top) / rect.height) * entries.length)
    return nearestEnabled(Math.max(0, Math.min(entries.length - 1, i)))
  }

  const jumpToPointer = (event: PointerEvent<HTMLDivElement>) => {
    const i = entryAtPointer(event)
    const entry = entries[i]
    if (!entry?.group || lastJump.current === entry.letter) return
    lastJump.current = entry.letter
    setDragLetter(entry.letter)
    onJump(entry.group)
  }

  const moveFocus = (to: number) => {
    setFocused(to)
    buttons.current[to]?.focus()
  }

  const handleKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return
    const from = focused ?? tabStop
    const step = (dir: 1 | -1): number => {
      for (let j = from + dir; j >= 0 && j < entries.length; j += dir) if (entries[j]?.group) return j
      return from
    }
    let to: number | null = null
    if (event.key === 'ArrowDown' || event.key === 'ArrowRight') to = step(1)
    else if (event.key === 'ArrowUp' || event.key === 'ArrowLeft') to = step(-1)
    else if (event.key === 'Home') to = nearestEnabled(0)
    else if (event.key === 'End') {
      for (let j = entries.length - 1; j >= 0; j--) if (entries[j]?.group) { to = j; break }
    }
    if (to === null || to < 0) return
    event.preventDefault()
    moveFocus(to)
  }

  return (
    <div
      role="toolbar"
      aria-orientation="vertical"
      aria-label="Zu Anfangsbuchstabe springen"
      onKeyDown={handleKeyDown}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setFocused(null)
      }}
      onPointerDown={(event) => {
        if (event.button !== 0) return
        // Dragging along the bar scrubs through the letters.
        event.currentTarget.setPointerCapture?.(event.pointerId)
        dragging.current = event.pointerId
        lastJump.current = null
        jumpToPointer(event)
      }}
      onPointerMove={(event) => {
        if (dragging.current === event.pointerId) jumpToPointer(event)
      }}
      onPointerUp={() => {
        dragging.current = null
        lastJump.current = null
        setDragLetter(null)
      }}
      onPointerCancel={() => {
        dragging.current = null
        lastJump.current = null
        setDragLetter(null)
      }}
      style={style}
      className={cn(
        'relative flex w-6 shrink-0 touch-none flex-col items-stretch select-none sm:w-7',
        className,
      )}
    >
      {entries.map((entry, i) => {
        const isCurrent = entry.letter === current
        const count = entry.group?.count ?? 0
        return (
          <button
            key={entry.letter}
            ref={(el) => {
              buttons.current[i] = el
            }}
            type="button"
            tabIndex={i === tabStop ? 0 : -1}
            aria-disabled={entry.group ? undefined : true}
            aria-current={isCurrent ? 'true' : undefined}
            aria-label={
              entry.group
                ? `${entry.letter === '#' ? 'Ziffern und Zeichen' : entry.letter === '…' ? 'Andere Schriften' : entry.letter}: ${formatNumber(count)} ${count === 1 ? noun[0] : noun[1]}`
                : `${entry.letter === '#' ? 'Ziffern und Zeichen' : entry.letter}: keine ${noun[1]}`
            }
            onFocus={() => setFocused(i)}
            onClick={() => jump(entry)}
            className={cn(
              'focus-ring flex min-h-0 flex-1 items-center justify-center rounded-md text-[0.625rem] leading-none font-semibold sm:text-[0.6875rem]',
              'transition-colors duration-(--duration-fast)',
              entry.group
                ? 'text-muted-foreground hover:text-foreground'
                : 'cursor-default text-muted-foreground/35',
              isCurrent && 'bg-primary/15 text-primary hover:text-primary',
            )}
          >
            <span aria-hidden>{entry.letter}</span>
          </button>
        )
      })}
      {dragLetter && (
        // Under the finger the bar cannot be read: the letter shows beside it.
        <div
          aria-hidden
          className="pointer-events-none absolute top-1/2 right-full mr-3 flex size-14 -translate-y-1/2 items-center justify-center rounded-2xl border border-border bg-surface font-heading text-2xl font-semibold text-foreground shadow-lg shadow-overlay/40"
        >
          {dragLetter}
        </div>
      )}
    </div>
  )
}
