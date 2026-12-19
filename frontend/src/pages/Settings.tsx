import { useEffect, useState } from 'react'
import {
  CheckCircle2Icon,
  ClockIcon,
  GaugeIcon,
  HardDriveIcon,
  InfoIcon,
  LayersIcon,
  RadioIcon,
  SaveIcon,
  ServerCogIcon,
  UsersIcon,
  XCircleIcon,
  ZapIcon,
} from 'lucide-react'

import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { Input } from '@/components/ui/input'
import { Panel, PanelHeader } from '@/components/ui/panel'
import {
  EmptyState,
  ErrorState,
  ListSkeleton,
  LoadingRegion,
} from '@/components/ui/state-view'
import { useAsync } from '@/hooks/useAsync'
import {
  getHealth,
  getSettings,
  listProviders,
  updateSettings,
} from '@/lib/api/settings'
import { getStorageStatus } from '@/lib/api/storage'
import { StoragePanel } from '@/components/storage/StoragePanel'
import { MediaSessionsPanel } from '@/components/settings/MediaSessionsPanel'
import { getUpdateStatus } from '@/lib/api/system'
import { UpdatePanel } from '@/components/system/UpdatePanel'
import { errorMessage, isAbortError } from '@/lib/api/client'
import { formatNumber } from '@/lib/utils/format'
import { cn } from '@/lib/utils'
import type {
  Health,
  JobPriority,
  ProviderInfo,
  ReleaseFilter,
  Settings as SettingsModel,
} from '@/types/api'

interface SettingsTab {
  id: 'general' | 'downloads' | 'storage' | 'providers'
  label: string
  hash: string
  icon: React.ComponentType<{ className?: string }>
}

/** Highest limit of waiting jobs per user the server accepts (jobs.MaxWaitingJobsLimit). */
const MAX_WAITING_JOBS_LIMIT = 1000

const SETTINGS_TABS: SettingsTab[] = [
  {
    id: 'general',
    label: 'Allgemein',
    hash: '#health',
    icon: ServerCogIcon,
  },
  {
    id: 'downloads',
    label: 'Downloads',
    hash: '#downloads',
    icon: ZapIcon,
  },
  {
    id: 'storage',
    label: 'Speicher',
    hash: '#storage',
    icon: HardDriveIcon,
  },
  {
    id: 'providers',
    label: 'Provider',
    hash: '#providers',
    icon: RadioIcon,
  },
]

function getTabFromHash(hash: string): SettingsTab['id'] {
  switch (hash) {
    case '#downloads':
      return 'downloads'
    case '#storage':
      return 'storage'
    case '#media-sessions':
    case '#sources':
    case '#providers':
      return 'providers'
    case '#health':
    case '#updates':
    case '#startup':
    case '#general':
    default:
      return 'general'
  }
}

function useHash(): string {
  const [hash, setHash] = useState(() =>
    typeof window !== 'undefined' ? window.location.hash : '',
  )

  useEffect(() => {
    const handleHashChange = () => {
      setHash(window.location.hash)
    }

    window.addEventListener('hashchange', handleHashChange)
    window.addEventListener('popstate', handleHashChange)

    return () => {
      window.removeEventListener('hashchange', handleHashChange)
      window.removeEventListener('popstate', handleHashChange)
    }
  }, [])

  return hash
}

