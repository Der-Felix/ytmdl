import { memo, useCallback, useMemo, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, ArrowUpDown, Heart, Music2Icon, RotateCwIcon } from 'lucide-react'

import { FilterChip, SortSelect } from '@/components/library/FilterControls'
import { defaultOrder } from '@/lib/library-filters'
import type { LibraryFilters, UpdateLibraryUrl } from '@/lib/library-filters'
import { useElementHeight, useMediaQuery, useStuck } from '@/components/library/list-layout'
import { PlayFilteredTracks } from '@/components/library/PlayFilteredTracks'
import { VirtualList } from '@/components/library/VirtualList'
import { AddToPlaylistDialog } from '@/components/music/AddToPlaylistDialog'
import { BulkMetadataDialog } from '@/components/music/BulkMetadataDialog'
import { LyricsBadge } from '@/components/music/LyricsBadge'
import { TrackAlbumLink, TrackArtistLink } from '@/components/music/TrackLinks'
import { TrackMenu } from '@/components/music/TrackMenu'
import { TrackPlaybackButton } from '@/components/music/TrackPlaybackButton'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Panel } from '@/components/ui/panel'
import { EmptyState, ErrorState } from '@/components/ui/state-view'
import { useOptionalAuth } from '@/hooks/useAuth'
import { useOptionalFavorites } from '@/hooks/useFavorites'
import { usePlayerActions, usePlayerState } from '@/hooks/usePlayer'
import { useWindowedList } from '@/hooks/useWindowedList'
import { libraryListIndex, libraryListWindow, trackListParams } from '@/lib/api/library'
import type { TrackListQuery } from '@/lib/api/library'
import type { QueueContext } from '@/lib/audio/types'
import type { ListPosition } from '@/lib/library-positions'
import { notifyError } from '@/lib/notify'
import { playFromList } from '@/lib/play-from-list'
import { isRowGesture, trackArtistText } from '@/lib/track-row'
import { cn } from '@/lib/utils'
import { formatDuration } from '@/lib/utils/format'
import type { RowState, WindowRequest } from '@/lib/windowed-list'
import type { LibraryTrack } from '@/types/api'

/** Row heights: two lines (title, artist) up to lg, one line from there. */
const ROW_PHONE = 56
const ROW_WIDE = 48

/**
 * The columns of a row and of the header, from narrow to wide: selection,
 * number/play, title (with the artist below up to lg), artist, album, format,
 * lyrics, duration, actions. From md to lg the sidebar takes the room of the
 * lyrics column.
 */
const ROW_GRID = cn(
  'grid items-center gap-x-2 px-2',
  'grid-cols-[2rem_2.25rem_minmax(0,1fr)_2.75rem]',
  'sm:grid-cols-[2rem_2.25rem_minmax(0,1fr)_5.5rem_3.5rem_4.75rem]',
  'md:grid-cols-[2rem_2.25rem_minmax(0,1fr)_3.5rem_4.75rem]',
  'lg:grid-cols-[2rem_2.25rem_minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1fr)_5.5rem_3.5rem_4.25rem]',
  'xl:grid-cols-[2rem_2.25rem_minmax(0,1.4fr)_minmax(0,1fr)_minmax(0,1fr)_6.5rem_5.5rem_3.5rem_4.25rem]',
)

interface LibraryTracksListProps {
  filters: LibraryFilters
  updateUrl: UpdateLibraryUrl
  listKey: string
  opening: ListPosition | null
  refreshToken: number
  /** The title deleted last: it leaves the selection. */
  deletedTrackId: string | null
  /** Opens the track's details (?track=). */
  onTrackSelect: (track: LibraryTrack) => void
  /** Bulk edits changed tracks. */
  onMetadataUpdated: () => void
}

