import { useCallback, useEffect, useState } from 'react'
import {
  CheckCircle2Icon,
  Disc3Icon,
  FolderSyncIcon,
  ChevronDownIcon,
  LibraryIcon,
  Music2Icon,
  RefreshCwIcon,
  ShieldCheckIcon,
  SlidersHorizontalIcon,
  SparklesIcon,
  UserIcon,
  WrenchIcon,
  X,
} from 'lucide-react'

import { IntegrityPanel } from '@/components/library/IntegrityPanel'
import { LibraryArtistsList } from '@/components/library/LibraryArtistsList'
import { LibraryReleasesList } from '@/components/library/LibraryReleasesList'
import { LibrarySearchField } from '@/components/library/LibrarySearchField'
import { LibraryTracksList } from '@/components/library/LibraryTracksList'
import { TrackDetailDialog } from '@/components/music/TrackDetailDialog'
import { LibraryToolsPanel } from '@/components/library/LibraryToolsPanel'
import { CompleteReleasesCard } from '@/components/library/CompleteReleasesCard'
import { NamingMigrationCard } from '@/components/library/NamingMigrationCard'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import {
  getCompatibilityReport,
  libraryGenres,
  libraryStats,
  reorganizeLibrary,
  startLibraryScan,
  startLyricsBackfill,
} from '@/lib/api/library'
import { useOptionalAuth } from '@/hooks/useAuth'
import { knowsSort, parseLibraryFilters } from '@/lib/library-filters'
import { listKeyOf, readListPosition, rowOfOldPage } from '@/lib/library-positions'
import type { ListPosition } from '@/lib/library-positions'
import { navigate, useLocation } from '@/lib/router'
import {
  formatBytes,
  formatNumber,
  pluralize,
} from '@/lib/utils/format'
import type {
  CompatReport,
  LibraryStats,
} from '@/types/api'

type LibraryTab = 'releases' | 'tracks' | 'artists' | 'maintenance' | 'tools'

/**
 * Where the list in the address opens: an old link with page=N at the first
 * entry of that page, else where the list was left in this history entry (Back,
 * Forward, a reload), else at its top.
 */
function openingOf(params: URLSearchParams): ListPosition | null {
  const page = parseInt(params.get('page') || '', 10)
  if (Number.isFinite(page) && page > 1) {
    return { item: rowOfOldPage(params.get('view') || 'releases', page), offset: 0 }
  }
  if (params.has('page')) return null
  return readListPosition(listKeyOf(params))
}

