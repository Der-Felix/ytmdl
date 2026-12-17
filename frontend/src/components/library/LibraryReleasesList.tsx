import { useMemo } from 'react'
import { Disc3Icon } from 'lucide-react'

import { CardPlaceholder, ReleaseCardProbe, estimateReleaseCard } from '@/components/library/CardPlaceholders'
import { FilterChip, SortSelect } from '@/components/library/FilterControls'
import { defaultOrder } from '@/lib/library-filters'
import type { LibraryFilters, UpdateLibraryUrl } from '@/lib/library-filters'
import { useGridColumns } from '@/components/library/list-layout'
import { VirtualList } from '@/components/library/VirtualList'
import { ReleaseCard } from '@/components/music/ReleaseCard'
import { Button } from '@/components/ui/button'
import { Panel } from '@/components/ui/panel'
import { EmptyState, ErrorState } from '@/components/ui/state-view'
import { useWindowedList } from '@/hooks/useWindowedList'
import { libraryListIndex, libraryListWindow, releaseListParams } from '@/lib/api/library'
import type { ListPosition } from '@/lib/library-positions'
import { formatNumber, pluralize, releaseTypeLabel } from '@/lib/utils/format'
import type { WindowRequest } from '@/lib/windowed-list'
import type { LibraryRelease } from '@/types/api'

/** Space between cards, as gap-4 in the grids elsewhere. */
const GAP = 16

interface LibraryReleasesListProps {
  filters: LibraryFilters
  updateUrl: UpdateLibraryUrl
  listKey: string
  opening: ListPosition | null
  refreshToken: number
}

/** The library's releases as one long grid of cards. */
export function LibraryReleasesList({ filters, updateUrl, listKey, opening, refreshToken }: LibraryReleasesListProps) {
  const { q, genre, genreMissing, type, year, artistId } = filters
  const sort = filters.sort || 'recent'
  const order = filters.order || defaultOrder(sort)
  const hasFilters = Boolean(q || type || year !== undefined || artistId)

  const params = useMemo(
    () =>
      releaseListParams({
        genre,
        genreMissing,
        q,
        artistId,
        releaseType: type,
        year,
        // Releases without a local track have nothing to play; they are left out.
        inLibrary: true,
        sort,
        order,
      }),
    [genre, genreMissing, q, artistId, type, year, sort, order],
  )
  const source = useMemo(
    () => ({
      loadIndex: (signal: AbortSignal) => libraryListIndex('releases', params, signal),
      loadWindow: (request: WindowRequest) =>
        libraryListWindow<LibraryRelease>('releases', params, {
          after: request.after,
          offset: request.offset,
          limit: request.limit,
          signal: request.signal,
        }),
    }),
    [params],
  )
  const { list, snapshot } = useWindowedList<LibraryRelease>(listKey, source, { initialRow: opening?.item })
  const total = snapshot.index?.total ?? snapshot.count
  const columns = useGridColumns()

  const resetFilters = () =>
    updateUrl({ q: undefined, genre: undefined, genre_missing: undefined, type: undefined, year: undefined, artist: undefined })

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between group-data-[filters-open=false]/library:max-lg:hidden gap-3 text-xs">
        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            variant={!type ? 'secondary' : 'ghost'}
            size="sm"
            className="h-7 text-xs"
            onClick={() => updateUrl({ type: undefined })}
          >
            Alle
          </Button>
          {['album', 'ep', 'single', 'compilation'].map((t) => (
            <Button
              key={t}
              variant={type === t ? 'secondary' : 'ghost'}
              size="sm"
              className="h-7 text-xs"
              onClick={() => updateUrl({ type: t })}
            >
              {releaseTypeLabel(t)}
            </Button>
          ))}
        </div>

        <div className="flex flex-wrap items-center gap-3">
          {snapshot.index && (
            <span role="status" className="figures text-muted-foreground">
              {pluralize(total, 'Release', 'Releases')}
            </span>
          )}
          <SortSelect value={sort} onChange={(value) => updateUrl({ sort: value, order: undefined })}>
            <option value="recent">Zuletzt hinzugefügt</option>
            <option value="year">Erscheinungsjahr</option>
            <option value="title">Titel</option>
            <option value="artist">Künstler</option>
          </SortSelect>
        </div>
      </div>

      {hasFilters && (
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className="text-muted-foreground/80 font-medium">Aktive Filter:</span>
          {q && (
            <FilterChip removeLabel="Suchbegriff entfernen" onRemove={() => updateUrl({ q: undefined })}>
              <span>Suche: „{q}“</span>
            </FilterChip>
          )}
          {type && (
            <FilterChip removeLabel="Typ-Filter entfernen" onRemove={() => updateUrl({ type: undefined })}>
              <span>Typ: {releaseTypeLabel(type)}</span>
            </FilterChip>
          )}
          {year !== undefined && (
            <FilterChip removeLabel="Jahr-Filter entfernen" onRemove={() => updateUrl({ year: undefined })}>
              <span>Jahr: {year}</span>
            </FilterChip>
          )}
          {artistId && (
            <FilterChip removeLabel="Künstler-Filter entfernen" onRemove={() => updateUrl({ artist: undefined })}>
              <span>Künstler gewählt</span>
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
            icon={<Disc3Icon />}
            title={hasFilters ? 'Keine Treffer für deine Suche' : 'Keine Releases in der Bibliothek'}
            description={
              hasFilters
                ? q
                  ? `Keine Releases für „${q}“ gefunden.`
                  : 'Keine Releases mit den ausgewählten Filtern gefunden.'
                : genre || genreMissing
                  ? 'Kein Künstler entspricht dem ausgewählten Genre.'
                  : 'Lade Musik über Discover herunter.'
            }
            action={
              hasFilters ? (
                <Button variant="secondary" size="sm" onClick={resetFilters}>
                  Filter zurücksetzen
                </Button>
              ) : undefined
            }
          />
        </Panel>
      ) : (
        <VirtualList<LibraryRelease>
          list={list}
          snapshot={snapshot}
          listKey={listKey}
          opening={opening}
          columns={columns}
          gap={GAP}
          probe={{ node: <ReleaseCardProbe />, estimate: estimateReleaseCard }}
          label={q ? `Releases für „${q}“` : `Releases der Bibliothek${total ? `, ${formatNumber(total)}` : ''}`}
          noun={['Release', 'Releases']}
          refreshToken={refreshToken}
          itemClassName="rounded-2xl focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
          renderItem={(release) => <ReleaseCard release={release} isLocal />}
          renderPlaceholder={(_index, state, retry) => <CardPlaceholder shape="square" state={state} retry={retry} />}
          onActivate={(_release, _index, element) => element.querySelector<HTMLAnchorElement>('a[href]')?.click()}
        />
      )}
    </div>
  )
}
