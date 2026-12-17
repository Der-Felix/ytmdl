import { useCallback, useMemo, useRef, useState } from 'react'
import {
  AlertTriangleIcon,
  CheckCircle2Icon,
  ClockIcon,
  DownloadIcon,
  EllipsisIcon,
  Loader2Icon,
  PauseCircleIcon,
  PlayCircleIcon,
  RefreshCwIcon,
  Trash2Icon,
} from 'lucide-react'

import { ActiveWorkersCard } from '@/components/downloads/ActiveWorkersCard'
import { JobCard } from '@/components/downloads/JobCard'
import { NextUpCard } from '@/components/downloads/NextUpCard'
import { QueueSummaryCard } from '@/components/downloads/QueueSummaryCard'
import { Button, buttonVariants } from '@/components/ui/button'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'

import { Pagination } from '@/components/ui/pagination'
import { Panel } from '@/components/ui/panel'
import { Skeleton } from '@/components/ui/skeleton'
import {
  EmptyState,
  ErrorState,
  ListSkeleton,
  LoadingRegion,
} from '@/components/ui/state-view'
import { useAuth } from '@/hooks/useAuth'
import { useCurrentTracks, useJobs } from '@/hooks/useJobs'
import { useQueueSummary } from '@/hooks/useQueueSummary'
import { deleteJobHistory, isTerminal, section } from '@/lib/api/jobs'
import { errorMessage, isAbortError } from '@/lib/api/client'
import { Link, paths, useLocation, useNavigate } from '@/lib/router'
import { cn } from '@/lib/utils'
import { formatNumber, pluralize } from '@/lib/utils/format'
import type { JobPriority, QueueSummary } from '@/types/api'

type TabKey = 'all' | 'active' | 'queued' | 'paused' | 'done' | 'failed'

interface DownloadsPageProps {
  jobId?: string
}

const PAGE_SIZE = 20

