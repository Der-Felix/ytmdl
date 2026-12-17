import { useMemo } from 'react'
import { UserIcon } from 'lucide-react'

import { ArtistCardProbe, CardPlaceholder, estimateArtistCard } from '@/components/library/CardPlaceholders'
import { FilterChip, SortSelect } from '@/components/library/FilterControls'
import { defaultOrder } from '@/lib/library-filters'
import type { LibraryFilters, UpdateLibraryUrl } from '@/lib/library-filters'
import { useGridColumns } from '@/components/library/list-layout'
import { VirtualList } from '@/components/library/VirtualList'
import { ArtistCard } from '@/components/music/ArtistCard'
import { Button } from '@/components/ui/button'
import { Panel } from '@/components/ui/panel'
import { EmptyState, ErrorState } from '@/components/ui/state-view'
import { useWindowedList } from '@/hooks/useWindowedList'
import { artistListParams, libraryListIndex, libraryListWindow } from '@/lib/api/library'
import type { ListPosition } from '@/lib/library-positions'
import { formatNumber, pluralize } from '@/lib/utils/format'
import type { WindowRequest } from '@/lib/windowed-list'
import type { LibraryArtist } from '@/types/api'

/** Space between cards, as gap-4 in the grids elsewhere. */
const GAP = 16

interface LibraryArtistsListProps {
  filters: LibraryFilters
  updateUrl: UpdateLibraryUrl
  listKey: string
  opening: ListPosition | null
  refreshToken: number
}

/** The library's artists as one long grid of cards, A to Z with the letter bar. */
export function LibraryArtistsList({ filters, updateUrl, listKey, opening, refreshToken }: LibraryArtistsListProps) {
  const { q, genre, genreMissing } = filters
  const sort = filters.sort || 'name'
  const order = filters.order || defaultOrder(sort)
  const hasFilters = Boolean(q || genre || genreMissing)

  const params = useMemo(
    () => artistListParams({ genre, genreMissing, q, sort, order }),
    [genre, genreMissing, q, sort, order],
  )
  const source = useMemo(
    () => ({
      loadIndex: (signal: AbortSignal) => libraryListIndex('artists', params, signal),
      loadWindow: (request: WindowRequest) =>
        libraryListWindow<LibraryArtist>('artists', params, {
          after: request.after,
          offset: request.offset,
          limit: request.limit,
          signal: request.signal,
        }),
    }),
    [params],
  )
  const { list, snapshot } = useWindowedList<LibraryArtist>(listKey, source, { initialRow: opening?.item })
  const total = snapshot.index?.total ?? snapshot.count
  const columns = useGridColumns()

  const resetFilters = () => updateUrl({ q: undefined, genre: undefined, genre_missing: undefined })

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between group-data-[filters-open=false]/library:max-lg:hidden gap-2 text-xs">
        {q ? (
          <div className="flex items-center gap-2">
            <FilterChip removeLabel="Suchbegriff entfernen" onRemove={() => updateUrl({ q: undefined })}>
              <span>Suche: „{q}“</span>
            </FilterChip>
            <Button
              variant="ghost"
              size="sm"
              className="h-6 text-xs text-muted-foreground hover:text-accent-foreground px-1.5"
              onClick={resetFilters}
            >
              Filter zurücksetzen
            </Button>
          </div>
        ) : (
          <div />
        )}

        <div className="flex flex-wrap items-center gap-3">
          {snapshot.index && (
            <span role="status" className="figures text-muted-foreground">
              {pluralize(total, 'Künstler', 'Künstler')}
            </span>
          )}
          <SortSelect value={sort} onChange={(value) => updateUrl({ sort: value, order: undefined })}>
            <option value="name">Name (A–Z)</option>
            <option value="recent">Zuletzt hinzugefügt</option>
            <option value="release_count">Anzahl Releases</option>
          </SortSelect>
        </div>
      </div>

      {snapshot.indexError && total === 0 ? (
        <Panel>
          <ErrorState error={snapshot.indexError} onRetry={() => list?.retry()} />
        </Panel>
      ) : !snapshot.loading && total === 0 ? (
        <Panel>
          <EmptyState
            icon={<UserIcon />}
            title={hasFilters ? 'Keine Künstler für diese Filter' : 'Keine Künstler in der Bibliothek'}
            description={
              q
                ? `Keine Künstler für „${q}“ gefunden.`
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
        <VirtualList<LibraryArtist>
          list={list}
          snapshot={snapshot}
          listKey={listKey}
          opening={opening}
          columns={columns}
          gap={GAP}
          probe={{ node: <ArtistCardProbe />, estimate: estimateArtistCard }}
          label={q ? `Künstler für „${q}“` : `Künstler der Bibliothek${total ? `, ${formatNumber(total)}` : ''}`}
          noun={['Künstler', 'Künstler']}
          refreshToken={refreshToken}
          itemClassName="rounded-2xl focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
          renderItem={(artist) => <ArtistCard artist={artist} isLocal />}
          renderPlaceholder={(_index, state, retry) => <CardPlaceholder shape="circle" state={state} retry={retry} />}
          onActivate={(_artist, _index, element) => element.querySelector<HTMLAnchorElement>('a[href]')?.click()}
        />
      )}
    </div>
  )
}