/** The library's title list: filters, sorting, and every title in one long list. */
export function LibraryTracksList({
  filters,
  updateUrl,
  listKey,
  opening,
  refreshToken,
  deletedTrackId,
  onTrackSelect,
  onMetadataUpdated,
}: LibraryTracksListProps) {
  const { q, genre, genreMissing, favorite, year, lyrics, artistId, releaseId } = filters
  const sort = filters.sort || (q ? 'relevance' : 'recent')
  const order = filters.order || defaultOrder(sort)
  const hasFilters = Boolean(q || favorite || year !== undefined || lyrics || artistId || releaseId)

  const query = useMemo<TrackListQuery>(
    () => ({
      genre,
      genreMissing,
      q,
      artistId,
      releaseId,
      lyricsState: lyrics,
      year,
      favorite,
      sort,
      order,
    }),
    [genre, genreMissing, q, artistId, releaseId, lyrics, year, favorite, sort, order],
  )
  const params = useMemo(() => trackListParams(query), [query])
  const source = useMemo(
    () => ({
      loadIndex: (signal: AbortSignal) => libraryListIndex('tracks', params, signal),
      loadWindow: (request: WindowRequest) =>
        libraryListWindow<LibraryTrack>('tracks', params, {
          after: request.after,
          offset: request.offset,
          limit: request.limit,
          signal: request.signal,
        }),
    }),
    [params],
  )
  const { list, snapshot } = useWindowedList<LibraryTrack>(listKey, source, { initialRow: opening?.item })
  const total = snapshot.index?.total ?? snapshot.count

  const context = useMemo<QueueContext>(
    () => (q ? { kind: 'search', title: `Suche „${q}“` } : { kind: 'library', title: 'Bibliothek' }),
    [q],
  )

  /* ------------------------------------------------------------ playing */

  const { currentTrack, status } = usePlayerState()
  const { playTrack, togglePlayPause, appendToContext, isCurrentContext, addToQueue } = usePlayerActions()
  const play = useCallback(
    (index: number) => {
      if (!list) return
      const track = list.row(index)
      if (!track) return
      if (currentTrack?.id === track.id) {
        if (status !== 'playing' && status !== 'buffering') togglePlayPause()
        return
      }
      void playFromList(index, context, {
        list,
        total,
        loadWindow: source.loadWindow,
        playTrack,
        appendToContext,
        isCurrentContext,
        onError: (error) => notifyError('Weitere Titel konnten nicht geladen werden', error),
      })
    },
    [list, currentTrack, status, togglePlayPause, context, total, source, playTrack, appendToContext, isCurrentContext],
  )
  const toggleRow = useCallback(
    (index: number) => {
      const track = list?.row(index)
      if (track && currentTrack?.id === track.id) togglePlayPause()
      else play(index)
    },
    [list, currentTrack, togglePlayPause, play],
  )

  /* ---------------------------------------------------------- selection */

  // Selected titles by id, with the title itself: a row that scrolled away
  // (or whose block was dropped) stays selected and usable.
  const [selection, setSelection] = useState<Map<string, LibraryTrack>>(() => new Map())
  // Another filter is another list: the selection starts empty.
  const [selectionFor, setSelectionFor] = useState(listKey)
  if (selectionFor !== listKey) {
    setSelectionFor(listKey)
    setSelection(new Map())
  } else if (deletedTrackId !== null && selection.has(deletedTrackId)) {
    const next = new Map(selection)
    next.delete(deletedTrackId)
    setSelection(next)
  }
  const toggleSelected = useCallback((track: LibraryTrack) => {
    setSelection((previous) => {
      const next = new Map(previous)
      if (next.has(track.id)) next.delete(track.id)
      else next.set(track.id, track)
      return next
    })
  }, [])
  const selected = useMemo(() => [...selection.values()], [selection])
  const [bulkPlaylist, setBulkPlaylist] = useState(false)
  const [bulkMetadata, setBulkMetadata] = useState(false)
  const auth = useOptionalAuth()

  const [visible, setVisible] = useState<[number, number]>([0, 0])
  const onVisibleChange = useCallback((first: number, last: number) => setVisible([first, last]), [])
  // Read on every render: rows arrive without the range changing.
  const visibleTracks: LibraryTrack[] = []
  for (let i = visible[0]; list && i < visible[1]; i++) {
    const t = list.row(i)
    if (t) visibleTracks.push(t)
  }
  const allVisibleSelected = visibleTracks.length > 0 && visibleTracks.every((t) => selection.has(t.id))

  /* --------------------------------------------------------------- sizes */

  const wide = useMediaQuery('(min-width: 64rem)')
  const toolbarRef = useRef<HTMLDivElement>(null)
  const headerRef = useRef<HTMLDivElement>(null)
  const toolbarMarker = useRef<HTMLDivElement>(null)
  const pageHeader = useRef<HTMLDivElement>(null)
  const pageHeaderHeight = useElementHeight(pageHeader)
  const toolbarStuck = useStuck(toolbarMarker, pageHeaderHeight, total > 0)
  const toolbarHeight = useElementHeight(toolbarRef, total > 0)
  const headerHeight = useElementHeight(headerRef, total > 0)

  const sortBy = (field: string) => {
    const newOrder = sort === field && order === 'asc' ? 'desc' : 'asc'
    updateUrl({ sort: field, order: newOrder })
  }
  const resetFilters = () =>
    updateUrl({
      q: undefined,
      genre: undefined,
      genre_missing: undefined,
      favorite: undefined,
      year: undefined,
      lyrics: undefined,
      artist: undefined,
      release: undefined,
    })

  const favorites = useOptionalFavorites()

  return (
    <div className="space-y-6">
      <div ref={pageHeader} aria-hidden className="pointer-events-none invisible absolute h-(--app-header-height) w-0" />
      {/* Tracks Filter Bar */}
      <div className="flex flex-wrap items-center justify-between group-data-[filters-open=false]/library:max-lg:hidden gap-3 text-xs">
        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            variant={favorite ? 'secondary' : 'ghost'}
            size="sm"
            className={cn(
              'h-7 text-xs gap-1.5 transition-colors',
              favorite && 'text-red-400 border border-red-500/30 bg-red-500/10 hover:bg-red-500/20',
            )}
            onClick={() => updateUrl({ favorite: favorite ? undefined : true })}
            title="Nur favorisierte Titel anzeigen"
          >
            <Heart className={cn('size-3.5', favorite ? 'fill-red-500 text-red-500' : 'text-muted-foreground')} />
            <span>Nur Favoriten</span>
          </Button>

          <span className="text-muted-foreground/80 mx-1">·</span>

          <span className="text-muted-foreground/80 mr-1">Lyrics:</span>
          {[
            ['', 'Alle'],
            ['available_synced', 'Synced'],
            ['available_plain', 'Plain'],
            ['instrumental', 'Instrumental'],
            ['not_found', 'Nicht gefunden'],
          ].map(([value, label]) => (
            <Button
              key={value}
              variant={lyrics === value ? 'secondary' : 'ghost'}
              size="sm"
              className="h-7 text-xs"
              onClick={() => updateUrl({ lyrics: value || undefined })}
            >
              {label}
            </Button>
          ))}
        </div>

        <SortSelect value={sort} onChange={(value) => updateUrl({ sort: value, order: undefined })}>
          {q && <option value="relevance">Relevanz</option>}
          <option value="recent">Zuletzt hinzugefügt</option>
          <option value="title">Titel</option>
          <option value="artist">Künstler</option>
          <option value="album">Album</option>
          <option value="year">Erscheinungsjahr</option>
          <option value="duration">Dauer</option>
        </SortSelect>
      </div>

      {hasFilters && (
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className="text-muted-foreground/80 font-medium">Aktive Filter:</span>
          {q && (
            <FilterChip removeLabel="Suchbegriff entfernen" onRemove={() => updateUrl({ q: undefined })}>
              <span>Suche: „{q}“</span>
            </FilterChip>
          )}
          {favorite && (
            <FilterChip
              removeLabel="Favoriten-Filter entfernen"
              onRemove={() => updateUrl({ favorite: undefined })}
              className="bg-red-950/40 text-red-300 border border-red-800/50"
            >
              <Heart className="size-3 fill-red-500 text-red-500" />
              <span>Nur Favoriten</span>
            </FilterChip>
          )}
          {year !== undefined && (
            <FilterChip removeLabel="Jahr-Filter entfernen" onRemove={() => updateUrl({ year: undefined })}>
              <span>Jahr: {year}</span>
            </FilterChip>
          )}
          {lyrics && (
            <FilterChip removeLabel="Lyrics-Filter entfernen" onRemove={() => updateUrl({ lyrics: undefined })}>
              <span>Lyrics: {lyrics}</span>
            </FilterChip>
          )}
          {artistId && (
            <FilterChip removeLabel="Künstler-Filter entfernen" onRemove={() => updateUrl({ artist: undefined })}>
              <span>Künstler gewählt</span>
            </FilterChip>
          )}
          {releaseId && (
            <FilterChip removeLabel="Release-Filter entfernen" onRemove={() => updateUrl({ release: undefined })}>
              <span>Release gewählt</span>
            </FilterChip>
          )}
          <Button
            variant="ghost"
            size="sm"
            className="h-6 text-xs text-muted-foreground hover:text-accent-foreground px-1.5"
            onClick={resetFilters}
          >
            Filter zurücksetzen
          </Button>
        </div>
      )}

      {snapshot.indexError && total === 0 ? (
        <Panel>
          <ErrorState error={snapshot.indexError} onRetry={() => list?.retry()} />
        </Panel>
      ) : !snapshot.loading && total === 0 ? (
        <Panel>
          <EmptyState
            icon={<Music2Icon />}
            title={hasFilters ? 'Keine Treffer für deine Suche' : 'Keine Titel in der Bibliothek'}
            description={
              hasFilters
                ? q
                  ? `Keine Titel für „${q}“ mit den ausgewählten Filtern gefunden.`
                  : 'Keine Titel mit den ausgewählten Filtern gefunden.'
                : genre || genreMissing
                  ? 'Kein Künstler entspricht dem ausgewählten Genre.'
                  : 'Lade Musik über Discover herunter.'
            }
            action={
              hasFilters ? (
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    resetFilters()
                    updateUrl({ sort: undefined, order: undefined })
                  }}
                >
                  Filter zurücksetzen
                </Button>
              ) : undefined
            }
          />
        </Panel>
      ) : (
        <div>
          {/* The toolbar stays at the top while the list scrolls: playing,
              the number of hits and what to do with the selection. One line
              of fixed height, so choosing titles never moves the list. */}
          <div ref={toolbarMarker} aria-hidden className="h-px -mb-px" />
          <div
            ref={toolbarRef}
            className={cn(
              // As wide as the page, so that nothing shows beside it once it
              // covers the rows; before that it has no surface of its own.
              'sticky top-(--app-header-height) z-20 -mx-4 flex h-14 items-center gap-2 overflow-x-auto px-4 [scrollbar-width:none] sm:-mx-6 sm:px-6 lg:-mx-8 lg:px-8',
              toolbarStuck && 'bg-background',
            )}
          >
            {selected.length > 0 ? (
              <div role="region" aria-label="Ausgewählte Titel" className="flex shrink-0 items-center gap-2 text-sm">
                <span className="figures shrink-0">{selected.length} ausgewählt</span>
                <Button size="sm" onClick={() => addToQueue(selected)}>
                  Zur Queue
                </Button>
                <Button
                  size="sm"
                  variant="outline"
                  disabled={selected.length > 100}
                  title={selected.length > 100 ? 'Für Playlist und Metadaten maximal 100 Titel auswählen.' : undefined}
                  onClick={() => setBulkPlaylist(true)}
                >
                  Zur Playlist
                </Button>
                {auth?.isAdmin && (
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={selected.length > 100}
                    title={selected.length > 100 ? 'Für Playlist und Metadaten maximal 100 Titel auswählen.' : undefined}
                    onClick={() => setBulkMetadata(true)}
                  >
                    Metadaten bearbeiten
                  </Button>
                )}
                <Button size="sm" variant="ghost" onClick={() => setSelection(new Map())}>
                  Auswahl aufheben
                </Button>
                {selected.length > 100 && (
                  <span className="shrink-0 text-xs text-muted-foreground">
                    Für Playlist und Metadaten maximal 100 Titel auswählen.
                  </span>
                )}
              </div>
            ) : (
              <PlayFilteredTracks className="shrink-0 flex-nowrap" total={total} context={context} query={query} />
            )}
          </div>

          <div className="rounded-xl border border-border bg-card/40">
            <VirtualList<LibraryTrack>
              list={list}
              snapshot={snapshot}
              listKey={listKey}
              opening={opening}
              columns={1}
              rowHeight={wide ? ROW_WIDE : ROW_PHONE}
              label={q ? `Titel für „${q}“` : 'Titel der Bibliothek'}
              noun={['Titel', 'Titel']}
              stickyHeight={toolbarHeight + headerHeight}
              refreshToken={refreshToken}
              isSelected={(track) => selection.has(track.id)}
              onVisibleChange={onVisibleChange}
              rowClassName={cn(
                ROW_GRID,
                'border-b border-border/40 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring',
              )}
              header={
                <div
                  ref={headerRef}
                  role="row"
                  aria-rowindex={1}
                  className={cn(
                    ROW_GRID,
                    'sticky top-[calc(var(--app-header-height)+3.5rem)] z-10 hidden h-10 rounded-t-xl border-b border-border/80 bg-card text-xs font-semibold tracking-wider text-muted-foreground uppercase lg:grid',
                  )}
                >
                  <div role="columnheader" className="flex justify-center">
                    <input
                      type="checkbox"
                      aria-label="Alle sichtbaren Titel auswählen"
                      checked={allVisibleSelected}
                      onChange={(e) =>
                        setSelection((previous) => {
                          const next = new Map(previous)
                          for (const t of visibleTracks) {
                            if (e.target.checked) next.set(t.id, t)
                            else next.delete(t.id)
                          }
                          return next
                        })
                      }
                    />
                  </div>
                  <SortHeader label="#" field="track_number" sort={sort} order={order} onSort={sortBy} center />
                  <SortHeader label="Titel" field="title" sort={sort} order={order} onSort={sortBy} />
                  <SortHeader label="Künstler" field="artist" sort={sort} order={order} onSort={sortBy} />
                  <SortHeader label="Album" field="album" sort={sort} order={order} onSort={sortBy} />
                  <div role="columnheader" className="hidden text-center xl:block">
                    Format
                  </div>
                  <div role="columnheader" className="text-center">
                    Lyrics
                  </div>
                  <SortHeader label="Dauer" field="duration" sort={sort} order={order} onSort={sortBy} end />
                  <div role="columnheader">
                    <span className="sr-only">Aktionen</span>
                  </div>
                </div>
              }
              renderItem={(track, index) => (
                <TrackRow
                  track={track}
                  index={index}
                  isCurrent={currentTrack?.id === track.id}
                  isPlaying={currentTrack?.id === track.id && status === 'playing'}
                  selected={selection.has(track.id)}
                  favorite={favorites?.isFavorite(track.id) ?? null}
                  onToggleFavorite={favorites ? favorites.toggleFavorite : null}
                  onToggleSelected={toggleSelected}
                  onPlay={play}
                  onToggle={toggleRow}
                  onDetails={onTrackSelect}
                />
              )}
              renderPlaceholder={(index, state, retry) => <TrackPlaceholder index={index} state={state} retry={retry} />}
              onActivate={(_track, index) => play(index)}
            />
          </div>
        </div>
      )}

      <AddToPlaylistDialog track={null} tracks={selected} open={bulkPlaylist} onOpenChange={setBulkPlaylist} />
      <BulkMetadataDialog
        ids={selected.map((t) => t.id)}
        open={bulkMetadata}
        onOpenChange={setBulkMetadata}
        onSaved={(patch) => {
          setSelection((previous) => {
            const next = new Map<string, LibraryTrack>()
            for (const [id, track] of previous) next.set(id, { ...track, ...patch } as LibraryTrack)
            return next
          })
          onMetadataUpdated()
        }}
      />
    </div>
  )
}