function Downloads({ jobId }: DownloadsPageProps) {
  const { isAdmin } = useAuth()
  const [managing, setManaging] = useState(false)
  const [showDetails, setShowDetails] = useState(false)
  const { params } = useLocation()
  const navigate = useNavigate()

  const validViews: TabKey[] = ['all', 'active', 'queued', 'paused', 'done', 'failed']
  const rawView = params.get('view') as TabKey
  const activeTab: TabKey = validViews.includes(rawView) ? rawView : 'all'

  const parsedPage = parseInt(params.get('page') || '1', 10)
  const page = parsedPage > 0 ? parsedPage : 1

  const rawPriority = params.get('priority') as JobPriority | 'all'
  const priorityFilter: JobPriority | 'all' =
    rawPriority === 'very_high' || rawPriority === 'high' || rawPriority === 'normal' || rawPriority === 'low'
      ? rawPriority
      : 'all'

  const updateUrl = useCallback(
    (updates: { view?: TabKey; page?: number; priority?: JobPriority | 'all' }) => {
      const nextParams = new URLSearchParams(params.toString())
      if (updates.view !== undefined) {
        if (updates.view === 'all') nextParams.delete('view')
        else nextParams.set('view', updates.view)
      }
      if (updates.page !== undefined) {
        if (updates.page <= 1) nextParams.delete('page')
        else nextParams.set('page', updates.page.toString())
      }
      if (updates.priority !== undefined) {
        if (updates.priority === 'all') nextParams.delete('priority')
        else nextParams.set('priority', updates.priority)
      }
      const qs = nextParams.toString()
      navigate(qs ? `/downloads?${qs}` : '/downloads', { replace: true })
    },
    [params, navigate],
  )

  const queryPriority = priorityFilter === 'all' ? undefined : priorityFilter

  const { state, meta, reload, setJobs } = useJobs({
    id: jobId,
    view: activeTab,
    limit: PAGE_SIZE,
    offset: (page - 1) * PAGE_SIZE,
    priority: queryPriority,
  })

  const currentTracks = useCurrentTracks()
  const { state: summaryState, refreshing: summaryRefreshing, reload: reloadSummary } = useQueueSummary()

  const [cleanupOpen, setCleanupOpen] = useState(false)
  const [cleanupDays, setCleanupDays] = useState(30)
  const [cleanupPending, setCleanupPending] = useState(false)
  const [cleanupError, setCleanupError] = useState<string | null>(null)
  const [cleanupSuccess, setCleanupSuccess] = useState<string | null>(null)

  const rawJobs = state.status === 'success' ? state.data : null

  const lastKnownSummaryRef = useRef<QueueSummary | null>(null)
  if (summaryState.status === 'success' && summaryState.data) {
    lastKnownSummaryRef.current = summaryState.data
  }
  const summary = summaryState.data ?? lastKnownSummaryRef.current

  const counts = useMemo(() => {
    // Badges represent global database counts from QueueSummary.
    // When summary is unavailable or loading, avoid displaying misleading page-local slice counts (e.g. 20).
    return {
      all: summary?.total_jobs ?? (activeTab === 'all' && !jobId ? meta?.total : undefined),
      active: summary?.active_jobs,
      queued: summary?.queued_jobs,
      paused: summary?.paused_jobs,
      done: summary?.done_jobs,
      failed: summary?.failed_jobs,
    }
  }, [summary, meta?.total, activeTab, jobId])

  const isFiltered = activeTab !== 'all' || priorityFilter !== 'all'

  const filteredJobs = useMemo(() => {
    if (!rawJobs) return []
    if (jobId) {
      const match = rawJobs.filter((j) => j.id === jobId)
      if (match.length > 0) return match
    }

    if (activeTab === 'all') return rawJobs
    if (activeTab === 'paused') return rawJobs.filter((j) => j.paused && !isTerminal(j))
    return rawJobs.filter((j) => section(j) === activeTab)
  }, [rawJobs, activeTab, jobId])

  async function handleCleanup() {
    setCleanupPending(true)
    setCleanupError(null)
    setCleanupSuccess(null)
    try {
      const res = await deleteJobHistory(cleanupDays)
      setCleanupSuccess(
        `${pluralize(res.deleted_jobs, 'Job', 'Jobs')} und ${pluralize(
          res.deleted_items,
          'Track',
          'Tracks',
        )} erfolgreich aus dem Verlauf entfernt.`,
      )
      reload()
      setTimeout(() => {
        setCleanupOpen(false)
        setCleanupSuccess(null)
      }, 1800)
    } catch (err) {
      if (!isAbortError(err)) {
        setCleanupError(errorMessage(err))
      }
    } finally {
      setCleanupPending(false)
    }
  }

  const tabs: { key: TabKey; label: string; icon: React.ReactNode; count?: number }[] = [

    { key: 'all', label: 'Alle', icon: <DownloadIcon className="size-3.5" />, count: counts.all },
    { key: 'active', label: 'Aktiv', icon: <PlayCircleIcon className="size-3.5" />, count: counts.active },
    { key: 'queued', label: 'Warteschlange', icon: <ClockIcon className="size-3.5" />, count: counts.queued },
    { key: 'paused', label: 'Pausiert', icon: <PauseCircleIcon className="size-3.5" />, count: counts.paused },
    { key: 'done', label: 'Fertig', icon: <CheckCircle2Icon className="size-3.5" />, count: counts.done },
    { key: 'failed', label: 'Fehlgeschlagen', icon: <AlertTriangleIcon className="size-3.5" />, count: counts.failed },
  ]

  return (
    <div className="flex flex-col gap-3 lg:gap-6">
      <header className="flex flex-wrap items-center justify-between gap-2 sm:gap-4">
        <div className="space-y-1">
          <h1 className="font-heading text-2xl font-semibold tracking-tight text-foreground sm:text-3xl">
            Downloads
          </h1>
          <p className="hidden text-sm text-muted-foreground lg:block">
            Fortschritt verfolgen, Wartezeiten verstehen und fehlgeschlagene Tracks prüfen.
          </p>
        </div>

        <div className="ml-auto flex items-center gap-2">
          <Button
            variant="outline"
            size="sm"
            aria-label="Aktualisieren"
            className="max-lg:size-10 max-lg:p-0"
            onClick={() => {
              reload()
              reloadSummary()
            }}
            disabled={state.status === 'loading' || summaryRefreshing}
          >
            <RefreshCwIcon
              className={cn(
                'size-3.5',
                (state.status === 'loading' || summaryRefreshing) && 'animate-spin',
              )}
            />
            <span className="hidden lg:inline">Aktualisieren</span>
          </Button>
          {isAdmin && (
            <Button
              variant="outline"
              size="icon"
              className="lg:hidden"
              aria-label="Verwalten"
              aria-expanded={managing}
              aria-controls="download-management"
              onClick={() => setManaging(!managing)}
            >
              <EllipsisIcon />
            </Button>
          )}
        </div>
        {isAdmin && (
          <div
            id="download-management"
            className={cn('max-lg:w-full', !managing && 'hidden lg:block')}
          >
            <Button
              variant="outline"
              size="sm"
              onClick={() => setCleanupOpen(true)}
              title="Bereinigt alte Verlaufsdaten aus der Warteschlange"
            >
              <Trash2Icon className="size-3.5" />
              Verlauf bereinigen
            </Button>
          </div>
        )}
      </header>

      {/* Live Queue ETA and Worker Previews */}
      {summary && (
        <section aria-label="Warteschlangen-Status und Vorschau" className="flex flex-col gap-4">
          {summaryState.status === 'error' && (
            <div role="status" className="flex flex-col sm:flex-row sm:items-center justify-between gap-2.5 rounded-xl border border-warning/30 bg-warning/10 px-4 py-2.5 text-xs text-warning">
              <div className="flex items-start sm:items-center gap-2 min-w-0">
                <AlertTriangleIcon className="size-4 shrink-0 mt-0.5 sm:mt-0" />
                <span className="leading-relaxed">Hintergrundaktualisierung fehlgeschlagen — angezeigte Warteschlangendaten sind möglicherweise veraltet.</span>
              </div>
              <Button
                variant="ghost"
                size="sm"
                onClick={reloadSummary}
                className="h-7 self-start sm:self-auto shrink-0 text-xs text-warning hover:bg-warning/15 hover:text-foreground"
              >
                Erneut versuchen
              </Button>
            </div>
          )}
          <QueueSummaryCard
            summary={summary}
            canManage={isAdmin}
            onChanged={reloadSummary}
            expanded={showDetails}
            onToggleDetails={() => setShowDetails(!showDetails)}
          />

          {/* Side by side from xl; narrower, the card titles would wrap unevenly. */}
          <div id="queue-preview" className={cn('grid-cols-1 gap-4 xl:grid-cols-2', showDetails ? 'grid' : 'hidden lg:grid')}>
            <ActiveWorkersCard workers={summary.current} />
            <NextUpCard jobs={summary.next} />
          </div>
        </section>
      )}

      {!summary && summaryState.status === 'loading' && (
        <LoadingRegion label="Warteschlangen-Status wird geladen">
          <div className="space-y-4" aria-hidden>
            <Skeleton className="h-44 w-full rounded-xl" />
            <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
              <Skeleton className="h-40 w-full rounded-xl" />
              <Skeleton className="h-40 w-full rounded-xl" />
            </div>
          </div>
        </LoadingRegion>
      )}

      {!summary && summaryState.status === 'error' && (
        <Panel className="p-4 sm:p-5">
          <ErrorState error={summaryState.error} onRetry={reloadSummary} />
        </Panel>
      )}

      {/* Filter Toolbar */}
      <div className="flex flex-col gap-1.5 border-b border-border pb-2 sm:gap-3 sm:pb-3 lg:flex-row lg:items-center lg:justify-between">
        {/* Status Tabs */}
        <div role="group" aria-label="Status" className="flex flex-wrap items-center gap-1 sm:gap-1.5 sm:py-1">
          {tabs.map((tab) => {
            const isActive = activeTab === tab.key
            return (
              <button
                key={tab.key}
                type="button"
                aria-pressed={isActive}
                onClick={() => updateUrl({ view: tab.key, page: 1 })}
                className={cn(
                  // A fixed height: tabs with a count badge are no taller than those without.
                  'focus-ring flex h-9 items-center gap-1 rounded-lg px-2 text-xs font-medium transition-colors max-sm:[&>svg]:hidden sm:h-8 sm:gap-1.5 sm:px-3',
                  isActive
                    ? 'bg-primary text-primary-foreground shadow-sm'
                    : 'text-muted-foreground hover:bg-muted hover:text-foreground',
                )}
              >
                {tab.icon}
                <span>{tab.label}</span>
                {typeof tab.count === 'number' && tab.count > 0 && (
                  <span
                    className={cn(
                      'figures ml-0.5 rounded-full px-1.5 py-0.5 text-[0.6875rem] font-semibold',
                      isActive ? 'bg-primary-foreground/20 text-primary-foreground' : 'bg-muted text-muted-foreground',
                    )}
                  >
                    {formatNumber(tab.count)}
                  </span>
                )}
              </button>
            )
          })}
        </div>

        {/* Priority Filter */}
        <div className="flex items-center gap-2 sm:shrink-0">
          <label htmlFor="priority-filter" className="text-xs text-muted-foreground whitespace-nowrap">
            Priorität:
          </label>
          <select
            id="priority-filter"
            value={priorityFilter}
            onChange={(e) => updateUrl({ priority: e.target.value as JobPriority | 'all', page: 1 })}
            className="focus-ring min-w-0 rounded-lg border border-border bg-background px-2.5 py-1.5 text-xs text-foreground"
          >
            <option value="all">Alle Prioritäten</option>
            <option value="very_high">Sehr hoch</option>
            <option value="high">Hoch</option>
            <option value="normal">Normal</option>
            <option value="low">Niedrig</option>
          </select>
        </div>
      </div>

      {state.status === 'loading' && (
        <LoadingRegion label="Downloads werden geladen">
          <ListSkeleton rows={3} />
        </LoadingRegion>
      )}

      {state.status === 'error' && (
        <Panel>
          <ErrorState error={state.error} onRetry={reload} />
        </Panel>
      )}

      {state.status === 'success' && filteredJobs.length === 0 && (
        <Panel>
          <EmptyState
            icon={<DownloadIcon />}
            title={isFiltered ? 'Keine passenden Aufträge' : 'Keine Downloads vorhanden'}
            description={
              isFiltered
                ? `In dieser Ansicht (${tabs.find((tab) => tab.key === activeTab)?.label}${
                    priorityFilter !== 'all' ? ', mit dem gewählten Prioritätsfilter' : ''
                  }) gibt es keine Aufträge. Wähle eine andere Ansicht oder setze die Filter zurück.`
                : 'Über „Entdecken“ oder die Suche auf der Startseite startest du den ersten Download.'
            }
            action={
              isFiltered ? (
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => updateUrl({ view: 'all', priority: 'all', page: 1 })}
                >
                  Filter zurücksetzen
                </Button>
              ) : (
                <Link
                  href={paths.discover()}
                  className={buttonVariants({ variant: 'default', size: 'sm' })}
                >
                  Entdecken
                </Link>
              )
            }
          />
        </Panel>
      )}

      {state.status === 'success' && filteredJobs.length > 0 && (
        <div className="space-y-2 sm:space-y-4">
          {meta?.total !== undefined && (
            <p className="text-xs text-muted-foreground">{formatNumber(meta.total)} {meta.total === 1 ? 'Auftrag' : 'Aufträge'} in dieser Ansicht{meta.total > PAGE_SIZE ? ` · Seite ${formatNumber(page)}` : ''}</p>
          )}
          <div className="space-y-3">
            {filteredJobs.map((job) => (
              <JobCard
                key={job.id}
                job={job}
                currentTrack={currentTracks[job.id]}
                onUpdated={(updated) =>
                  setJobs((list) =>
                    list.map((j) => (j.id === updated.id ? updated : j)),
                  )
                }
                onCancelled={(cancelled) =>
                  setJobs((list) =>
                    list.map((j) => (j.id === cancelled.id ? cancelled : j)),
                  )
                }
              />
            ))}

          </div>

          {meta?.total && meta.total > PAGE_SIZE ? (
            <Pagination
              page={page}
              pageSize={PAGE_SIZE}
              total={meta.total}
              onPageChange={(p) => updateUrl({ page: p })}
            />
          ) : null}
        </div>
      )}

      {/* History Cleanup Dialog */}
      <Dialog open={cleanupOpen} onOpenChange={setCleanupOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Download-Verlauf bereinigen</DialogTitle>
            <DialogDescription>
              Löscht alte abgeschlossene und abgebrochene Download-Jobs aus der
              Datenbank.
            </DialogDescription>
          </DialogHeader>

          <div className="space-y-4 py-2 text-sm text-foreground">
            <div className="rounded-xl border border-border/60 bg-muted/30 p-3 text-xs leading-relaxed text-muted-foreground">
              <strong className="text-foreground">Sicherheitsgarantie:</strong>{' '}
              Ihre Musikbibliothek, Audiodateien, Metadaten und Cover bleiben zu 100%
              unberührt. Es werden ausschließlich Verlaufsdaten aus der Warteschlange
              entfernt.
            </div>

            <div className="space-y-2">
              <label htmlFor="cleanup-days" className="text-xs font-medium text-foreground">
                Jobs löschen, die älter sind als:
              </label>
              <select
                id="cleanup-days"
                value={cleanupDays}
                onChange={(e) => setCleanupDays(Number(e.target.value))}
                className="focus-ring w-full rounded-lg border border-border bg-background px-3 py-2 text-sm text-foreground"
              >
                <option value={7}>7 Tage</option>
                <option value={14}>14 Tage</option>
                <option value={30}>30 Tage (Standard)</option>
                <option value={60}>60 Tage</option>
                <option value={90}>90 Tage</option>
              </select>
            </div>

            {cleanupError && (
              <p role="alert" className="text-xs text-destructive">
                {cleanupError}
              </p>
            )}

            {cleanupSuccess && (
              <p role="status" className="text-xs text-success font-medium">
                {cleanupSuccess}
              </p>
            )}
          </div>

          <DialogFooter>
            <Button
              variant="ghost"
              disabled={cleanupPending}
              onClick={() => setCleanupOpen(false)}
            >
              Abbrechen
            </Button>
            <Button
              variant="destructive"
              onClick={handleCleanup}
              disabled={cleanupPending}
            >
              {cleanupPending && <Loader2Icon className="size-3.5 animate-spin" />}
              Jetzt bereinigen
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  )
}

export { Downloads }
