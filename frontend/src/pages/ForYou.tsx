import { useMemo, useState } from 'react'
import type { MouseEvent } from 'react'
import { ArrowLeft, ListMusic, ListPlus, Play, Shuffle, Sparkles } from 'lucide-react'

import { MixCard, MixCover } from '@/components/music/MixCard'
import { SaveQueueDialog } from '@/components/player/QueueOptions'
import { TrackDetailDialog } from '@/components/music/TrackDetailDialog'
import { TracksTable } from '@/components/music/TracksTable'
import { Button, buttonVariants } from '@/components/ui/button'
import { Skeleton } from '@/components/ui/skeleton'
import { EmptyState, ErrorState, GridSkeleton, ListSkeleton, LoadingRegion } from '@/components/ui/state-view'
import { useAsync } from '@/hooks/useAsync'
import { usePageTitle } from '@/hooks/useDocumentTitle'
import { useMixPlayback } from '@/hooks/useMixPlayback'
import { usePlayerActions } from '@/hooks/usePlayer'
import { ApiError } from '@/lib/api/client'
import { personalMix, personalMixes } from '@/lib/api/mixes'
import type { PersonalMix } from '@/lib/api/mixes'
import { mixLabel } from '@/lib/mixes'
import { Link, paths } from '@/lib/router'
import { formatDuration, pluralize } from '@/lib/utils/format'
import type { QueueContext } from '@/lib/audio/types'
import type { LibraryTrack } from '@/types/api'

/** How a mix shows in the queue: "Weiter aus: {Mix}". */
function mixContext(mix: { id: string; title: string }): QueueContext {
  return { kind: 'mix', id: mix.id, title: mix.title }
}

const mixSections = [
  ['made_for_you', 'Für dich gemacht'],
  ['discover', 'Entdecken'],
  ['rewind', 'Rückblick'],
  ['more', 'Weitere Mixe'],
] as const

// Server sections take precedence. Older servers only supply a kind.
// Keep future kinds visible even when their section is unknown.
function mixGroup({ group, kind }: PersonalMix) {
  if (group === 'made_for_you' || group === 'discover' || group === 'rewind') return group
  if (['genre', 'on_repeat', 'artist', 'favorites', 'daypart'].includes(kind)) return 'made_for_you'
  if (['rediscover', 'unheard', 'new'].includes(kind)) return 'discover'
  if (['forgotten_favorites', 'decade'].includes(kind)) return 'rewind'
  return 'more'
}

function MixSection({ title, mixes, playing, onPlay }: { title: string; mixes: PersonalMix[]; playing: string | null; onPlay: (event: MouseEvent, mix: PersonalMix) => void }) {
  if (mixes.length === 0) return null
  return (
    <section className="space-y-3" aria-label={title}>
      <h2 className="font-heading text-lg font-semibold text-foreground">{title}</h2>
      <div className="grid grid-cols-2 gap-3 lg:grid-cols-3 xl:grid-cols-4 sm:gap-6">
        {mixes.map((mix) => (
          <MixCard key={mix.id} mix={mix} busy={playing === mix.id} disabled={playing !== null} onPlay={onPlay} />
        ))}
      </div>
    </section>
  )
}

