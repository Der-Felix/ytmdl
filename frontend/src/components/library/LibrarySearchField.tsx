import { useEffect, useRef, useState } from 'react'
import type { KeyboardEvent } from 'react'
import type { QueueContext } from '@/lib/audio/types'
import {
  ArrowRight,
  AudioLines,
  Disc3Icon,
  ListPlus,
  Loader2,
  Music2Icon,
  Pause,
  Play,
  SearchIcon,
  UserIcon,
  X,
} from 'lucide-react'

import { useContext } from 'react'
import { Cover } from '@/components/music/Cover'
import { useLibrarySearch } from '@/hooks/useLibrarySearch'
import { PlayerActionsContext, PlayerStateContext } from '@/hooks/usePlayer'
import { libraryCover, trackCover } from '@/lib/artwork'
import { paths, useNavigate } from '@/lib/router'
import { cn } from '@/lib/utils'
import { formatDuration, joinArtists, pluralize } from '@/lib/utils/format'
import type {
  LibraryArtist,
  LibraryRelease,
  LibraryTrack,
} from '@/types/api'

export interface LibrarySearchFieldProps {
  defaultValue?: string
  placeholder?: string
  describedBy?: string
  onSearchSubmit?: (query: string) => void
  onClear?: () => void
  autoFocus?: boolean
  className?: string
}

