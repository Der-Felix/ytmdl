import { useId, useState } from 'react'
import { ArrowDown, ArrowUp, ArrowUpDown, Heart } from 'lucide-react'

import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { useOptionalFavorites } from '@/hooks/useFavorites'
import { usePlayerActions, usePlayerState } from '@/hooks/usePlayer'
import { formatDuration, joinArtists } from '@/lib/utils/format'
import type { LibraryTrack } from '@/types/api'
import type { QueueContext } from '@/lib/audio/types'
import { AddToPlaylistDialog } from './AddToPlaylistDialog'
import { useOptionalAuth } from '@/hooks/useAuth'
import type { MetadataPatch } from '@/lib/api/libraryTools'
import { BulkMetadataDialog } from './BulkMetadataDialog'
import { LyricsBadge } from './LyricsBadge'
import { TrackPlaybackButton } from './TrackPlaybackButton'
import { TrackAlbumLink, TrackArtistLink } from './TrackLinks'
import { isRowGesture } from '@/lib/track-row'
import { TrackMenu } from './TrackMenu'

/*
 * Rows: the number button plays or pauses, a click on the title plays (or
 * resumes) the title with the list as context, and so does a double-click
 * anywhere else in the row. Artist and album are links. Everything else sits
 * in the track menu ("more" button or right-click); the heart stays as the
 * one quick action.
 */

interface TracksTableProps {
  tracks: LibraryTrack[]
  sort: string
  order: string
  onSortChange: (sort: string) => void
  /** Opens the track's details ("Details anzeigen" in the track menu). */
  onTrackSelect: (track: LibraryTrack) => void
  onLyricsSelect?: (track: LibraryTrack) => void
  fullQueue?: LibraryTrack[]
  /** What the list is, shown in the queue as "Weiter aus: …". */
  queueContext?: QueueContext | null
  showAlbum?: boolean
  showArtist?: boolean
  showDiscNumber?: boolean
  onMetadataUpdated?: () => void
  className?: string
}

