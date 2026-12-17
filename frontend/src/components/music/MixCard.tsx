import type { MouseEvent } from 'react'
import { Loader2, Play, Sparkles } from 'lucide-react'

import { Cover } from '@/components/music/Cover'
import { Button } from '@/components/ui/button'
import type { PersonalMix } from '@/lib/api/mixes'
import { libraryArtwork, libraryCover } from '@/lib/artwork'
import { mixLabel } from '@/lib/mixes'
import { Link, paths } from '@/lib/router'
import { cn } from '@/lib/utils'
import { pluralize } from '@/lib/utils/format'

/**
 * A mix cover: a collage of up to four covers under a scrim in the two brand
 * colours, with the title set on it. The scrim keeps the title readable on
 * any artwork; it is the page's one decorative element.
 */
export function MixCover({ mix, showTitle = true, className }: { mix: PersonalMix; showTitle?: boolean; className?: string }) {
  const releases = mix.cover_release_ids ?? []
  const covers = releases.length > 0
    ? releases.map((id, index) => libraryCover('releases', id, 384, mix.cover_hashes?.[index]))
    : (mix.cover_track_ids ?? []).map((id) => libraryArtwork('tracks', id))
  const tiles = covers.length > 1 ? Array.from({ length: 4 }, (_, i) => covers[i % covers.length]!) : covers
  return (
    <div className={cn('@container/cover relative isolate aspect-square overflow-hidden rounded-xl border border-border bg-muted', className)}>
      {tiles.length > 0 ? (
        <div className={cn('grid size-full', tiles.length > 1 && 'grid-cols-2 grid-rows-2')} aria-hidden>
          {tiles.map((src, index) => (
            <Cover key={index} src={src} alt="" className="size-full aspect-auto rounded-none border-0" />
          ))}
        </div>
      ) : (
        <div className={cn('flex w-full items-center justify-center text-muted-foreground', showTitle ? 'h-3/5' : 'h-full')} aria-hidden>
          <Sparkles className="size-12" strokeWidth={1.5} />
        </div>
      )}
      {showTitle && (
        <>
          <div className="mix-scrim pointer-events-none absolute inset-0" aria-hidden />
          <div className="absolute inset-x-0 bottom-0 space-y-0.5 p-2 @[10rem]/cover:p-3 @[13rem]/cover:p-4">
            <p className="truncate text-[10px] @[10rem]/cover:text-xs font-semibold tracking-wide text-accent-foreground uppercase">{mixLabel(mix)}</p>
            <h3 className="font-heading line-clamp-3 text-sm leading-tight font-semibold text-foreground [overflow-wrap:anywhere] @[9rem]/cover:text-base @[12rem]/cover:text-xl">{mix.title}</h3>
          </div>
        </>
      )}
    </div>
  )
}

/** One mix: its cover links to the mix, the button plays it right away. */
export function MixCard({ mix, busy, disabled, onPlay }: { mix: PersonalMix; busy: boolean; disabled: boolean; onPlay: (event: MouseEvent, mix: PersonalMix) => void }) {
  return (
    <article className="@container/mix panel panel-interactive relative flex min-w-0 flex-col p-2 sm:p-3">
      <Link href={paths.mix(mix.id)} className="focus-ring block rounded-xl after:absolute after:inset-0 after:rounded-2xl after:content-['']">
        <MixCover mix={mix} />
      </Link>
      <p className="mt-3 line-clamp-2 px-1 text-xs text-muted-foreground sm:text-sm">{mix.description}</p>
      <div className="mt-auto flex items-center justify-between gap-2 px-1 pt-3">
        <span className="figures text-xs text-muted-foreground">{pluralize(mix.track_count, 'Titel', 'Titel')}</span>
        <Button
          variant="secondary"
          size="sm"
          // Use the card width, since a sidebar or another column can narrow it.
          className="relative z-10 gap-2 @max-[12rem]/mix:w-10 @max-[12rem]/mix:px-0"
          disabled={disabled}
          aria-label={`${mix.title} abspielen`}
          onClick={(event) => onPlay(event, mix)}
        >
          {busy ? <Loader2 className="size-4 animate-spin" /> : <Play className="size-4 fill-current" />}
          <span className="@max-[12rem]/mix:sr-only">Abspielen</span>
        </Button>
      </div>
    </article>
  )
}