/** "Für dich": the user's daily mixes. */
export function ForYou() {
  const { state, reload } = useAsync((signal) => personalMixes(signal), [])
  const { playing, playError, onPlay } = useMixPlayback()
  const mixes = useMemo(() => (state.status === 'success' ? state.data : []), [state])
  const today = useMemo(() => new Date().toLocaleDateString('de-DE', { weekday: 'long', day: 'numeric', month: 'long' }), [])

  return (
    <div className="space-y-8 pb-28">
      <header className="space-y-1">
        <h1 className="flex items-center gap-3 font-heading text-2xl font-semibold tracking-tight text-foreground sm:text-3xl">
          <Sparkles aria-hidden className="size-7 text-primary" />
          Für dich
        </h1>
        <p className="text-sm text-muted-foreground">
          Täglich neu gemischt aus deiner Mediathek und deinem Hörverlauf · <span className="text-foreground/80">{today}</span>
        </p>
      </header>

      {state.status === 'loading' && (
        <LoadingRegion label="Mixe werden zusammengestellt">
          <GridSkeleton tiles={8} className="grid-cols-2 gap-3 md:grid-cols-2 lg:grid-cols-3 xl:grid-cols-4 sm:gap-6" />
        </LoadingRegion>
      )}

      {state.status === 'error' && <ErrorState error={state.error} onRetry={reload} />}

      {state.status === 'success' && mixes.length === 0 && (
        <EmptyState
          icon={<Sparkles />}
          title="Noch keine Mixe"
          description="Mixe entstehen aus der Musik in deiner Mediathek und aus dem, was du hörst. Jeder Mix braucht mindestens zehn passende Titel – mit mehr Musik und Hörverlauf erscheinen sie hier und wechseln täglich."
          action={
            <Link href={paths.library()} className={buttonVariants({ variant: 'outline', className: 'mt-2' })}>
              Zur Bibliothek
            </Link>
          }
        />
      )}

      {playError && (
        <p role="alert" className="text-sm text-destructive">
          {playError}
        </p>
      )}

      {mixSections.map(([group, title]) => (
        <MixSection
          key={group}
          title={title}
          mixes={mixes
            .filter((mix) => mixGroup(mix) === group)
            .sort((a, b) => Number(b.kind === 'genre') - Number(a.kind === 'genre'))}
          playing={playing}
          onPlay={onPlay}
        />
      ))}
    </div>
  )
}

type SortField = '' | 'title' | 'artist' | 'album' | 'duration' | 'track_number'

function sortValue(track: LibraryTrack, field: SortField): string | number {
  switch (field) {
    case 'title':
      return track.title.toLowerCase()
    case 'artist':
      return (track.artists?.[0] || track.album_artist || '').toLowerCase()
    case 'album':
      return (track.album || '').toLowerCase()
    case 'duration':
      return track.duration_ms || 0
    case 'track_number':
      return track.track_number || 0
    default:
      return 0
  }
}