function SortHeader({
  label,
  field,
  sort,
  order,
  onSort,
  center,
  end,
}: {
  label: string
  field: string
  sort: string
  order: string
  onSort: (field: string) => void
  center?: boolean
  end?: boolean
}) {
  const isCurrent = sort === field
  return (
    <div
      role="columnheader"
      aria-sort={isCurrent ? (order === 'asc' ? 'ascending' : 'descending') : undefined}
      className={cn('min-w-0', center && 'flex justify-center', end && 'flex justify-end')}
    >
      <button
        type="button"
        onClick={() => onSort(field)}
        className="focus-ring inline-flex items-center gap-1 rounded-sm font-semibold text-xs text-muted-foreground hover:text-foreground transition-colors uppercase tracking-wider select-none"
      >
        <span>{label}</span>
        {isCurrent ? (
          order === 'asc' ? (
            <ArrowUp className="size-3 text-accent-foreground" />
          ) : (
            <ArrowDown className="size-3 text-accent-foreground" />
          )
        ) : (
          <ArrowUpDown className="size-3 opacity-30" />
        )}
      </button>
    </div>
  )
}

interface TrackRowProps {
  track: LibraryTrack
  index: number
  isCurrent: boolean
  isPlaying: boolean
  selected: boolean
  /** null without a favourites context. */
  favorite: boolean | null
  onToggleFavorite: ((id: string) => Promise<unknown> | void) | null
  onToggleSelected: (track: LibraryTrack) => void
  /** Plays the list from this row on (or resumes it). */
  onPlay: (index: number) => void
  /** The number button: plays, or pauses the current title. */
  onToggle: (index: number) => void
  onDetails: (track: LibraryTrack) => void
}