function Settings() {
  const currentHash = useHash()
  const activeTab = getTabFromHash(currentHash)

  const health = useAsync((signal) => getHealth({ signal }), [])
  const updateStatus = useAsync((signal) => getUpdateStatus(signal), [])
  const storageStatus = useAsync((signal) => getStorageStatus(signal), [])
  const providers = useAsync((signal) => listProviders(signal), [])
  const settings = useAsync((signal) => getSettings(signal), [])

  const handleTabClick = (tabHash: string) => {
    if (typeof window !== 'undefined') {
      window.location.assign(tabHash)
      window.dispatchEvent(new Event('hashchange'))
    }
  }

  useEffect(() => {
    if (!currentHash) return
    const id = currentHash.replace(/^#/, '')
    if (!id) return
    const el = document.getElementById(id)
    if (el) {
      el.scrollIntoView({ behavior: 'smooth' })
    }
  }, [currentHash, activeTab])

  return (
    <div className="space-y-8">
      <header className="space-y-1.5">
        <h1 className="font-heading text-2xl font-semibold tracking-tight text-foreground sm:text-3xl">
          Servereinstellungen
        </h1>
        <p className="text-sm text-muted-foreground">
          Konfiguration, Diagnose und Dienste verwalten.
        </p>
      </header>

      {/* Local Tabs Navigation */}
      <nav
        aria-label="Einstellungsbereiche"
        className="flex items-center gap-2 overflow-x-auto border-b border-border px-1 py-1 pb-3 scrollbar-none"
      >
        {SETTINGS_TABS.map((tab) => {
          const isActive = activeTab === tab.id
          const Icon = tab.icon
          return (
            <Button
              key={tab.id}
              variant={isActive ? 'default' : 'ghost'}
              size="sm"
              className={cn('text-sm font-medium gap-2', !isActive && 'text-muted-foreground')}
              onClick={() => handleTabClick(tab.hash)}
              aria-current={isActive ? 'page' : undefined}
            >
              <Icon aria-hidden className="size-4" />
              {tab.label}
            </Button>
          )
        })}
      </nav>

      {activeTab === 'general' && (
        <div className="space-y-8">
          <section id="health" aria-labelledby="health-heading" className="space-y-3 scroll-mt-24">
            <PanelHeader
              title={<span id="health-heading">Systemdiagnose</span>}
              description="Backend, Datenbank und die externen Werkzeuge."
            />

            {health.state.status === 'loading' && (
              <LoadingRegion label="Systemstatus wird geladen">
                <ListSkeleton rows={2} />
              </LoadingRegion>
            )}
            {health.state.status === 'error' && (
              <Panel>
                <ErrorState error={health.state.error} onRetry={health.reload} />
              </Panel>
            )}
            {health.state.status === 'success' && (
              <HealthPanel health={health.state.data} onReload={health.reload} />
            )}
          </section>

          <section id="updates" aria-labelledby="updates-heading" className="space-y-3 scroll-mt-24">
            <PanelHeader
              title={<span id="updates-heading">System & Updates</span>}
              description="Versionsprüfung und offizielle GitHub-Releases."
            />

            {updateStatus.state.status === 'loading' && (
              <LoadingRegion label="Update-Status wird geladen">
                <ListSkeleton rows={2} />
              </LoadingRegion>
            )}
            {updateStatus.state.status === 'error' && (
              <Panel>
                <ErrorState error={updateStatus.state.error} onRetry={updateStatus.reload} />
              </Panel>
            )}
            {updateStatus.state.status === 'success' && (
              <UpdatePanel
                initialData={updateStatus.state.data}
                onReload={updateStatus.reload}
              />
            )}
          </section>

          {settings.state.status === 'loading' && (
            <LoadingRegion label="Serverkonfiguration wird geladen">
              <ListSkeleton rows={2} />
            </LoadingRegion>
          )}
          {settings.state.status === 'error' && (
            <Panel>
              <ErrorState error={settings.state.error} onRetry={settings.reload} />
            </Panel>
          )}
          {settings.state.status === 'success' && (
            <section id="startup" aria-labelledby="startup-heading" className="space-y-3 scroll-mt-24">
              <StartupSettings settings={settings.state.data} />
            </section>
          )}
        </div>
      )}

      {activeTab === 'storage' && (
        <section id="storage" aria-labelledby="storage-heading" className="space-y-3 scroll-mt-24">
          <PanelHeader
            title={<span id="storage-heading">Speicher & Netzwerk-Storage</span>}
            description="Storage Identity Guard, Mount-Status, Staging und Download-Steuerung."
          />

          {storageStatus.state.status === 'loading' && (
            <LoadingRegion label="Speicherstatus wird geladen">
              <ListSkeleton rows={2} />
            </LoadingRegion>
          )}
          {storageStatus.state.status === 'error' && (
            <Panel>
              <ErrorState error={storageStatus.state.error} onRetry={storageStatus.reload} />
            </Panel>
          )}
          {storageStatus.state.status === 'success' && (
            <StoragePanel
              initialData={storageStatus.state.data}
              onReload={storageStatus.reload}
            />
          )}
        </section>
      )}

      {activeTab === 'downloads' && (
        <section id="downloads" aria-labelledby="downloads-automation-heading" className="space-y-3 scroll-mt-24">
          <PanelHeader
            title={<span id="downloads-automation-heading">Downloads und Automatisierung</span>}
            description="Worker-Pool, Bandbreitenbegrenzung, Download-Zeitfenster und Abo-Vorgaben."
          />

          {settings.state.status === 'loading' && (
            <LoadingRegion label="Einstellungen werden geladen">
              <ListSkeleton rows={4} />
            </LoadingRegion>
          )}
          {settings.state.status === 'error' && (
            <Panel>
              <ErrorState error={settings.state.error} onRetry={settings.reload} />
            </Panel>
          )}
          {settings.state.status === 'success' && (
            <SettingsForm
              initialSettings={settings.state.data}
              onSaved={settings.reload}
            />
          )}
        </section>
      )}

      {activeTab === 'providers' && (
        <div className="space-y-8">
          <section id="media-sessions" aria-labelledby="media-sessions-heading" className="space-y-3 scroll-mt-24">
            <PanelHeader
              title={<span id="media-sessions-heading">Medienquellen & Sessions</span>}
              description="YouTube-Sessions für authentifizierten und unterbrechungsfreien Medienzugriff."
            />
            <MediaSessionsPanel />
          </section>

          <section id="providers" aria-labelledby="providers-heading" className="space-y-3 scroll-mt-24">
            <PanelHeader
              title={<span id="providers-heading">Provider</span>}
              description="Woher Metadaten kommen und woher die Audioquellen."
            />

            {providers.state.status === 'loading' && (
              <LoadingRegion label="Provider werden geladen">
                <ListSkeleton rows={2} />
              </LoadingRegion>
            )}
            {providers.state.status === 'error' && (
              <Panel>
                <ErrorState error={providers.state.error} onRetry={providers.reload} />
              </Panel>
            )}
            {providers.state.status === 'success' && (
              <ProvidersPanel
                providers={providers.state.data}
                configuredMetadataProvider={
                  settings.state.status === 'success'
                    ? settings.state.data.default_metadata_provider
                    : undefined
                }
              />
            )}
          </section>
        </div>
      )}
    </div>
  )
}

function SettingsForm({
  initialSettings,
  onSaved,
}: {
  initialSettings: SettingsModel
  onSaved: () => void
}) {
  const [skipExisting, setSkipExisting] = useState(initialSettings.skip_existing)
  const [embedCover, setEmbedCover] = useState(initialSettings.embed_cover)
  const [writeCoverFile, setWriteCoverFile] = useState(initialSettings.write_cover_file)
  const [lyricsEnabled, setLyricsEnabled] = useState(initialSettings.lyrics_enabled)
  const [lyricsWriteSidecar, setLyricsWriteSidecar] = useState(initialSettings.lyrics_write_sidecar)
  const [lyricsGeniusEnabled, setLyricsGeniusEnabled] = useState(initialSettings.lyrics_genius_enabled || false)

  // Automation & Queue hot-reload settings
  const [maxWorkers, setMaxWorkers] = useState<number>(initialSettings.max_workers || 2)
  // An older backend without the field runs a fixed worker count.
  const initialAutoWorkers = initialSettings.auto_workers ?? false
  const [autoWorkers, setAutoWorkers] = useState<boolean>(initialAutoWorkers)
  // Absent on backends before schema 26, which have no such limit.
  const initialWaitingLimit = initialSettings.max_waiting_jobs_per_user
  const [waitingLimit, setWaitingLimit] = useState<string>(
    initialWaitingLimit === undefined ? '' : String(initialWaitingLimit),
  )
  const waitingLimitValue = Number(waitingLimit)
  const waitingLimitValid =
    initialWaitingLimit === undefined ||
    (waitingLimit.trim() !== '' &&
      Number.isInteger(waitingLimitValue) &&
      waitingLimitValue >= 0 &&
      waitingLimitValue <= MAX_WAITING_JOBS_LIMIT)
  const waitingLimitChanged =
    initialWaitingLimit !== undefined && waitingLimitValid && waitingLimitValue !== initialWaitingLimit
  const [rateLimit, setRateLimit] = useState<string>(initialSettings.rate_limit || '')
  const [scheduleEnabled, setScheduleEnabled] = useState<boolean>(
    initialSettings.schedule_enabled || false,
  )
  const [scheduleStart, setScheduleStart] = useState<string>(
    initialSettings.schedule_start || '23:00',
  )
  const [scheduleEnd, setScheduleEnd] = useState<string>(
    initialSettings.schedule_end || '06:00',
  )
  const [scheduleTimezone, setScheduleTimezone] = useState<string>(
    initialSettings.schedule_timezone || '',
  )

  // Subscription defaults
  const [subAutoDownload, setSubAutoDownload] = useState<boolean>(
    initialSettings.subscription_default_auto_download || false,
  )
  const [subPriority, setSubPriority] = useState<JobPriority>(
    initialSettings.subscription_default_priority || 'low',
  )
  const [subFilter, setSubFilter] = useState<ReleaseFilter>(
    initialSettings.subscription_default_release_filter || {
      albums: true,
      singles: true,
      eps: true,
      live: true,
      compilations: true,
      remixes: true,
    },
  )

  // Applies to every subscription without its own choice, not only to new ones.
  const initialSubAppearances = initialSettings.subscription_include_appearances ?? true
  const [subAppearances, setSubAppearances] = useState<boolean>(initialSubAppearances)

  // Applies to new downloads only; an older backend without the field counts as on.
  const initialCompleteReleases = initialSettings.complete_releases ?? true
  const [completeReleases, setCompleteReleases] = useState<boolean>(initialCompleteReleases)

  const [saving, setSaving] = useState(false)
  const [saved, setSaved] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const isDirty =
    skipExisting !== initialSettings.skip_existing ||
    embedCover !== initialSettings.embed_cover ||
    writeCoverFile !== initialSettings.write_cover_file ||
    lyricsEnabled !== initialSettings.lyrics_enabled ||
    lyricsWriteSidecar !== initialSettings.lyrics_write_sidecar ||
    lyricsGeniusEnabled !== (initialSettings.lyrics_genius_enabled || false) ||
    maxWorkers !== (initialSettings.max_workers || 2) ||
    autoWorkers !== initialAutoWorkers ||
    waitingLimitChanged ||
    rateLimit !== (initialSettings.rate_limit || '') ||
    scheduleEnabled !== (initialSettings.schedule_enabled || false) ||
    scheduleStart !== (initialSettings.schedule_start || '23:00') ||
    scheduleEnd !== (initialSettings.schedule_end || '06:00') ||
    scheduleTimezone !== (initialSettings.schedule_timezone || '') ||
    subAutoDownload !== (initialSettings.subscription_default_auto_download || false) ||
    subPriority !== (initialSettings.subscription_default_priority || 'low') ||
    subAppearances !== initialSubAppearances ||
    completeReleases !== initialCompleteReleases ||
    JSON.stringify(subFilter) !==
      JSON.stringify(
        initialSettings.subscription_default_release_filter || {
          albums: true,
          singles: true,
          eps: true,
          live: true,
          compilations: true,
          remixes: true,
        },
      )

  async function handleSave() {
    if (!isDirty || saving || !waitingLimitValid) return
    setSaving(true)
    setError(null)
    setSaved(false)

    try {
      await updateSettings({
        ...(skipExisting !== initialSettings.skip_existing && { skip_existing: skipExisting }),
        ...(embedCover !== initialSettings.embed_cover && { embed_cover: embedCover }),
        ...(writeCoverFile !== initialSettings.write_cover_file && {
          write_cover_file: writeCoverFile,
        }),
        ...(lyricsEnabled !== initialSettings.lyrics_enabled && {
          lyrics_enabled: lyricsEnabled,
        }),
        ...(lyricsWriteSidecar !== initialSettings.lyrics_write_sidecar && {
          lyrics_write_sidecar: lyricsWriteSidecar,
        }),
        ...(lyricsGeniusEnabled !== (initialSettings.lyrics_genius_enabled || false) && {
          lyrics_genius_enabled: lyricsGeniusEnabled,
        }),
        ...(maxWorkers !== initialSettings.max_workers && { max_workers: maxWorkers }),
        ...(autoWorkers !== initialAutoWorkers && { auto_workers: autoWorkers }),
        ...(waitingLimitChanged && { max_waiting_jobs_per_user: waitingLimitValue }),
        ...(rateLimit !== (initialSettings.rate_limit || '') && { rate_limit: rateLimit }),
        ...(scheduleEnabled !== initialSettings.schedule_enabled && {
          schedule_enabled: scheduleEnabled,
        }),
        ...(scheduleStart !== (initialSettings.schedule_start || '23:00') && {
          schedule_start: scheduleStart,
        }),
        ...(scheduleEnd !== (initialSettings.schedule_end || '06:00') && {
          schedule_end: scheduleEnd,
        }),
        ...(scheduleTimezone !== (initialSettings.schedule_timezone || '') && {
          schedule_timezone: scheduleTimezone,
        }),
        ...(subAutoDownload !== initialSettings.subscription_default_auto_download && {
          subscription_default_auto_download: subAutoDownload,
        }),
        ...(subPriority !== initialSettings.subscription_default_priority && {
          subscription_default_priority: subPriority,
        }),
        ...(JSON.stringify(subFilter) !==
          JSON.stringify(initialSettings.subscription_default_release_filter) && {
          subscription_default_release_filter: subFilter,
        }),
        ...(subAppearances !== initialSubAppearances && {
          subscription_include_appearances: subAppearances,
        }),
        ...(completeReleases !== initialCompleteReleases && {
          complete_releases: completeReleases,
        }),
      })
      setSaved(true)
      onSaved()
      window.setTimeout(() => setSaved(false), 3000)
    } catch (caught) {
      if (!isAbortError(caught)) setError(errorMessage(caught))
    } finally {
      setSaving(false)
    }
  }

  return (
    <Panel className="space-y-6 p-4 sm:p-6">
      {/* 1. Worker Pool & Bandwidth */}
      <div className="space-y-4">
        <h3 className="text-sm font-semibold text-foreground flex items-center gap-2">
          <GaugeIcon className="size-4 text-primary" />
          Worker & Bandbreitenbegrenzung
        </h3>
        <div className="grid gap-4 sm:grid-cols-2">
          <div className="space-y-1.5">
            <label htmlFor="max-workers" className="text-xs font-medium text-foreground">
              Parallele Verarbeitung
            </label>
            <select
              id="max-workers"
              value={autoWorkers ? 'auto' : String(maxWorkers)}
              onChange={(e) => {
                if (e.target.value === 'auto') {
                  setAutoWorkers(true)
                } else {
                  setAutoWorkers(false)
                  setMaxWorkers(Number(e.target.value))
                }
              }}
              className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm text-foreground focus-ring"
            >
              {initialSettings.auto_workers !== undefined && (
                <option value="auto">Automatisch nach Kapazität</option>
              )}
              {Array.from({ length: 16 }, (_, i) => i + 1).map((n) => (
                <option key={n} value={n}>
                  {n} Worker{n === 1 ? ' (schonend)' : n === 2 ? ' (Standard)' : ''}
                </option>
              ))}
            </select>
            <p className="text-[0.6875rem] text-muted-foreground">
              {autoWorkers ? (
                <>
                  Mit eingerichteten Konten richtet sich die Zahl der Worker nach den gleichzeitig möglichen Downloads.
                  Im Automatikmodus sind es dann mindestens 2 und höchstens 16.
                  {initialAutoWorkers && initialSettings.effective_workers !== undefined && (
                    <>
                      {' '}
                      Aktuelles Limit:{' '}
                      <span className="font-medium text-foreground tabular-nums">
                        {initialSettings.effective_workers}
                      </span>
                      .
                    </>
                  )}
                </>
              ) : (
                <>
                  Die Einstellung gilt ohne Neustart für neu gestartete Downloads. Zusätzliche Worker warten bei Bedarf auf ein freies Konto.
                </>
              )}
            </p>
          </div>

          {initialWaitingLimit !== undefined && (
            <div className="space-y-1.5">
              <label htmlFor="max-waiting-jobs" className="text-xs font-medium text-foreground">
                Wartende Aufträge pro Benutzer
              </label>
              <Input
                id="max-waiting-jobs"
                type="number"
                inputMode="numeric"
                min={0}
                max={MAX_WAITING_JOBS_LIMIT}
                step={1}
                value={waitingLimit}
                onChange={(e) => setWaitingLimit(e.target.value)}
                aria-invalid={!waitingLimitValid}
                aria-describedby="max-waiting-jobs-hint"
                className="text-sm tabular-nums"
              />
              <p
                id="max-waiting-jobs-hint"
                className={cn(
                  'text-[0.6875rem]',
                  waitingLimitValid ? 'text-muted-foreground' : 'text-destructive',
                )}
              >
                {waitingLimitValid
                  ? 'Als wartend zählen offene Aufträge, die gerade nicht bearbeitet werden, und pausierte Aufträge. 0 = unbegrenzt. Administratoren sind ausgenommen.'
                  : `Eine ganze Zahl von 0 bis ${MAX_WAITING_JOBS_LIMIT} eingeben (0 = unbegrenzt).`}
              </p>
            </div>
          )}

          <div className="space-y-1.5">
            <label htmlFor="rate-limit" className="text-xs font-medium text-foreground">
              Bandbreite pro Titel
            </label>
            <div className="flex gap-2">
              <select
                id="rate-limit-preset"
                aria-label="Bandbreitenlimit wählen"
                value={
                  rateLimit === '' || ['1M', '2M', '5M', '10M', '25M'].includes(rateLimit)
                    ? rateLimit
                    : 'custom'
                }
                onChange={(e) => {
                  if (e.target.value !== 'custom') {
                    setRateLimit(e.target.value)
                  }
                }}
                className="min-w-0 rounded-lg border border-border bg-background px-3 py-2 text-sm text-foreground focus-ring"
              >
                <option value="">Unbegrenzt</option>
                <option value="1M">1 MB/s</option>
                <option value="2M">2 MB/s</option>
                <option value="5M">5 MB/s</option>
                <option value="10M">10 MB/s</option>
                <option value="25M">25 MB/s</option>
                <option value="custom">Benutzerdefiniert</option>
              </select>
              <Input
                id="rate-limit"
                value={rateLimit}
                onChange={(e) => setRateLimit(e.target.value.trim())}
                placeholder="z.B. 5M, 500K"
                className="min-w-0 flex-1 text-sm font-mono"
              />
            </div>
            <p className="text-[0.6875rem] text-muted-foreground">
              Das Limit gilt für jeden yt-dlp-Aufruf pro Titel (<code>--limit-rate</code>). Parallele Downloads können zusammen mehr Bandbreite nutzen.
            </p>
          </div>
        </div>
      </div>

      {/* 2. Download Schedule Window */}
      <div className="space-y-4 border-t border-border/40 pt-4">
        <h3 className="text-sm font-semibold text-foreground flex items-center gap-2">
          <ClockIcon className="size-4 text-primary" />
          Download-Zeitfenster
        </h3>
        <Switch
          checked={scheduleEnabled}
          onChange={setScheduleEnabled}
          label="Downloads nur im Zeitfenster starten"
          description="Neue Downloads starten nur im gewählten Zeitraum. Bereits heruntergeladene Titel können auch außerhalb des Zeitfensters in die Bibliothek übernommen werden."
        />

        {scheduleEnabled && (
          <div className="grid gap-4 sm:grid-cols-3 pl-7">
            <div className="space-y-1.5">
              <label htmlFor="sched-start" className="text-xs font-medium text-foreground">
                Startzeit (inklusive)
              </label>
              <Input
                id="sched-start"
                type="time"
                value={scheduleStart}
                onChange={(e) => setScheduleStart(e.target.value)}
                className="text-sm"
              />
            </div>
            <div className="space-y-1.5">
              <label htmlFor="sched-end" className="text-xs font-medium text-foreground">
                Endzeit (exklusive)
              </label>
              <Input
                id="sched-end"
                type="time"
                value={scheduleEnd}
                onChange={(e) => setScheduleEnd(e.target.value)}
                className="text-sm"
              />
            </div>
            <div className="space-y-1.5">
              <label htmlFor="sched-tz" className="text-xs font-medium text-foreground">
                Zeitzone (optional)
              </label>
              <Input
                id="sched-tz"
                value={scheduleTimezone}
                onChange={(e) => setScheduleTimezone(e.target.value)}
                placeholder={initialSettings.server_timezone || 'Server-Zeitzone'}
                className="text-sm font-mono"
              />
            </div>
          </div>
        )}
      </div>

      {/* 3. Subscriptions: one setting for all, then the defaults for new ones */}
      <div className="space-y-4 border-t border-border/40 pt-4">
        <h3 className="text-sm font-semibold text-foreground flex items-center gap-2">
          <UsersIcon className="size-4 text-primary" />
          Abonnements
        </h3>
        <div className="space-y-3 pl-1">
          <Switch
            checked={subAppearances}
            onChange={setSubAppearances}
            label="Beteiligungen laden"
            description="Lädt bei Abos auch Alben anderer Künstler, an denen der abonnierte Künstler beteiligt ist. Gilt für alle Abos ohne eigene Einstellung."
          />

          <p className="px-2 pt-1 text-xs font-medium text-foreground">
            Standardwerte für neue Abonnements
          </p>
          <Switch
            checked={subAutoDownload}
            onChange={setSubAutoDownload}
            label="Automatische Downloads standardmäßig aktivieren"
            description="Neue Abonnements laden gefundene Neuerscheinungen direkt automatisch herunter."
          />

          <div className="space-y-1.5 sm:w-1/2">
            <label htmlFor="sub-default-priority" className="text-xs font-medium text-foreground">
              Standard-Priorität für Abonnements
            </label>
            <select
              id="sub-default-priority"
              value={subPriority}
              onChange={(e) => setSubPriority(e.target.value as JobPriority)}
              className="w-full rounded-lg border border-border bg-background px-3 py-2 text-sm text-foreground focus-ring"
            >
              <option value="low">Niedrig (empfohlen für Hintergrund-Abos)</option>
              <option value="normal">Normal</option>
              <option value="high">Hoch</option>
              <option value="very_high">Sehr hoch</option>
            </select>
          </div>

          <div className="space-y-2 pt-1">
            <span className="text-xs font-medium text-foreground">
              Standardmäßige Release-Filter:
            </span>
            <div className="grid grid-cols-2 sm:grid-cols-3 gap-2">
              <label className="flex items-center gap-2 text-xs text-muted-foreground cursor-pointer">
                <Checkbox
                  checked={subFilter.albums}
                  onCheckedChange={(c) =>
                    setSubFilter((prev) => ({ ...prev, albums: c === true }))
                  }
                />
                Alben
              </label>
              <label className="flex items-center gap-2 text-xs text-muted-foreground cursor-pointer">
                <Checkbox
                  checked={subFilter.singles}
                  onCheckedChange={(c) =>
                    setSubFilter((prev) => ({ ...prev, singles: c === true }))
                  }
                />
                Singles
              </label>
              <label className="flex items-center gap-2 text-xs text-muted-foreground cursor-pointer">
                <Checkbox
                  checked={subFilter.eps}
                  onCheckedChange={(c) =>
                    setSubFilter((prev) => ({ ...prev, eps: c === true }))
                  }
                />
                EPs
              </label>
              <label className="flex items-center gap-2 text-xs text-muted-foreground cursor-pointer">
                <Checkbox
                  checked={subFilter.live}
                  onCheckedChange={(c) =>
                    setSubFilter((prev) => ({ ...prev, live: c === true }))
                  }
                />
                Live
              </label>
              <label className="flex items-center gap-2 text-xs text-muted-foreground cursor-pointer">
                <Checkbox
                  checked={subFilter.compilations}
                  onCheckedChange={(c) =>
                    setSubFilter((prev) => ({ ...prev, compilations: c === true }))
                  }
                />
                Compilations
              </label>
              <label className="flex items-center gap-2 text-xs text-muted-foreground cursor-pointer">
                <Checkbox
                  checked={subFilter.remixes}
                  onCheckedChange={(c) =>
                    setSubFilter((prev) => ({ ...prev, remixes: c === true }))
                  }
                />
                Remixe
              </label>
            </div>
          </div>
        </div>
      </div>

      {/* 4. General Tagging & Metadata */}
      <div className="space-y-3 border-t border-border/40 pt-4">
        <h3 className="text-sm font-semibold text-foreground flex items-center gap-2">
          <LayersIcon className="size-4 text-primary" />
          Metadaten & Dateiverwaltung
        </h3>
        <div className="space-y-1">
          <Switch
            checked={skipExisting}
            onChange={setSkipExisting}
            label="Bereits vorhandene Titel überspringen"
            description="Titel, die schon in der Bibliothek liegen, werden nicht erneut geladen."
          />
          <Switch
            checked={completeReleases}
            onChange={setCompleteReleases}
            label="Alben vollständig halten"
            description="Ein Song, der auf mehreren Alben erscheint, wird in jeden Albumordner kopiert, damit Medienserver wie Plex vollständige Alben zeigen. Geladen wird nichts doppelt, die Kopien brauchen aber Speicherplatz; Ausschalten gilt nur für neue Aufträge und entfernt nichts."
          />
          <Switch
            checked={embedCover}
            onChange={setEmbedCover}
            label="Cover in Audiodatei einbetten"
            description="Bettet das Album-Cover in die Metadaten der heruntergeladenen Audiodatei ein."
          />
          <Switch
            checked={writeCoverFile}
            onChange={setWriteCoverFile}
            label="cover.jpg im Albumverzeichnis speichern"
            description="Legt eine separate Bilddatei an, wie sie Medienserver wie Jellyfin oder Plex erwarten."
          />
          <Switch
            checked={lyricsEnabled}
            onChange={setLyricsEnabled}
            label="Songtexte automatisch suchen"
            description="Sucht bei LRCLIB und YouTube Music nach Songtexten mit und ohne Zeitmarken."
          />
          <Switch
            checked={lyricsWriteSidecar}
            onChange={setLyricsWriteSidecar}
            label="Songtexte als separate Datei speichern (.lrc / .txt)"
            description="Legt synchronisierte Songtexte (.lrc) oder Songtexte ohne Zeitmarken (.txt) neben die Audiodatei."
          />
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2 rounded-xl px-2 py-3 transition-colors hover:bg-muted">
            <div className="flex-1">
              <Switch
                checked={lyricsGeniusEnabled}
                onChange={setLyricsGeniusEnabled}
                label="Genius-Fallback"
                description="Nutzt Genius als zusätzliche Quelle für Songtexte ohne Zeitmarken."
              />
            </div>
            <div className="flex shrink-0 items-center pl-9 sm:pl-0 sm:pr-2">
              <Badge variant={initialSettings.genius_token_configured ? 'outline' : 'neutral'} className="text-[10px] tracking-wider">
                Token: {initialSettings.genius_token_configured ? 'Konfiguriert' : 'Nicht konfiguriert'}
              </Badge>
            </div>
          </div>
        </div>
      </div>

      {error && (
        <p
          role="alert"
          className="rounded-xl border border-destructive/20 bg-destructive/8 px-3.5 py-2.5 text-xs leading-relaxed text-destructive"
        >
          {error}
        </p>
      )}

      <div className="flex items-center justify-end gap-3 border-t border-border pt-4">
        <span role="status" className="text-xs text-success">
          {saved ? 'Gespeichert.' : ''}
        </span>
        <Button variant="default" onClick={handleSave} disabled={!isDirty || saving || !waitingLimitValid}>
          <SaveIcon />
          {saving ? 'Speichert …' : 'Speichern'}
        </Button>
      </div>
    </Panel>
  )
}

function Switch({
  checked,
  onChange,
  label,
  description,
}: {
  checked: boolean
  onChange: (value: boolean) => void
  label: string
  description: string
}) {
  return (
    <label className="flex cursor-pointer items-start gap-3 rounded-xl px-2 py-3 transition-colors hover:bg-muted">
      <Checkbox
        checked={checked}
        onCheckedChange={(value) => onChange(value === true)}
        className="mt-0.5"
      />
      <span className="space-y-1">
        <span className="block text-sm font-medium text-foreground">{label}</span>
        <span className="block text-xs leading-relaxed text-muted-foreground">
          {description}
        </span>
      </span>
    </label>
  )
}

function HealthPanel({ health, onReload }: { health: Health; onReload: () => void }) {
  const entries = Object.entries(health.checks).sort(([a], [b]) =>
    a.localeCompare(b),
  )
  const allOk = health.status === 'ok'

  return (
    <Panel className="space-y-4 p-4 sm:p-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-3">
          <Badge variant={allOk ? 'success' : health.status === 'degraded' ? 'warning' : 'destructive'}>
            {allOk
              ? 'Betriebsbereit'
              : health.status === 'degraded'
                ? 'Eingeschränkt'
                : 'Nicht betriebsbereit'}
          </Badge>
          {health.version && health.uptime_seconds !== undefined && (
            <span className="text-xs text-muted-foreground">
              Version {health.version} · seit{' '}
              {formatNumber(Math.round(health.uptime_seconds / 60))} Min.
            </span>
          )}
        </div>

        <Button variant="ghost" size="sm" onClick={onReload}>
          Erneut prüfen
        </Button>
      </div>

      <div className="grid gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
        {entries.map(([name, check]) => (
          <div
            key={name}
            className="flex items-center justify-between gap-3 rounded-xl border border-border bg-muted px-3.5 py-2.5 text-xs"
          >
            <span className="truncate font-medium text-foreground">{name}</span>
            <span
              className={cn(
                'flex shrink-0 items-center gap-1.5',
                check.ok ? 'text-success' : 'text-destructive',
              )}
            >
              {check.ok ? (
                <CheckCircle2Icon className="size-4" />
              ) : (
                <XCircleIcon className="size-4" />
              )}
              {check.ok ? 'OK' : 'Fehler'}
            </span>
          </div>
        ))}
      </div>

      {entries
        .filter(([, check]) => !check.ok && check.detail)
        .map(([name, check]) => (
          <p key={name} className="text-xs leading-relaxed text-warning">
            {name}: {check.detail}
          </p>
        ))}
    </Panel>
  )
}

function ProvidersPanel({
  providers,
  configuredMetadataProvider,
}: {
  providers: ProviderInfo[]
  configuredMetadataProvider?: string
}) {
  const metadata = providers.filter((p) => p.kind === 'metadata')
  const media = providers.filter((p) => p.kind === 'media')

  const configuredButMissing =
    configuredMetadataProvider &&
    !metadata.some(
      (p) => p.name === configuredMetadataProvider && p.available,
    )

  if (metadata.length === 0 && media.length === 0) {
    return (
      <Panel>
        <EmptyState
          icon={<RadioIcon />}
          title="Keine Provider gemeldet"
          description="Der Server hat keine Metadaten- oder Audioquellen zurückgegeben. Prüfe unter „Allgemein“ die Systemdiagnose und lade die Seite neu."
        />
      </Panel>
    )
  }

  return (
    <div className="space-y-4">
      <Panel className="space-y-4 p-4 sm:p-5">
        <h3 className="text-sm font-semibold text-foreground">Metadaten</h3>
        <ul className="grid gap-3 sm:grid-cols-2">
          {metadata.map((p) => (
            <li
              key={p.name}
              className="flex items-start justify-between gap-3 rounded-xl border border-border bg-muted p-3 text-xs"
            >
              <div className="space-y-1">
                <span className="font-medium text-foreground">{p.name}</span>
                {p.detail && (
                  <p className="text-muted-foreground">{p.detail}</p>
                )}
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                {p.default && <Badge variant="outline">Standard</Badge>}
                <Badge variant={p.available ? 'success' : 'destructive'}>
                  {p.available ? 'Aktiv' : 'Inaktiv'}
                </Badge>
              </div>
            </li>
          ))}
        </ul>
      </Panel>

      <Panel className="space-y-4 p-4 sm:p-5">
        <h3 className="text-sm font-semibold text-foreground">Audioquellen</h3>
        <ul className="grid gap-3 sm:grid-cols-2">
          {media.map((p) => (
            <li
              key={p.name}
              className="flex items-start justify-between gap-3 rounded-xl border border-border bg-muted p-3 text-xs"
            >
              <div className="space-y-1">
                <span className="font-medium text-foreground">{p.name}</span>
                {p.detail && (
                  <p className="text-muted-foreground">{p.detail}</p>
                )}
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                {p.default && <Badge variant="outline">Standard</Badge>}
                <Badge variant={p.available ? 'success' : 'destructive'}>
                  {p.available ? 'Aktiv' : 'Inaktiv'}
                </Badge>
              </div>

            </li>
          ))}
        </ul>
      </Panel>

      {configuredButMissing && (
        <Note>
          Als Standard-Metadatenprovider ist{' '}
          <strong className="text-foreground">{configuredMetadataProvider}</strong>{' '}
          konfiguriert, aber nicht verfügbar.
        </Note>
      )}
    </div>
  )
}

function StartupSettings({ settings }: { settings: SettingsModel }) {
  const rows: { label: string; value: string; note?: string; advanced?: boolean }[] = [
    { label: 'Bibliothekspfad', value: settings.library_path },
    {
      label: 'Matching-Schwelle',
      value: settings.match_min_score.toLocaleString('de-DE'),
      note: `Toleranz der Spieldauer: ${formatNumber(settings.match_duration_tolerance_ms)} ms`,
    },
    {
      label: 'Transcoding erlauben',
      value: settings.allow_transcode ? 'Ja' : 'Nein',
      advanced: true,
      note:
        'Erlaubt eine Neukodierung nur dann, wenn kein geeignetes natives Audioformat verfügbar ist. Bevorzugt wird immer der native Opus-Stream.',
    },
  ]

  return (
    <Panel className="space-y-4 p-4 sm:p-6">
      <PanelHeader
        title={<span id="startup-heading">Beim Start festgelegt</span>}
        description="Diese Werte stammen aus der Serverkonfiguration und lassen sich nur dort ändern."
      />

      <dl className="divide-y divide-border">
        {rows.map((row) => (
          <div key={row.label} className="space-y-1 py-3 first:pt-0 last:pb-0">
            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
              <dt className="flex items-center gap-2 text-sm text-foreground">
                {row.label}
                {row.advanced && <Badge variant="outline">Erweitert</Badge>}
              </dt>
              <dd className="font-mono text-xs text-muted-foreground">{row.value}</dd>
            </div>
            {row.note && (
              <p className="text-xs leading-relaxed text-muted-foreground">{row.note}</p>
            )}
          </div>
        ))}
      </dl>
    </Panel>
  )
}

function Note({ children }: { children: React.ReactNode }) {
  return (
    <p className="flex items-start gap-2.5 rounded-xl border border-border bg-muted px-3.5 py-3 text-xs leading-relaxed text-muted-foreground">
      <InfoIcon className="mt-0.5 size-3.5 shrink-0" />
      <span>{children}</span>
    </p>
  )
}

export { Settings }