export function Library() {
  const auth = useOptionalAuth()
  const isAdmin = auth ? auth.isAdmin : true
  const location = useLocation()
  const params = location.params

  // URL state
  const currentView = (params.get('view') as LibraryTab) || 'releases'
  const filters = parseLibraryFilters(params)
  const currentGenre = filters.genre
  const currentGenreMissing = filters.genreMissing
  const currentQ = filters.q
  const currentTrackId = params.get('track') || null
  const listKey = listKeyOf(params)
  const [genres, setGenres] = useState<string[]>([])
  const [genreError, setGenreError] = useState<string | null>(null)
  useEffect(() => {
    const controller = new AbortController()
    libraryGenres(controller.signal).then(setGenres).catch(() => { if (!controller.signal.aborted) setGenreError('Genres konnten nicht geladen werden.') })
    return () => controller.abort()
  }, [])

  // Active view state (synced with URL)
  const [view, setView] = useState<LibraryTab>(currentView)

  const [manageOpen, setManageOpen] = useState(false)
  const [filtersOpen, setFiltersOpen] = useState(false)
  const managing = view === 'maintenance' || view === 'tools'

  // Count only filters the visible list uses. Ordering is independent.
  const activeFilters = [
    filters.q,
    filters.genre || filters.genreMissing,
    view !== 'artists' && filters.year !== undefined,
    view !== 'artists' && filters.artistId,
    view === 'releases' && filters.type,
    view === 'tracks' && filters.lyrics,
    view === 'tracks' && filters.favorite,
    view === 'tracks' && filters.releaseId,
  ].filter(Boolean).length

  // Decided once for every list the address leads to.
  const [opening, setOpening] = useState(() => ({ key: listKey, position: openingOf(params) }))
  if (opening.key !== listKey) setOpening({ key: listKey, position: openingOf(params) })
  const listOpening = opening.key === listKey ? opening.position : null

  // Bumped when the library changed underneath the list (a deletion, an edit).
  const [refreshToken, setRefreshToken] = useState(0)
  const [deletedTrackId, setDeletedTrackId] = useState<string | null>(null)
  const refreshList = useCallback(() => setRefreshToken((value) => value + 1), [])

  // Overall Stats
  const [stats, setStats] = useState<LibraryStats | null>(null)

  // Track Detail dialog
  const [activeTrackId, setActiveTrackId] = useState<string | null>(currentTrackId)

  // Maintenance & Scan State
  const [isScanning, setIsScanning] = useState(false)
  const [actionFeedback, setActionFeedback] = useState<string | null>(null)

  // Compatibility & Reorganize
  const [compatReport, setCompatReport] = useState<CompatReport | null>(null)
  const [isCheckingCompat, setIsCheckingCompat] = useState(false)
  const [compatModalOpen, setCompatModalOpen] = useState(false)
  const [selectedCompatIssues, setSelectedCompatIssues] = useState<string[]>([])
  const [isReorganizing, setIsReorganizing] = useState(false)

  // Lyrics Backfill
  const [isBackfilling, setIsBackfilling] = useState(false)

  // Update URL helper. Pages are gone: an old page parameter goes with any change.
  const updateUrl = useCallback(
    (newParams: Record<string, string | number | boolean | undefined>, replace = false) => {
      const sp = new URLSearchParams(location.params)
      sp.delete('page')
      for (const [k, v] of Object.entries(newParams)) {
        if (v === undefined || v === '' || v === false) {
          sp.delete(k)
        } else {
          sp.set(k, String(v))
        }
      }
      const qs = sp.toString()
      navigate(qs ? `/library?${qs}` : '/library', { replace })
    },
    [location.params],
  )

  // An old link with page=N opened at that page's first entry (see openingOf);
  // the parameter leaves the address.
  const hasPageParam = params.has('page')
  useEffect(() => {
    if (hasPageParam) updateUrl({}, true)
  }, [hasPageParam, updateUrl])

  const handleTabChange = (t: LibraryTab) => {
    setView(t)
    // The order goes along only where the other list knows it too.
    const keep = knowsSort(t, params.get('sort') || '')
    updateUrl(keep ? { view: t } : { view: t, sort: undefined, order: undefined })
  }

  const refreshStats = useCallback(() => {
    libraryStats()
      .then(setStats)
      .catch(() => {})
  }, [])

  // Load Library Stats on mount
  useEffect(() => {
    let cancelled = false
    libraryStats()
      .then((data) => {
        if (!cancelled) setStats(data)
      })
      .catch(() => {})

    return () => {
      cancelled = true
    }
  }, [])

  // Synchronize view when URL changes
  useEffect(() => {
    setView(currentView)
  }, [currentView])

  // Synchronize activeTrackId when URL track param changes
  useEffect(() => {
    setActiveTrackId(currentTrackId)
  }, [currentTrackId])

  // Scan handler
  const handleStartScan = async () => {
    setIsScanning(true)
    try {
      await startLibraryScan()
      const st = await libraryStats()
      setStats(st)
      setActionFeedback('Bibliotheks-Scan erfolgreich abgeschlossen.')
    } catch (err) {
      setActionFeedback(err instanceof Error ? err.message : 'Fehler beim Scan')
    } finally {
      setIsScanning(false)
    }
  }

  // Compatibility check
  const handleCheckCompat = async () => {
    setIsCheckingCompat(true)
    try {
      const report = await getCompatibilityReport()
      setCompatReport(report)
      setCompatModalOpen(true)
    } catch (err) {
      setActionFeedback(err instanceof Error ? err.message : 'Fehler beim Prüfen der Kompatibilität')
    } finally {
      setIsCheckingCompat(false)
    }
  }

  // Safe Reorganize
  const handleReorganize = async () => {
    setIsReorganizing(true)
    try {
      const res = await reorganizeLibrary({
        confirm: true,
        issue_ids: selectedCompatIssues.length > 0 ? selectedCompatIssues : (compatReport?.issues.map((i) => i.id) ?? []),
      })
      setActionFeedback(`Reorganisation abgeschlossen: ${res.moved} Dateien verschoben.`)
      setCompatModalOpen(false)
      const st = await libraryStats()
      setStats(st)
    } catch (err) {
      setActionFeedback(err instanceof Error ? err.message : 'Fehler bei der Reorganisation')
    } finally {
      setIsReorganizing(false)
    }
  }

  // Lyrics Backfill
  const handleStartBackfill = async () => {
    setIsBackfilling(true)
    try {
      await startLyricsBackfill()
      setActionFeedback('Fehlende Songtexte werden im Hintergrund ergänzt.')
    } catch (err) {
      setActionFeedback(err instanceof Error ? err.message : 'Songtexte konnten nicht ergänzt werden.')
    } finally {
      setIsBackfilling(false)
    }
  }

  return (
    <div className="group/library space-y-4 sm:space-y-5" data-filters-open={filtersOpen}>
      <header className="space-y-2">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h1 className="flex items-center gap-2 font-heading text-2xl font-semibold tracking-tight sm:text-3xl">
            <LibraryIcon className="hidden size-7 text-accent-foreground sm:block" />
            Bibliothek
          </h1>
          <Button
            variant={managing ? 'accent' : 'outline'}
            size="sm"
            aria-expanded={manageOpen}
            aria-controls="library-management"
            onClick={() => setManageOpen(!manageOpen)}
          >
            Verwalten
            <ChevronDownIcon className={manageOpen ? 'rotate-180' : ''} />
          </Button>
        </div>
        {stats && (
          <ul className="flex flex-wrap gap-x-3 gap-y-1 text-xs text-muted-foreground">
            {stats.total_releases !== undefined && <li>{pluralize(stats.total_releases, 'Album', 'Alben')}</li>}
            {stats.total_tracks !== undefined && <li>{pluralize(stats.total_tracks, 'Titel', 'Titel')}</li>}
            {stats.total_artists !== undefined && <li>{pluralize(stats.total_artists, 'Künstler', 'Künstler')}</li>}
            <li>{formatBytes(stats.total_bytes)}</li>
          </ul>
        )}
        <div id="library-management" hidden={!manageOpen}>
          <div className="panel flex flex-wrap items-center gap-2 p-3">
            <Button variant="secondary" size="sm" disabled={isScanning} onClick={handleStartScan}>
              <RefreshCwIcon className={isScanning ? 'animate-spin' : ''} />
              Scan
            </Button>
            <Button variant="secondary" size="sm" disabled={isCheckingCompat} onClick={handleCheckCompat}>
              <ShieldCheckIcon className="text-success" />
              Kompatibilität
            </Button>
            <Button variant="secondary" size="sm" disabled={isBackfilling} onClick={handleStartBackfill}>
              <SparklesIcon className="text-accent-foreground" />
              Songtexte ergänzen
            </Button>
            <Button variant={view === 'tools' ? 'default' : 'ghost'} size="sm"
              aria-pressed={view === 'tools'} onClick={() => handleTabChange('tools')}>
              <SlidersHorizontalIcon />
              Werkzeuge
            </Button>
            <Button variant={view === 'maintenance' ? 'default' : 'ghost'} size="sm"
              aria-pressed={view === 'maintenance'} onClick={() => handleTabChange('maintenance')}>
              <WrenchIcon />
              Wartung
            </Button>
          </div>
        </div>
      </header>

      {/* Action feedback alert */}
      {actionFeedback && (
        <div className="flex items-center justify-between p-3 rounded-xl bg-accent/10 border border-accent/20 text-xs text-accent-foreground" role="status">
          <span>{actionFeedback}</span>
          <button aria-label="Meldung schließen" onClick={() => setActionFeedback(null)} className="p-1 hover:opacity-70">
            <X className="size-3.5" />
          </button>
        </div>
      )}

      {/* Prominent Library Search */}
      <div className="w-full max-w-2xl">
        <LibrarySearchField
          defaultValue={currentQ}
          placeholder="Bibliothek durchsuchen"
          describedBy="library-search-hint"
          onSearchSubmit={(q) => {
            setView('tracks')
            updateUrl({ view: 'tracks', q: q || undefined })
          }}
          onClear={() => {
            updateUrl({ q: undefined })
          }}
        />
        <p id="library-search-hint" className="mt-1 px-1 text-xs text-muted-foreground">
          Nach Künstler, Album, Titel oder ISRC suchen
        </p>
      </div>

      <div className="flex items-center gap-1 border-b border-border pb-2 sm:gap-2">
        {([
          ['releases', 'Alben', Disc3Icon, stats?.total_releases],
          ['tracks', 'Titel', Music2Icon, stats?.total_tracks],
          ['artists', 'Künstler', UserIcon, stats?.total_artists],
        ] as const).map(([key, label, Icon, count]) => (
          <Button
            key={key}
            variant={view === key ? 'default' : 'ghost'}
            size="sm"
            className="h-auto min-h-10 min-w-0 flex-1 flex-col gap-0.5 px-1 py-1 sm:flex-row sm:gap-1.5 lg:flex-none lg:px-3"
            aria-label={count === undefined ? label : `${label} (${formatNumber(count)})`}
            aria-pressed={view === key}
            onClick={() => handleTabChange(key)}
          >
            <Icon className="hidden lg:block" />
            {label}
            {count !== undefined && <span className="figures text-xs">{formatNumber(count)}</span>}
          </Button>
        ))}
        {!managing && (
          <Button
            variant={filtersOpen || activeFilters ? 'accent' : 'outline'}
            size="sm"
            className="relative ml-auto w-10 px-0 sm:w-auto sm:px-3 lg:hidden"
            aria-label={activeFilters ? `Filter und Sortierung, ${activeFilters} aktiv` : 'Filter und Sortierung'}
            aria-expanded={filtersOpen}
            onClick={() => setFiltersOpen(!filtersOpen)}
          >
            <SlidersHorizontalIcon />
            <span className="hidden sm:inline">Filter</span>
            {activeFilters > 0 && (
              <span className="figures absolute -top-1.5 -right-1 grid size-5 place-items-center rounded-full bg-primary text-xs text-primary-foreground">
                {activeFilters}
              </span>
            )}
          </Button>
        )}
      </div>
      {managing && <h2 className="font-heading text-lg font-semibold">{view === 'tools' ? 'Werkzeuge' : 'Wartung'}</h2>}
      {!managing && (
        <div className={`flex flex-wrap items-center gap-3 ${!filtersOpen && !activeFilters && !genreError ? 'max-lg:hidden' : ''}`}>
          <label className="hidden min-w-0 items-center gap-2 text-sm text-muted-foreground group-data-[filters-open=true]/library:flex lg:flex">
            Genre
            <select aria-label="Genre" className="min-w-0 max-w-64 rounded-lg border border-border bg-background px-3 py-2 text-foreground"
              value={currentGenreMissing ? 'missing' : currentGenre ? `genre:${currentGenre}` : ''}
              onChange={(event) => {
                const value = event.target.value
                updateUrl({ genre: value.startsWith('genre:') ? value.slice(6) : undefined, genre_missing: value === 'missing' })
              }}>
              <option value="">Alle Genres</option>
              <option value="missing">Ohne Genre</option>
              {[...new Set([...genres, ...(currentGenre ? [currentGenre] : [])])].map((genre) => <option key={genre} value={`genre:${genre}`}>{genre}</option>)}
            </select>
          </label>
          {(currentGenre || currentGenreMissing) && <Button variant="ghost" size="sm" className="min-w-0 max-w-full" aria-label="Genre zurücksetzen" onClick={() => updateUrl({ genre: undefined, genre_missing: undefined })}><span className="truncate">{currentGenre || 'Ohne Genre'}</span> <X aria-hidden className="size-3" /></Button>}
          {activeFilters > 0 && (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => updateUrl({
                q: undefined, genre: undefined, genre_missing: undefined, type: undefined,
                year: undefined, lyrics: undefined, favorite: undefined, artist: undefined, release: undefined,
              })}
            >
              Filter zurücksetzen
            </Button>
          )}
          {genreError && <p role="status" className="text-xs text-muted-foreground">{genreError}</p>}
        </div>
      )}

      {view === 'releases' && (
        <LibraryReleasesList
          filters={filters}
          updateUrl={updateUrl}
          listKey={listKey}
          opening={listOpening}
          refreshToken={refreshToken}
        />
      )}

      {view === 'tracks' && (
        <LibraryTracksList
          filters={filters}
          updateUrl={updateUrl}
          listKey={listKey}
          opening={listOpening}
          refreshToken={refreshToken}
          deletedTrackId={deletedTrackId}
          onTrackSelect={(t) => {
            setActiveTrackId(t.id)
            updateUrl({ track: t.id }, true)
          }}
          onMetadataUpdated={refreshList}
        />
      )}

      {view === 'artists' && (
        <LibraryArtistsList
          filters={filters}
          updateUrl={updateUrl}
          listKey={listKey}
          opening={listOpening}
          refreshToken={refreshToken}
        />
      )}

      {/* Tab 4: Maintenance & Scan */}
      {view === 'tools' && <LibraryToolsPanel isAdmin={isAdmin} />}
      {view === 'maintenance' && (
        <div className="space-y-6">
          <NamingMigrationCard />
          <CompleteReleasesCard isAdmin={isAdmin} />
          <IntegrityPanel isAdmin={isAdmin} />
        </div>
      )}

      {/* Track Detail Dialog (with deep-link support) */}
      <TrackDetailDialog
        trackId={activeTrackId}
        open={activeTrackId !== null}
        onOpenChange={(open) => {
          if (!open) {
            setActiveTrackId(null)
            updateUrl({ track: undefined }, true)
          }
        }}
        isAdmin={isAdmin}
        onTrackUpdated={refreshList}
        onTrackDeleted={() => {
          setDeletedTrackId(activeTrackId)
          setActiveTrackId(null)
          updateUrl({ track: undefined }, true)
          // The list loads anew where it is; the stats lose a title.
          refreshList()
          refreshStats()
        }}
      />

      {/* Compatibility Report & Reorganize Dialog */}
      <Dialog
        open={compatModalOpen}
        onOpenChange={(open) => {
          if (!open && !isReorganizing) setCompatModalOpen(false)
        }}
      >
        <DialogContent className="max-w-2xl max-h-[85vh] flex flex-col">
          <DialogHeader>
            <DialogTitle>Server-Kompatibilitätsprüfung</DialogTitle>
            <DialogDescription>
              Prüfung auf standardkonforme Ordner- und Dateistrukturen für Plex, Jellyfin und Emby.
              {compatReport && ` (${compatReport.files_scanned} Dateien geprüft)`}
            </DialogDescription>
          </DialogHeader>

          <div className="flex-1 overflow-y-auto min-h-[250px] max-h-[50vh] pr-2 my-2 space-y-3">
            {compatReport && compatReport.issues.length === 0 ? (
              <div className="flex flex-col items-center justify-center h-full py-8 text-center text-muted-foreground">
                <CheckCircle2Icon className="size-8 text-success mb-2" />
                <p className="font-medium text-foreground">Alles optimal strukturiert</p>
                <p className="text-xs mt-1">
                  Keine Abweichungen für Plex, Jellyfin oder Emby gefunden.
                </p>
              </div>
            ) : (
              compatReport?.issues.map((issue) => {
                const isSelected = selectedCompatIssues.includes(issue.id)
                return (
                  <div
                    key={issue.id}
                    className="flex items-start gap-3 p-3 rounded-xl border border-border bg-card/50 text-xs"
                  >
                    {issue.to && issue.from !== issue.to && (
                      <Checkbox
                        checked={isSelected}
                        onCheckedChange={(checked) => {
                          if (checked === true) {
                            setSelectedCompatIssues([...selectedCompatIssues, issue.id])
                          } else {
                            setSelectedCompatIssues(selectedCompatIssues.filter((id) => id !== issue.id))
                          }
                        }}
                        className="mt-1"
                      />
                    )}
                    <div className="min-w-0 flex-1 space-y-1">
                      <Badge variant="warning" className="text-[10px]">
                        {issue.kind}
                      </Badge>
                      <div className="font-mono text-foreground/80 break-all select-all">{issue.from}</div>
                      {issue.to && issue.from !== issue.to && (
                        <div className="font-mono text-success break-all select-all">➜ {issue.to}</div>
                      )}
                    </div>
                  </div>
                )
              })
            )}
          </div>

          <DialogFooter className="flex items-center justify-between sm:justify-between w-full pt-3 border-t border-border">
            <Button variant="ghost" size="sm" onClick={() => setCompatModalOpen(false)}>
              Schließen
            </Button>
            {compatReport && compatReport.issues.length > 0 && (
              <Button
                variant="default"
                size="sm"
                className="gap-2 text-xs"
                disabled={isReorganizing}
                onClick={handleReorganize}
              >
                <FolderSyncIcon className="size-3.5" />
                Reorganisieren ({selectedCompatIssues.length > 0 ? selectedCompatIssues.length : 'Alle'})
              </Button>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}