export function LibrarySearchField({
  defaultValue = '',
  placeholder = 'Bibliothek durchsuchen (Künstler, Alben, Titel)...',
  describedBy,
  onSearchSubmit,
  onClear,
  autoFocus,
  className,
}: LibrarySearchFieldProps) {
  const [value, setValue] = useState(defaultValue)
  const [isOpen, setIsOpen] = useState(false)
  const { results, isLoading, search, clear } = useLibrarySearch({
    debounceMs: 250,
    limit: 5,
    onResults: () => setIsOpen(true),
  })

  const navigate = useNavigate()
  const playerState = useContext(PlayerStateContext)
  const playerActions = useContext(PlayerActionsContext)
  const currentTrack = playerState?.currentTrack
  const status = playerState?.status

  const containerRef = useRef<HTMLDivElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)

  // Synchronize when defaultValue changes from URL
  useEffect(() => {
    setValue(defaultValue)
  }, [defaultValue])

  const handleInputChange = (newVal: string) => {
    setValue(newVal)
    search(newVal)
    if (!newVal.trim()) setIsOpen(false)
  }

  const handleClear = () => {
    setValue('')
    clear()
    setIsOpen(false)
    onClear?.()
  }

  const handleSubmit = (e?: React.FormEvent) => {
    e?.preventDefault()
    const trimmed = value.trim()
    setIsOpen(false)
    if (onSearchSubmit) {
      onSearchSubmit(trimmed)
    } else if (trimmed) {
      navigate(paths.library({ view: 'tracks', q: trimmed }))
    }
  }

  const handleKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === 'Escape') {
      setIsOpen(false)
      inputRef.current?.blur()
    } else if (e.key === 'Enter') {
      handleSubmit()
    }
  }

  // Click outside listener
  useEffect(() => {
    const handleClickOutside = (event: MouseEvent) => {
      if (containerRef.current && !containerRef.current.contains(event.target as Node)) {
        setIsOpen(false)
      }
    }
    document.addEventListener('mousedown', handleClickOutside)
    return () => document.removeEventListener('mousedown', handleClickOutside)
  }, [])

  const searchContext: QueueContext = { kind: 'search', title: value.trim() ? `Suche „${value.trim()}“` : 'Suchergebnisse' }

  const handleTrackPlayClick = (e: React.MouseEvent, track: LibraryTrack, index: number) => {
    e.stopPropagation()
    if (!playerActions) return
    if (currentTrack?.id === track.id) {
      playerActions.togglePlayPause()
      return
    }
    if (results?.tracks && results.tracks.length > 0) {
      playerActions.playTrack(track, results.tracks, index, searchContext)
    } else {
      playerActions.playTrack(track, [track], 0)
    }
  }

  const handleTrackRowClick = (track: LibraryTrack, index: number) => {
    if (!playerActions) return
    if (currentTrack?.id === track.id) {
      playerActions.togglePlayPause()
      return
    }
    if (results?.tracks && results.tracks.length > 0) {
      playerActions.playTrack(track, results.tracks, index, searchContext)
    } else {
      playerActions.playTrack(track, [track], 0)
    }
  }

  const handleArtistClick = (artist: LibraryArtist) => {
    setIsOpen(false)
    navigate(paths.libraryArtist(artist.id))
  }

  const handleReleaseClick = (release: LibraryRelease) => {
    setIsOpen(false)
    navigate(paths.libraryRelease(release.id))
  }

  const hasResults =
    results &&
    ((results.artists && results.artists.length > 0) ||
      (results.releases && results.releases.length > 0) ||
      (results.tracks && results.tracks.length > 0))

  const isSearchEmpty =
    !isLoading &&
    results &&
    (!results.artists || results.artists.length === 0) &&
    (!results.releases || results.releases.length === 0) &&
    (!results.tracks || results.tracks.length === 0)

  return (
    <div ref={containerRef} className={cn('relative w-full', className)}>
      <form role="search" onSubmit={handleSubmit} className="relative w-full">
        <div className="relative flex items-center w-full">
          <SearchIcon
            aria-hidden
            className="pointer-events-none absolute left-3.5 top-1/2 -translate-y-1/2 size-4 text-muted-foreground"
          />

          <input
            ref={inputRef}
            type="search"
            name="library-search"
            value={value}
            autoFocus={autoFocus}
            onFocus={() => {
              if (value.trim() && (results || isLoading)) {
                setIsOpen(true)
              }
            }}
            onChange={(e) => handleInputChange(e.target.value)}
            onKeyDown={handleKeyDown}
            placeholder={placeholder}
            aria-describedby={describedBy}
            aria-label="Bibliothek durchsuchen"
            aria-expanded={isOpen}
            className={cn(
              'w-full h-11 pl-10 pr-10 text-base sm:text-sm rounded-xl border border-border bg-card/90 text-foreground',
              'placeholder:text-muted-foreground/80 transition-colors outline-none',
              'hover:border-border',
              'focus:border-primary/60 focus:bg-card focus:ring-1 focus:ring-primary/40',
              '[&::-webkit-search-cancel-button]:appearance-none',
            )}
          />

          <div className="absolute right-3 top-1/2 -translate-y-1/2 flex items-center gap-1.5">
            {isLoading && (
              <Loader2 className="size-4 animate-spin text-muted-foreground" aria-label="Laden..." />
            )}
            {value && (
              <button
                type="button"
                onClick={handleClear}
                aria-label="Suche löschen"
                className="p-1 text-muted-foreground hover:text-foreground rounded transition-colors"
              >
                <X className="size-4" />
              </button>
            )}
          </div>
        </div>
      </form>

      {/* Flyout Results Dropdown */}
      {isOpen && (
        <div
          data-testid="library-search-flyout"
          className="absolute z-50 left-0 right-0 top-full mt-1.5 max-h-[75dvh] overflow-y-auto rounded-xl border border-border bg-popover shadow-2xl p-2 space-y-4"
        >
          {isLoading && !hasResults && (
            <div className="flex items-center justify-center py-8 text-xs text-muted-foreground gap-2">
              <Loader2 className="size-4 animate-spin text-accent-foreground" />
              <span>Suche in der Bibliothek...</span>
            </div>
          )}

          {isSearchEmpty && (
            <div className="py-8 text-center text-xs text-muted-foreground space-y-1">
              <p className="font-medium text-foreground/80">Keine Treffer</p>
              <p>Keine Einträge für „{value}“ in der lokalen Bibliothek gefunden.</p>
            </div>
          )}

          {/* Artists Section */}
          {results?.artists && results.artists.length > 0 && (
            <div className="space-y-1">
              <div className="px-2 py-1 text-[0.7rem] font-semibold tracking-wider uppercase text-muted-foreground/80 flex items-center gap-1.5">
                <UserIcon className="size-3" />
                <span>Künstler ({results.artists.length}{results.has_more?.artists && '+'})</span>
              </div>
              <div className="space-y-0.5">
                {results.artists.map((artist) => (
                  <button
                    key={artist.id}
                    type="button"
                    onClick={() => handleArtistClick(artist)}
                    className="w-full flex items-center gap-3 px-2.5 py-2 rounded-lg text-left transition-colors hover:bg-muted/60 group"
                  >
                    <Cover
                      src={artist.image_url}
                      fallbackSrc={libraryCover('artists', artist.id, 128, artist.cover_hash)}
                      alt=""
                      shape="circle"
                      className="size-9 shrink-0 border border-border/50"
                    />
                    <div className="min-w-0 flex-1">
                      <p className="text-sm font-medium text-foreground group-hover:text-foreground truncate">
                        {artist.name}
                      </p>
                      <p className="text-xs text-muted-foreground truncate">
                        {pluralize(artist.release_count, 'Release', 'Releases')} ·{' '}
                        {pluralize(artist.track_count, 'Titel', 'Titel')}
                      </p>
                    </div>
                  </button>
                ))}
              </div>
            </div>
          )}

          {/* Releases Section */}
          {results?.releases && results.releases.length > 0 && (
            <div className="space-y-1">
              <div className="px-2 py-1 text-[0.7rem] font-semibold tracking-wider uppercase text-muted-foreground/80 flex items-center gap-1.5">
                <Disc3Icon className="size-3" />
                <span>Alben & Releases ({results.releases.length}{results.has_more?.releases && '+'})</span>
              </div>
              <div className="space-y-0.5">
                {results.releases.map((release) => (
                  <button
                    key={release.id}
                    type="button"
                    onClick={() => handleReleaseClick(release)}
                    className="w-full flex items-center gap-3 px-2.5 py-2 rounded-lg text-left transition-colors hover:bg-muted/60 group"
                  >
                    <Cover
                      src={libraryCover('releases', release.id, 128, release.cover_hash)}
                      fallbackSrc={release.cover_url}
                      alt=""
                      shape="square"
                      className="size-9 shrink-0 rounded-md border border-border/50"
                    />
                    <div className="min-w-0 flex-1">
                      <p className="text-sm font-medium text-foreground group-hover:text-foreground truncate">
                        {release.title}
                      </p>
                      <p className="text-xs text-muted-foreground truncate">
                        {release.album_artist || joinArtists(release.artists) || 'Unbekannt'}
                        {release.year ? ` · ${release.year}` : ''}
                      </p>
                    </div>
                  </button>
                ))}
              </div>
            </div>
          )}

          {/* Tracks Section */}
          {results?.tracks && results.tracks.length > 0 && (
            <div className="space-y-1">
              <div className="px-2 py-1 text-[0.7rem] font-semibold tracking-wider uppercase text-muted-foreground/80 flex items-center gap-1.5">
                <Music2Icon className="size-3" />
                <span>Titel ({results.tracks.length}{results.has_more?.tracks && '+'})</span>
              </div>
              <div className="space-y-0.5">
                {results.tracks.map((track, idx) => {
                  const isCurrent = currentTrack?.id === track.id
                  const isPlaying = isCurrent && status === 'playing'
                  return (
                    <div
                      key={track.id}
                      onClick={() => handleTrackRowClick(track, idx)}
                      className="w-full flex items-center justify-between gap-1 px-1 py-1.5 sm:gap-3 sm:px-2.5 rounded-lg text-left transition-colors hover:bg-muted/60 cursor-pointer group"
                    >
                      <div className="flex items-center gap-2 sm:gap-3 min-w-0 flex-1">
                        <button
                          type="button"
                          onClick={(e) => handleTrackPlayClick(e, track, idx)}
                          aria-label={isPlaying ? 'Pause' : 'Abspielen'}
                          className={cn(
                            'relative size-9 overflow-hidden rounded-md flex items-center justify-center shrink-0 transition-colors',
                            isPlaying
                              ? 'bg-accent text-muted-foreground/60'
                              : 'bg-muted text-foreground/80 group-hover:bg-accent group-hover:text-muted-foreground/60',
                          )}
                        >
                          <Cover
                            src={trackCover(track, 128)}
                            fallbackSrc={track.cover_url}
                            alt=""
                            className="absolute inset-0 size-full rounded-md border-0"
                          />
                          <span className="relative z-10 flex size-6 items-center justify-center rounded-full bg-overlay/65 text-foreground">
                            {isPlaying ? (
                              <Pause className="size-3.5 fill-current" />
                            ) : (
                              <Play className="size-3.5 fill-current ml-0.5" />
                            )}
                          </span>
                        </button>
                        <div className="min-w-0 flex-1">
                          <p
                            aria-current={isCurrent ? 'true' : undefined}
                            className={cn('truncate text-sm font-medium', isCurrent ? 'text-accent-foreground' : 'text-foreground')}
                          >
                            {isCurrent && <AudioLines aria-hidden className="mr-1 inline-block size-3.5 align-text-bottom" />}
                            {track.title}
                          </p>
                          <p className="text-xs text-muted-foreground truncate">
                            {track.album_artist || joinArtists(track.artists) || 'Unbekannt'}
                            {track.album ? ` · ${track.album}` : ''}
                          </p>
                        </div>
                      </div>
                      <div className="flex items-center gap-1 shrink-0">
                        <span className="hidden sm:inline text-xs text-muted-foreground/80 figures mr-1">
                          {formatDuration(track.duration_ms)}
                        </span>
                        {playerActions && (
                          <div className="flex items-center gap-0.5 pointer-coarse:[&>button]:size-10 pointer-fine:opacity-0 group-hover:opacity-100 group-focus-within:opacity-100 transition-opacity">
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation()
                                playerActions.playNext(track)
                              }}
                              className="size-7 rounded-md flex items-center justify-center text-muted-foreground hover:text-foreground hover:bg-secondary/60 transition-colors"
                              title="Als Nächstes abspielen"
                              aria-label="Als Nächstes abspielen"
                            >
                              <Play className="size-3" />
                            </button>
                            <button
                              type="button"
                              onClick={(e) => {
                                e.stopPropagation()
                                playerActions.addToQueue(track)
                              }}
                              className="size-7 rounded-md flex items-center justify-center text-muted-foreground hover:text-foreground hover:bg-secondary/60 transition-colors"
                              title="Zur Warteschlange hinzufügen"
                              aria-label="Zur Warteschlange hinzufügen"
                            >
                              <ListPlus className="size-3.5" />
                            </button>
                          </div>
                        )}
                      </div>
                    </div>
                  )
                })}
              </div>
            </div>
          )}

          {/* Footer Navigation */}
          {hasResults && (
            <div className="pt-2 border-t border-border">
              <button
                type="button"
                onClick={() => handleSubmit()}
                className="w-full flex items-center justify-center gap-2 py-2 text-xs font-medium text-accent-foreground hover:text-foreground hover:bg-muted/40 rounded-lg transition-colors"
              >
                <span>Alle Ergebnisse in Titeln anzeigen</span>
                <ArrowRight className="size-3.5" />
              </button>
            </div>
          )}
        </div>
      )}
    </div>
  )
}