/** One mix with its tracks. */
export function MixDetail({ id }: { id: string }) {
  const { playAlbum, playShuffled, addToQueue } = usePlayerActions()
  const { state, reload } = useAsync((signal) => personalMix(id, signal), [id])
  usePageTitle(state.status === 'success' ? state.data.title : null)
  const [sort, setSort] = useState<SortField>('')
  const [order, setOrder] = useState<'asc' | 'desc'>('asc')
  const [selectedTrackId, setSelectedTrackId] = useState<string | null>(null)
  const [detailOpen, setDetailOpen] = useState(false)
  const [saveOpen, setSaveOpen] = useState(false)

  const tracks = useMemo(() => {
    const list = state.status === 'success' ? [...state.data.tracks] : []
    if (sort === '') return list
    return list.sort((a, b) => {
      const x = sortValue(a, sort),
        y = sortValue(b, sort)
      if (x === y) return 0
      return (x < y ? -1 : 1) * (order === 'asc' ? 1 : -1)
    })
  }, [state, sort, order])
  const totalMs = useMemo(() => tracks.reduce((sum, t) => sum + (t.duration_ms || 0), 0), [tracks])

  const handleSortChange = (field: string) => {
    if (sort === field) setOrder((o) => (o === 'asc' ? 'desc' : 'asc'))
    else {
      setSort(field as SortField)
      setOrder('asc')
    }
  }

  const back = (
    <Link href={paths.mixes()} className="focus-ring inline-flex items-center gap-1.5 rounded-md text-sm text-muted-foreground hover:text-foreground">
      <ArrowLeft className="size-4" aria-hidden />
      Für dich
    </Link>
  )

  if (state.status === 'loading') {
    return (
      <div className="space-y-6 pb-28">
        {back}
        <LoadingRegion label="Mix wird geladen">
          <div className="panel flex flex-col gap-6 p-4 sm:flex-row sm:items-end sm:p-6">
            <Skeleton className="aspect-square w-40 rounded-xl sm:w-48" />
            <div className="flex-1 space-y-3">
              <Skeleton className="h-4 w-24" />
              <Skeleton className="h-9 w-56" />
              <Skeleton className="h-4 w-72 max-w-full" />
            </div>
          </div>
          <ListSkeleton rows={6} className="mt-6" />
        </LoadingRegion>
      </div>
    )
  }

  if (state.status === 'error') {
    const gone = state.error instanceof ApiError && state.error.status === 404
    return (
      <div className="space-y-6 pb-28">
        {back}
        {gone ? (
          <EmptyState
            icon={<Sparkles />}
            title="Diesen Mix gibt es heute nicht"
            description="Mixe werden täglich neu zusammengestellt. Öffne die Übersicht, um die aktuellen Mixe zu sehen."
            action={
              <Link href={paths.mixes()} className={buttonVariants({ variant: 'outline', className: 'mt-2' })}>
                Zu deinen Mixen
              </Link>
            }
          />
        ) : (
          <ErrorState error={state.error} onRetry={reload} />
        )}
      </div>
    )
  }

  const mix = state.data
  return (
    <div className="space-y-6 pb-28">
      {back}
      <header className="panel flex flex-col gap-6 p-4 sm:flex-row sm:items-end sm:p-6">
        <MixCover mix={mix} showTitle={false} className="w-40 shrink-0 sm:w-48" />
        <div className="min-w-0 flex-1 space-y-2">
          <p className="text-xs font-semibold tracking-wide text-accent-foreground uppercase">{mixLabel(mix)}</p>
          <h1 className="font-heading text-2xl font-semibold tracking-tight text-foreground sm:text-4xl">{mix.title}</h1>
          <p className="max-w-xl text-sm text-muted-foreground">{mix.description}</p>
          <p className="figures text-xs text-muted-foreground">
            {pluralize(tracks.length, 'Titel', 'Titel')} · {formatDuration(totalMs)}
          </p>
          <div className="flex flex-wrap items-center gap-2 pt-2">
            <Button variant="default" disabled={!tracks.length} onClick={() => playAlbum(tracks, 0, mixContext(mix))}>
              <Play className="size-4 fill-current" />
              Abspielen
            </Button>
            <Button disabled={!tracks.length} onClick={() => playShuffled(tracks, mixContext(mix))}>
              <Shuffle className="size-4" />
              Zufällig
            </Button>
            <Button disabled={!tracks.length} onClick={() => addToQueue(tracks)}>
              <ListPlus className="size-4" />
              Zur Warteschlange
            </Button>
            <Button variant="ghost" disabled={!tracks.length} onClick={() => setSaveOpen(true)}>
              <ListMusic className="size-4" aria-hidden />
              Als Playlist speichern
            </Button>
            {sort !== '' && (
              <Button variant="ghost" size="sm" onClick={() => setSort('')}>
                Mix-Reihenfolge
              </Button>
            )}
          </div>
        </div>
      </header>

      {tracks.length === 0 ? (
        <EmptyState icon={<Sparkles />} title="Keine Titel mehr verfügbar" description="Die Titel dieses Mixes sind nicht mehr in der Mediathek." />
      ) : (
        <TracksTable
          tracks={tracks}
          sort={sort}
          order={order}
          onSortChange={handleSortChange}
          onTrackSelect={(t) => {
            setSelectedTrackId(t.id)
            setDetailOpen(true)
          }}
          fullQueue={tracks}
          queueContext={mixContext(mix)}
        />
      )}

      <TrackDetailDialog trackId={selectedTrackId} open={detailOpen} onOpenChange={setDetailOpen} />
      <SaveQueueDialog
        open={saveOpen}
        onOpenChange={setSaveOpen}
        source={{
          title: mix.title,
          trackIds: tracks.map((t) => t.id),
          heading: 'Mix als Playlist speichern',
          orderNote: 'in der angezeigten Reihenfolge',
        }}
      />
    </div>
  )
}
