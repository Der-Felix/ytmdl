import { RotateCwIcon } from 'lucide-react'

import { Button } from '@/components/ui/button'
import type { RowState } from '@/lib/windowed-list'

/**
 * Cards of the library grids that are measured or not loaded yet. Every row
 * of a grid has the height of its fullest card (see VirtualList's probe), so
 * a card that arrives replaces its placeholder without moving anything.
 */

/** A release card with the most it can show: two lines of title, one of details. */
export function ReleaseCardProbe() {
  return (
    <div className="panel flex flex-col gap-3 p-3">
      <div className="aspect-square w-full rounded-2xl border border-border" />
      <div className="min-w-0 flex-1 space-y-1 px-1">
        <span className="block line-clamp-2 font-heading text-sm leading-snug font-medium">
          W<br />W
        </span>
        <p className="truncate text-xs">W</p>
      </div>
    </div>
  )
}

/** Without layout: a release card's height from its column width. */
export function estimateReleaseCard(columnWidth: number): number {
  return Math.max(120, columnWidth + 71)
}

/** An artist card with the most it can show: two lines of name, counts, genres, provider. */
export function ArtistCardProbe() {
  return (
    <div className="panel flex flex-col items-center gap-4 p-5 text-center">
      <div className="w-28 max-w-full">
        <div className="aspect-square w-full rounded-full border border-border" />
      </div>
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <span className="block line-clamp-2 font-heading text-[0.9375rem] leading-snug font-semibold">
          W<br />W
        </span>
        <p className="text-xs">
          <span className="whitespace-nowrap">8.888 Releases ·</span>{' '}
          <span className="whitespace-nowrap">88.888 Titel</span>
          <span className="mt-1 block line-clamp-1">Genre · Genre</span>
        </p>
        <p className="mt-auto pt-1 text-[0.6875rem]">YouTube Music</p>
      </div>
    </div>
  )
}

/** Without layout: an artist card's height from its column width. */
export function estimateArtistCard(columnWidth: number): number {
  return Math.min(112, Math.max(0, columnWidth - 42)) + 180
}

export function CardPlaceholder({
  shape,
  state,
  retry,
}: {
  shape: 'square' | 'circle'
  state: RowState
  retry: () => void
}) {
  if (state === 'error') {
    return (
      <div className="panel flex h-full flex-col items-center justify-center gap-2 p-3 text-center text-xs text-muted-foreground">
        <span>Nicht geladen</span>
        <Button size="sm" variant="ghost" className="h-7 gap-1.5 text-xs" onClick={retry}>
          <RotateCwIcon className="size-3.5" aria-hidden />
          Erneut versuchen
        </Button>
      </div>
    )
  }
  const pulse = 'animate-pulse bg-muted motion-reduce:animate-none'
  if (shape === 'circle') {
    return (
      <div aria-label="Wird geladen" className="panel flex h-full flex-col items-center gap-4 p-5">
        <div className={`aspect-square w-28 max-w-full rounded-full ${pulse}`} />
        <div className={`h-3.5 w-3/4 rounded ${pulse}`} />
        <div className={`h-3 w-1/2 rounded ${pulse}`} />
      </div>
    )
  }
  return (
    <div aria-label="Wird geladen" className="panel flex h-full flex-col gap-3 p-3">
      <div className={`aspect-square w-full rounded-2xl ${pulse}`} />
      <div className="space-y-2 px-1">
        <div className={`h-3.5 w-3/4 rounded ${pulse}`} />
        <div className={`h-3 w-1/2 rounded ${pulse}`} />
      </div>
    </div>
  )
}