export function TracksTable({
  tracks: sourceTracks,
  sort,
  order,
  onSortChange,
  onTrackSelect,
  onLyricsSelect,
  fullQueue,
  queueContext,
  showAlbum = true,
  showArtist = true,
  showDiscNumber = false,
  className = '',
  onMetadataUpdated,
}: TracksTableProps) {
  const tableId = useId()
  const { currentTrack, status } = usePlayerState()
  const { playTrack, togglePlayPause, addToQueue } = usePlayerActions()
  const auth = useOptionalAuth()
  const [metadata, setMetadata] = useState<Record<string, MetadataPatch>>({})
  const tracks = sourceTracks.map((track) => ({ ...track, ...metadata[track.id] }))
  const [selection, setSelection] = useState<Set<string>>(new Set())
  const [bulkPlaylist, setBulkPlaylist] = useState(false),
    [bulkMetadata, setBulkMetadata] = useState(false)
  const selected = tracks.filter((t) => selection.has(t.id))
  const toggle = (id: string) =>
    setSelection((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  const favorites = useOptionalFavorites()

  const renderSortHeader = (label: string, field: string) => {
    const isCurrent = sort === field
    return (
      <button
        type="button"
        onClick={() => onSortChange(field)}
        className="inline-flex items-center gap-1 font-semibold text-xs text-muted-foreground hover:text-foreground transition-colors uppercase tracking-wider select-none"
      >
        <span>{label}</span>
        {isCurrent ? (
          order === 'asc' ? (
            <ArrowUp className="size-3 text-accent-foreground" />
          ) : (
            <ArrowDown className="size-3 text-accent-foreground" />
          )
        ) : (
          <ArrowUpDown className="size-3 opacity-30 group-hover:opacity-100" />
        )}
      </button>
    )
  }

  return (
    <div className="space-y-3">
      {selected.length > 0 && (
        <div
          className="flex flex-wrap items-center gap-2 rounded-lg border border-border bg-background p-3 text-sm"
          role="region"
          aria-label="Ausgewählte Titel"
        >
          <span>{selected.length} ausgewählt</span>
          {selected.length > 100 && <span className="text-xs text-muted-foreground">Für Playlist und Metadaten maximal 100 Titel auswählen.</span>}
          <Button size="sm" onClick={() => addToQueue(selected)}>
            Zur Warteschlange
          </Button>
          <Button size="sm" variant="outline" disabled={selected.length > 100} onClick={() => setBulkPlaylist(true)}>
            Zur Playlist
          </Button>
          {auth?.isAdmin && (
            <Button size="sm" variant="outline" disabled={selected.length > 100} onClick={() => setBulkMetadata(true)}>
              Metadaten bearbeiten
            </Button>
          )}
          <Button size="sm" variant="ghost" onClick={() => setSelection(new Set())}>
            Auswahl aufheben
          </Button>
        </div>
      )}
      {/* relative: absolutely positioned children (the sr-only column
          names) would otherwise escape the scroll box and widen the page. */}
      <div
        className={`@container/tracks relative w-full overflow-x-auto rounded-xl border border-border bg-card/40 ${className}`}
      >
      <table role="table" className="track-table w-full text-left text-sm border-collapse">
        <thead role="rowgroup">
          {/* One header style for sortable and plain columns alike. */}
          <tr role="row" className="border-b border-border/80 bg-card/40 text-xs font-semibold tracking-wider text-muted-foreground uppercase [&>th]:font-semibold">

            <th role="columnheader" id={`${tableId}-select`} aria-label="Auswahl" scope="col" className="track-select p-3 w-10">
              <input type="checkbox" aria-label="Alle angezeigten Titel auswählen"
                checked={tracks.length > 0 && selected.length === tracks.length}
                onChange={(e) => setSelection(e.target.checked ? new Set(tracks.map((t) => t.id)) : new Set())} />
            </th>
            <th role="columnheader" id={`${tableId}-play`} aria-label="Titelnummer und Wiedergabe" scope="col" className="track-compact-heading track-play py-3 px-3 w-12 text-center">
              {renderSortHeader('#', 'track_number')}
            </th>
            {showDiscNumber && (
              <th role="columnheader" id={`${tableId}-disc`} scope="col" className="track-extra py-3 px-2 w-12 text-center">Disc</th>
            )}
            <th role="columnheader" id={`${tableId}-name`} aria-label="Titel" scope="col" className="track-name py-3 px-3">
              <span className="hidden @[44rem]/tracks:inline">{renderSortHeader('Titel', 'title')}</span>
              <div className="flex min-w-0 items-center @[44rem]/tracks:hidden">
                <select
                  aria-label="Titel sortieren nach"
                  className="focus-ring h-10 min-w-0 truncate rounded-md bg-transparent text-xs"
                  value={sort || ''}
                  onChange={(event) => onSortChange(event.target.value)}
                >
                  <option value="" disabled>Sortieren</option>
                  <option value="title">Titel</option>
                  {showArtist && <option value="artist">Künstler</option>}
                  {showAlbum && <option value="album">Album</option>}
                  <option value="duration">Dauer</option>
                  <option value="track_number">Nummer</option>
                </select>
                {sort && (
                  <button
                    type="button"
                    className="focus-ring grid size-10 shrink-0 place-items-center rounded-lg text-accent-foreground"
                    aria-label={order === 'asc' ? 'Absteigend sortieren' : 'Aufsteigend sortieren'}
                    onClick={() => onSortChange(sort)}
                  >
                    {order === 'asc' ? <ArrowUp className="size-4" /> : <ArrowDown className="size-4" />}
                  </button>
                )}
              </div>
            </th>
            {showArtist && (
              <th role="columnheader" id={`${tableId}-artist`} aria-label="Künstler" scope="col" className="track-compact-heading w-[18%] py-3 px-3">
                {renderSortHeader('Künstler', 'artist')}
              </th>
            )}
            {showAlbum && (
              <th role="columnheader" id={`${tableId}-album`} aria-label="Album" scope="col" className={`w-[20%] py-3 px-3 hidden @[51rem]/tracks:table-cell ${showArtist ? '' : 'track-compact-heading'}`}>
                {renderSortHeader('Album', 'album')}
              </th>
            )}
            {/* Give names priority over the format in narrower tables. */}
            <th role="columnheader" id={`${tableId}-format`} scope="col" className="py-3 px-3 w-28 text-center hidden @[60rem]/tracks:table-cell">Format</th>
            <th role="columnheader" id={`${tableId}-lyrics`} scope="col" className="track-extra py-3 px-3 w-24 text-center">Songtext</th>
            <th role="columnheader" id={`${tableId}-duration`} aria-label="Dauer" scope="col" className="track-compact-heading py-3 px-3 w-20 text-right">
              {renderSortHeader('Dauer', 'duration')}
            </th>
            <th role="columnheader" id={`${tableId}-actions`} scope="col" className="track-compact-heading track-actions py-3 px-2 w-24 text-right"><span className="sr-only">Aktionen</span></th>
          </tr>
        </thead>
        <tbody role="rowgroup" className="divide-y divide-neutral-800/40">
          {tracks.map((track, trackIdx) => {
            const isCurrent = currentTrack?.id === track.id
            const isPlaying = isCurrent && status === 'playing'
            const artistName = track.artists?.length > 0 ? joinArtists(track.artists) : track.album_artist || ''

            const startTrack = () => {
              const targetQueue = fullQueue ?? tracks
              const queueIdx = fullQueue
                ? fullQueue.findIndex((t) => t.id === track.id)
                : trackIdx
              playTrack(track, targetQueue, queueIdx >= 0 ? queueIdx : trackIdx, queueContext)
            }
            // The number button toggles; the title and a double-click only
            // ever start or resume, so a double-click on the title never
            // pauses what its first click started.
            const handlePlayClick = (e: React.MouseEvent) => {
              e.stopPropagation()
              if (isCurrent) togglePlayPause()
              else startTrack()
            }
            const playFromRow = () => {
              if (!isCurrent) startTrack()
              else if (!isPlaying) togglePlayPause()
            }

            return (
              <tr role="row"
                key={track.id}
                data-track-row
                aria-selected={selection.has(track.id)}
                onDoubleClick={(e) => {
                  if (!isRowGesture(e)) return
                  playFromRow()
                }}
                className={`transition-colors group ${
                  isCurrent ? 'bg-muted' : 'hover:bg-muted'
                }`}
              >
                {/* Track Number / Play Button */}
                <td role="cell" headers={`${tableId}-select`} className="track-select p-3" onClick={(e) => e.stopPropagation()}>
                  <input type="checkbox" aria-label={`${track.title} auswählen`}
                    checked={selection.has(track.id)} onChange={() => toggle(track.id)} />
                </td>
                <td role="cell" headers={`${tableId}-play`} className="track-play py-2.5 px-3 text-center figures text-xs relative">
                  <TrackPlaybackButton
                    number={track.track_number || '–'}
                    title={track.title}
                    isCurrent={isCurrent}
                    isPlaying={isPlaying}
                    onClick={handlePlayClick}
                  />
                </td>

                {showDiscNumber && (
                  <td role="cell" headers={`${tableId}-disc`} className="track-extra py-2.5 px-2 text-center text-muted-foreground/80 figures text-xs">
                    {track.disc_number || '1'}
                  </td>
                )}

                {/* Title, artist and album truncate inside their column
                    (max-w-0): artist and album take a share of the width (see
                    the header), the title the rest. A long name never pushes
                    duration and actions out of the table, and the columns do
                    not jump with the content. Compact rows stack the artist
                    and duration below the title using the same cells. */}
                <td role="cell" headers={`${tableId}-name`} className="track-name max-w-0 min-w-36 py-2.5 px-3 font-medium">
                  <button
                    type="button"
                    onClick={playFromRow}
                    title={track.title}
                    className={`focus-ring block max-w-full cursor-pointer truncate rounded-sm text-left ${isCurrent ? 'text-accent-foreground font-semibold' : 'text-foreground'}`}
                  >
                    {track.title}
                  </button>
                </td>

                {showArtist && (
                  <td role="cell" headers={`${tableId}-artist`} className="track-artist max-w-0 py-2.5 px-3 text-muted-foreground">
                    <div className="truncate" title={artistName}>
                      <TrackArtistLink track={track}>{artistName}</TrackArtistLink>
                    </div>
                  </td>
                )}

                {showAlbum && (
                  <td role="cell" headers={`${tableId}-album`} className={`max-w-0 py-2.5 px-3 text-muted-foreground hidden @[51rem]/tracks:table-cell ${showArtist ? '' : 'track-artist'}`}>
                    <div className="truncate" title={track.album || undefined}>
                      {track.album ? <TrackAlbumLink track={track} /> : '–'}
                    </div>
                  </td>
                )}

                <td role="cell" headers={`${tableId}-format`} className="py-2.5 px-3 text-center hidden @[60rem]/tracks:table-cell">
                  {track.codec ? (
                    <Badge variant="outline" className="font-mono text-[11px] uppercase py-0 px-1.5 h-5">
                      {track.codec} {track.bitrate_kbps ? `${Math.round(track.bitrate_kbps)}k` : ''}
                    </Badge>
                  ) : (
                    <span className="text-muted-foreground/60 text-xs">–</span>
                  )}
                </td>

                <td role="cell" headers={`${tableId}-lyrics`}
                  className="track-extra py-2.5 px-3 text-center"
                  onClick={(e) => {
                    if (onLyricsSelect) {
                      e.stopPropagation()
                      onLyricsSelect(track)
                    }
                  }}
                >
                  <LyricsBadge state={track.lyrics_state} />
                </td>

                <td role="cell" headers={`${tableId}-duration`} className="track-duration py-2.5 px-3 text-right text-muted-foreground figures text-xs">
                  {formatDuration(track.duration_ms)}
                </td>

                <td role="cell" headers={`${tableId}-actions`} className="track-actions py-2.5 px-2 text-right">
                  <div className="flex items-center justify-end gap-0.5">
                    {favorites && (
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        className={`pointer-coarse:size-10 transition-colors ${
                          favorites.isFavorite(track.id)
                            ? 'text-rose-500 hover:text-rose-400 opacity-100'
                            : 'text-muted-foreground hover:text-rose-400'
                        }`}
                        onClick={(e) => {
                          e.stopPropagation()
                          void favorites.toggleFavorite(track.id)
                        }}
                        aria-label={`${track.title}: ${
                          favorites.isFavorite(track.id) ? 'Aus Favoriten entfernen' : 'Zu Favoriten hinzufügen'
                        }`}
                        title={
                          favorites.isFavorite(track.id)
                            ? 'Aus Favoriten entfernen'
                            : 'Zu Favoriten hinzufügen'
                        }
                      >
                        <Heart
                          className={`size-3.5 ${
                            favorites.isFavorite(track.id)
                              ? 'fill-rose-500 text-rose-500'
                              : ''
                          }`}
                        />
                      </Button>
                    )}
                    <TrackMenu track={track} size="compact" className="pointer-coarse:size-11" onShowDetails={() => onTrackSelect(track)} />
                  </div>
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>
      <AddToPlaylistDialog track={null} tracks={selected} open={bulkPlaylist} onOpenChange={setBulkPlaylist} />
      <BulkMetadataDialog ids={selected.map(t=>t.id)} open={bulkMetadata} onOpenChange={setBulkMetadata} onSaved={(patch) => {
        setMetadata((previous) => { const next = { ...previous }; for (const track of selected) next[track.id] = { ...next[track.id], ...patch }; return next })
        onMetadataUpdated?.()
      }} />
    </div>
    </div>
  )
}