/**
 * One title as a row: the number button plays or pauses, a click on the title
 * or a double-click on the row plays the list from here, artist and album are
 * links, the rest is in the track menu; the heart stays the one quick action.
 */
const TrackRow = memo(function TrackRow({
  track,
  index,
  isCurrent,
  isPlaying,
  selected,
  favorite,
  onToggleFavorite,
  onToggleSelected,
  onPlay,
  onToggle,
  onDetails,
}: TrackRowProps) {
  const artistName = trackArtistText(track)
  return (
    <div
      className="contents"
      onDoubleClick={(e) => {
        if (isRowGesture(e)) onPlay(index)
      }}
    >
      <div role="gridcell" className="flex justify-center">
        <label className="flex size-8 cursor-pointer items-center justify-center">
          <input
            type="checkbox"
            aria-label={`${track.title} auswählen`}
            checked={selected}
            onChange={() => onToggleSelected(track)}
          />
        </label>
      </div>
      <div role="gridcell" className="figures text-center text-xs">
        <TrackPlaybackButton
          number={track.track_number || '–'}
          title={track.title}
          isCurrent={isCurrent}
          isPlaying={isPlaying}
          onClick={(e) => {
            e.stopPropagation()
            onToggle(index)
          }}
        />
      </div>
      <div role="gridcell" className="min-w-0">
        <button
          type="button"
          onClick={() => onPlay(index)}
          title={track.title}
          className={cn(
            'focus-ring block max-w-full cursor-pointer truncate rounded-sm text-left text-sm font-medium',
            isCurrent ? 'text-primary font-semibold' : 'text-foreground',
          )}
        >
          {track.title}
        </button>
        <div className="truncate text-xs text-muted-foreground lg:hidden" title={artistName}>
          <TrackArtistLink track={track}>{artistName}</TrackArtistLink>
        </div>
      </div>
      <div role="gridcell" className="hidden min-w-0 text-sm text-muted-foreground lg:block">
        <div className="truncate" title={artistName}>
          <TrackArtistLink track={track}>{artistName}</TrackArtistLink>
        </div>
      </div>
      <div role="gridcell" className="hidden min-w-0 text-sm text-muted-foreground lg:block">
        <div className="truncate" title={track.album || undefined}>
          {track.album ? <TrackAlbumLink track={track} /> : '–'}
        </div>
      </div>
      <div role="gridcell" className="hidden text-center xl:block">
        {track.codec ? (
          <Badge variant="outline" className="font-mono text-[11px] uppercase py-0 px-1.5 h-5">
            {track.codec} {track.bitrate_kbps ? `${Math.round(track.bitrate_kbps)}k` : ''}
          </Badge>
        ) : (
          <span className="text-muted-foreground/60 text-xs">–</span>
        )}
      </div>
      <div role="gridcell" className="hidden justify-center sm:flex md:hidden lg:flex">
        <LyricsBadge state={track.lyrics_state} />
      </div>
      <div role="gridcell" className="figures hidden text-right text-xs text-muted-foreground sm:block">
        {formatDuration(track.duration_ms)}
      </div>
      <div role="gridcell" className="flex items-center justify-end gap-0.5">
        {favorite !== null && onToggleFavorite && (
          <Button
            variant="ghost"
            size="icon-sm"
            className={cn(
              'hidden transition-colors sm:inline-flex',
              favorite ? 'text-rose-500 hover:text-rose-400' : 'text-muted-foreground hover:text-rose-400',
            )}
            onClick={(e) => {
              e.stopPropagation()
              void onToggleFavorite(track.id)
            }}
            aria-label={`${track.title}: ${favorite ? 'Aus Favoriten entfernen' : 'Zu Favoriten hinzufügen'}`}
            title={favorite ? 'Aus Favoriten entfernen' : 'Zu Favoriten hinzufügen'}
          >
            <Heart className={cn('size-3.5', favorite && 'fill-rose-500 text-rose-500')} />
          </Button>
        )}
        <TrackMenu track={track} size="compact" onShowDetails={() => onDetails(track)} />
      </div>
    </div>
  )
})

/** A row whose title has not arrived: the same height, so nothing moves when it does. */
function TrackPlaceholder({ index, state, retry }: { index: number; state: RowState; retry: () => void }) {
  if (state === 'error') {
    return (
      <div role="gridcell" className="col-span-full flex min-w-0 items-center gap-3 text-xs text-muted-foreground">
        <span className="truncate">Titel konnten nicht geladen werden.</span>
        <Button size="sm" variant="ghost" className="h-7 gap-1.5 text-xs" onClick={retry}>
          <RotateCwIcon className="size-3.5" aria-hidden />
          Erneut versuchen
        </Button>
      </div>
    )
  }
  // Widths vary a little from row to row, so a column of placeholders does
  // not read as a striped table.
  const w = 40 + ((index * 37) % 35)
  return (
    <div role="gridcell" aria-label="Wird geladen" className="col-span-full flex min-w-0 items-center gap-3 pl-[4.75rem]">
      <div className="h-3 animate-pulse rounded bg-muted motion-reduce:animate-none" style={{ width: `${w}%` }} />
    </div>
  )
}
