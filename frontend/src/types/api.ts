/**
 * The backend's wire format, transcribed from the Go source. Every type below
 * mirrors a struct in backend/internal; no field exists here that the backend
 * does not send.
 *
 *   Artist, Release, Track, File   internal/music
 *   Job, Item, Summary, Event      internal/jobs
 *   Subscription, SyncResult       internal/subscriptions
 *   ProviderInfo                   internal/provider/registry.go
 *   Settings, SettingsUpdate       internal/settings
 *   Health                         internal/api/handlers/handlers.go
 *   ErrorCode                      internal/apperr/errors.go
 */

/* ------------------------------------------------------------------ envelope */

/** Every successful answer carries its payload under "data". */
export interface Envelope<T> {
  data: T
  meta?: ListMeta
}

/** List answers add a meta block. */
export interface ListMeta {
  count: number
  total?: number
  limit?: number
  offset?: number
  /** Lists read by position: rows follow behind this page. */
  has_more?: boolean
  /** Lists read by position: the position of this page's last row. */
  next?: string
}

/** A group of names in a list sorted by a name: '#', 'A' to 'Z' or '…'. */
export interface ListLetter {
  letter: string
  /** Rows before the group. */
  start: number
  count: number
}

/** GET /library/index/{artists|releases|tracks}: the shape of a whole list. */
export interface ListIndex {
  total: number
  /** Distance between two positions, in rows. */
  step: number
  /** positions[i] is the position of row (i + 1) * step, counted from one. */
  positions: string[]
  /** Empty for lists not sorted by a name. */
  letters: ListLetter[]
}

/** The failure envelope. */
export interface ErrorEnvelope {
  error: {
    code: string
    message: string
    request_id?: string
  }
}

/* --------------------------------------------------------------- error codes */

/** The stable error codes from internal/apperr/errors.go. */
export const ERROR_CODES = [
  'PROVIDER_UNAVAILABLE',
  'PROVIDER_RATE_LIMITED',
  'PROVIDER_NOT_FOUND',
  'ARTIST_NOT_FOUND',
  'RELEASE_NOT_FOUND',
  'TRACK_NOT_FOUND',
  'MEDIA_AGE_RESTRICTED',
  'MEDIA_PREMIUM_REQUIRED',
  'MEDIA_UNAVAILABLE',
  'JOB_NOT_FOUND',
  'SUBSCRIPTION_NOT_FOUND',
  'MATCH_FAILED',
  'DOWNLOAD_FAILED',
  'INVALID_AUDIO',
  'TAGGING_FAILED',
  'ALREADY_EXISTS',
  'JOB_CANCELLED',
  'TRACK_TIMEOUT',
  'INVALID_REQUEST',
  'UNSUPPORTED_MEDIA_TYPE',
  'UNSUPPORTED_MEDIA_FORMAT',
  'TRANSFER_BUDGET_EXCEEDED',
  'TOOL_UNAVAILABLE',
  'UNAUTHENTICATED',
  'FORBIDDEN',
  'INVALID_CREDENTIALS',
  'USER_NOT_FOUND',
  'SESSION_NOT_FOUND',
  'LAST_ADMIN',
  'CSRF_INVALID',
  'RATE_LIMITED',
  'SETUP_REQUIRED',
  'SETUP_COMPLETED',
  'SETUP_TOKEN_INVALID',
  'SETUP_TOKEN_UNAVAILABLE',
  'SHUTTING_DOWN',
  'INTERNAL_ERROR',
  'STORAGE_UNAVAILABLE',
  'STORAGE_GUARD_MISMATCH',
  'STORAGE_READ_ONLY',
  'STORAGE_LOW_SPACE',
  'STAGING_LOW_SPACE',
  'MEDIA_VERIFY_FAILED',
] as const

export type ErrorCode = (typeof ERROR_CODES)[number]

/* --------------------------------------------------------------------- music */

export interface Artist {
  id: string
  name: string
  provider: string
  source_id: string
  source_url: string
  image_url?: string
  genres?: string[]
  popularity?: number
  /** Names the local cover for `libraryCover`; missing while it is not known. */
  cover_hash?: string
}

export const RELEASE_TYPES = [
  'album',
  'single',
  'ep',
  'live',
  'compilation',
  'remix',
] as const

export type ReleaseType = (typeof RELEASE_TYPES)[number]

export interface Release {
  id: string
  title: string
  artists: string[]
  album_artist: string
  release_type: ReleaseType
  year: number
  /**
   * The YouTube Music discography listing reports 0 here; the real count is
   * only known once the release itself is read. Treat 0 as "unknown" and show
   * nothing rather than a made-up number.
   */
  track_count: number
  cover_url?: string
  /** Names the local cover for `libraryCover`; missing while it is not known. */
  cover_hash?: string
  provider: string
  source_id: string
  source_url: string
  release_date?: string
}

export const LYRICS_STATES = [
  'unknown',
  'available_synced',
  'available_plain',
  'instrumental',
  'not_found',
] as const

export type LyricsState = (typeof LYRICS_STATES)[number]

export interface Track {
  id: string
  title: string
  artists: string[]
  album: string
  album_artist: string
  track_number: number
  track_total: number
  disc_number: number
  disc_total: number
  duration_ms: number
  year: number
  isrc?: string
  cover_url?: string
  /** Names the local cover for `libraryCover`; missing while it is not known. */
  cover_hash?: string
  /** Empty on library tracks: the catalogue listing does not select them. */
  source_provider: string
  source_id: string
  source_url: string
  release_id?: string
  release_type?: ReleaseType
  lyrics_state?: LyricsState
  lyrics_provider?: string
  lyrics_checked_at?: string
  compilation?: boolean
}

/** GET /releases/{id} answers with the release and its track list. */
export interface ReleaseDetail {
  release: Release
  tracks: Track[]
}

/* ------------------------------------------------------------------ resolve */

/** GET /resolve?url= — a pasted address turned into a provider identity. */
export interface ResolvedRef {
  kind: 'artist' | 'release' | 'track'
  provider: string
  id: string
  /** Set for a track whose release the address also named. */
  release_id?: string
}

/* ---------------------------------------------------------------------- jobs */

export const JOB_TYPES = ['artist', 'release', 'track'] as const
export type JobType = (typeof JOB_TYPES)[number]

export const JOB_STATUSES = [
  'queued',
  'resolving_artist',
  'resolving_releases',
  'resolving_tracks',
  'deduplicating',
  'matching',
  'downloading',
  'tagging',
  'finalizing',
  'retry_wait',
  'waiting_for_storage',
  'waiting_for_space',
  'completed',
  'failed',
  'cancelled',
] as const

export type JobStatus = (typeof JOB_STATUSES)[number]

export const TERMINAL_JOB_STATUSES: readonly JobStatus[] = [
  'completed',
  'failed',
  'cancelled',
]

export type ItemStatus =
  | 'pending'
  | 'matching'
  | 'downloading'
  | 'tagging'
  | 'finalizing'
  | 'retry_wait'
  | 'waiting_for_storage'
  | 'waiting_for_space'
  | 'completed'
  | 'failed'
  | 'skipped'
  | 'cancelled'

export interface ReleaseFilter {
  albums: boolean
  singles: boolean
  eps: boolean
  live: boolean
  compilations: boolean
  remixes: boolean
}

export const JOB_PRIORITIES = ['low', 'normal', 'high', 'very_high'] as const
export type JobPriority = (typeof JOB_PRIORITIES)[number]

export interface ReleaseAnnouncement {
  date: string
  source: string
  checked_at: string
}

export interface JobOptions {
  release_announcement?: ReleaseAnnouncement
  release_filter: ReleaseFilter
  skip_existing: boolean
  release_id?: string
  /**
   * A backfill job that never downloads: it only places copies of recordings
   * the library already holds into this release's folder.
   */
  copies_only?: boolean
}

export interface Job {
  id: string
  type: JobType
  status: JobStatus
  priority: JobPriority
  paused: boolean
  label: string
  metadata_provider: string
  media_provider: string
  target_id: string
  options: JobOptions
  total: number
  completed: number
  failed: number
  skipped: number
  error_code?: string
  error_message?: string
  created_at: string
  updated_at: string
  started_at?: string
  finished_at?: string
  /**
   * The signed-in user may pause, resume, reprioritise, retry or cancel the
   * job: their own job, or any job for an administrator. Absent on servers
   * before schema 26, which let every user change every job; treat as true.
   */
  can_manage?: boolean
  /** The signed-in user created the job. Absent on servers before schema 26. */
  own?: boolean
  /**
   * Display name of the creator, sent to administrators only. Absent for jobs
   * without an owner (subscriptions, older jobs) and for plain users.
   */
  created_by_name?: string
}

export interface JobItem {
  id: string
  job_id: string
  position: number
  status: ItemStatus
  track_id?: string
  track: Track
  label: string
  media_provider?: string
  media_id?: string
  media_url?: string
  match_score: number
  file_id?: string
  attempts: number
  max_attempts?: number
  next_retry_at?: string
  staging_relpath?: string
  staged_size?: number
  staged_sha256?: string
  error_code?: string
  error_message?: string
  created_at: string
  updated_at: string
  started_at?: string
  finished_at?: string
}

export interface JobSummary {
  total: number
  completed: number
  failed: number
  skipped: number
}

/** GET /jobs/{id} answers with the job, its items and the summary. */
export interface JobDetail {
  job: Job
  items: JobItem[]
  summary: JobSummary
}

export interface ActiveWorkerPreview {
  job_id: string
  item_id: string
  artist: string
  release: string
  track: string
  track_number: number
  phase: ItemStatus
  progress_percent: number
  started_at: string
}

export interface NextUpJob {
  job_id: string
  artist: string
  release: string
  open_tracks: number
  total_tracks: number
  cover_url?: string
}

export interface QueueSummary {
  total_jobs?: number
  active_jobs?: number
  queued_jobs?: number
  done_jobs?: number
  failed_jobs?: number
  active_items: number
  remaining_items: number
  paused_jobs: number
  retry_wait_items: number
  completed_last_hour: number
  throughput_items_per_hour: number
  eta_seconds: number | null
  eta_confidence: string
  eta_text: string
  total_relevant: number
  completed_relevant: number
  storage_healthy: boolean
  current: ActiveWorkerPreview[]
  next: NextUpJob[]
  /** Provider families paused after a block (bot challenge, rate limit). */
  provider_pauses?: ProviderPause[]
  /** Failed items a provider block cost; POST /jobs/retry-blocked requeues them. */
  blocked_failed_items?: number
}

export interface ProviderPause {
  provider: string
  reason_code: string
  phase: 'paused' | 'probe_ready' | 'probing'
  message: string
  resumes_at?: string
  since: string
  level: number
}

/* -------------------------------------------------------------------- events */

export const JOB_EVENT_TYPES = [
  'job.created',
  'job.status',
  'job.progress',
  'job.completed',
  'job.cancelled',
  'job.failed',
  'job.priority_changed',
  'job.paused',
  'job.resumed',
  'job.retried',
  'job.item',
] as const

export type JobEventType = (typeof JOB_EVENT_TYPES)[number]

/**
 * The subscription sync events. They travel on the same stream as the job
 * events: the backend publishes both through one broker, so a client that
 * already listens for download progress does not open a second connection.
 */
export const SUBSCRIPTION_EVENT_TYPES = [
  'subscription.sync.started',
  'subscription.sync.progress',
  'subscription.sync.completed',
  'subscription.sync.failed',
] as const

export type SubscriptionEventType = (typeof SUBSCRIPTION_EVENT_TYPES)[number]

/** Every message type the event stream can carry. */
export const STREAM_EVENT_TYPES = [
  ...JOB_EVENT_TYPES,
  ...SUBSCRIPTION_EVENT_TYPES,
] as const

export type StreamEventType = JobEventType | SubscriptionEventType

/**
 * One message on GET /events. Go omits zero values, so nearly every field is
 * optional — an event only carries what actually changed.
 */
export interface JobEvent {
  type: StreamEventType
  time: string
  job_id?: string
  /** Set on the subscription sync events; never on a job event. */
  subscription_id?: string
  status?: JobStatus
  label?: string
  priority?: JobPriority
  paused?: boolean
  item_id?: string
  item_status?: ItemStatus
  track?: string
  current?: number
  total?: number
  download_percent?: number
  match_score?: number
  error_code?: string | null
  error_message?: string | null
  summary?: JobSummary
}

/* ----------------------------------------------------------------- providers */

export interface ProviderInfo {
  name: string
  kind: 'metadata' | 'media'
  default: boolean
  available: boolean
  detail?: string
}

/* -------------------------------------------------------------------- health */

export interface HealthCheck {
  ok: boolean
  detail?: string
}

/**
 * GET /health. Signed in, every field is there. Without a session (an expired
 * one included) the server sends only status and checks.database, so version
 * and uptime_seconds may be missing.
 */
export interface Health {
  status: 'ok' | 'degraded' | 'unavailable'
  version?: string
  uptime_seconds?: number
  checks: Record<string, HealthCheck>
}

/* ------------------------------------------------------------------ settings */

export interface Settings {
  /* Changeable while the server runs. */
  skip_existing: boolean
  embed_cover: boolean
  write_cover_file: boolean
  lyrics_enabled: boolean
  lyrics_write_sidecar: boolean
  lyrics_genius_enabled: boolean
  genius_token_configured: boolean
  match_min_score: number

  /** Fixed worker count (1–16); with auto_workers only used while no media session is configured. */
  max_workers: number
  /**
   * The worker count follows the media sessions: one worker per download the
   * usable accounts can serve at once, 2 to 16. Absent on older backends.
   */
  auto_workers?: boolean
  /** Workers running right now. Read only; absent on older backends. */
  effective_workers?: number
  /**
   * Waiting jobs one plain user may have (every unfinished job no worker is
   * processing a track of right now, and every paused unfinished job), 0 to 1000;
   * 0 means no limit. Administrators are exempt. Absent on older backends.
   */
  max_waiting_jobs_per_user?: number
  rate_limit: string
  schedule_enabled: boolean
  schedule_start: string
  schedule_end: string
  schedule_timezone: string
  server_timezone: string

  subscription_default_auto_download: boolean
  subscription_default_priority: JobPriority
  subscription_default_release_filter: ReleaseFilter
  /**
   * Applies to every subscription without its own include_appearances, from
   * its next sync on. Absent on older backends; treat as true.
   */
  subscription_include_appearances?: boolean
  /**
   * New downloads place a copy of an already held recording into every
   * further release that lists it. Absent on older backends; treat as true.
   */
  complete_releases?: boolean

  /* Fixed at start-up, reported so a client can explain the behaviour. */
  /** Worker count the server started with, before max_workers was saved. */
  concurrent_downloads: number
  library_path: string
  allow_transcode: boolean
  match_duration_tolerance_ms: number
  default_metadata_provider: string
  default_media_provider: string
}

/** PUT /settings — an omitted field is left untouched. */
export interface SettingsUpdate {
  skip_existing?: boolean
  embed_cover?: boolean
  write_cover_file?: boolean
  lyrics_enabled?: boolean
  lyrics_write_sidecar?: boolean
  lyrics_genius_enabled?: boolean
  match_min_score?: number

  max_workers?: number
  auto_workers?: boolean
  max_waiting_jobs_per_user?: number
  rate_limit?: string
  schedule_enabled?: boolean
  schedule_start?: string
  schedule_end?: string
  schedule_timezone?: string

  subscription_default_auto_download?: boolean
  subscription_default_priority?: JobPriority
  subscription_default_release_filter?: ReleaseFilter
  subscription_include_appearances?: boolean
  complete_releases?: boolean
}

/* -------------------------------------------------------------- subscriptions */

/** The outcome of the last run. There is no "running": see `syncing`. */
export const SYNC_STATUSES = ['pending', 'success', 'partial', 'failed'] as const

export type SyncStatus = (typeof SYNC_STATUSES)[number]

export interface Subscription {
  id: string
  provider: string
  artist_source_id: string
  artist_name: string
  artist_image_url?: string
  enabled: boolean
  auto_download: boolean
  release_filter: ReleaseFilter
  /**
   * The subscription's own appearance choice. null follows the server-wide
   * setting `subscription_include_appearances`.
   */
  include_appearances?: boolean | null
  /** What applies right now: the own choice, else the server-wide setting. */
  effective_include_appearances?: boolean
  download_priority: JobPriority
  last_sync_at?: string
  next_sync_at: string
  last_sync_status: SyncStatus
  last_error?: string
  created_at: string
  updated_at: string
  /**
   * Whether the backend is running a sync for this subscription right now.
   * It is process state, not a stored column, so it is false again after a
   * restart even if a run was interrupted.
   */
  syncing: boolean
}


/**
 * The report of one run. Counts only — a sync answer must not grow with the
 * size of a discography.
 */
export interface SyncResult {
  subscription_id: string
  artist: string
  started_at: string
  finished_at: string
  status: SyncStatus
  releases_seen: number
  new_releases: number
  /** Releases left out because appearances were excluded. */
  appearances_skipped?: number
  /** Distinct recordings after deduplication, which is what was compared. */
  tracks_seen: number
  new_tracks: number
  queued_tracks: number
  skipped_tracks: number
  warnings?: string[]
}

/** GET /subscriptions/{id} — the subscription plus the last report, if any. */
export interface SubscriptionDetail {
  subscription: Subscription
  /** Absent when this backend process has not run a sync for it yet. */
  last_result?: SyncResult
}

export interface SubscribeRequest {
  provider?: string
  artist_source_id: string
  artist_name?: string
  artist_image_url?: string
  auto_download?: boolean
  release_filter?: ReleaseFilter
  /** Omitted or null follows the server-wide setting. */
  include_appearances?: boolean | null
  download_priority?: JobPriority
}

/**
 * PATCH /subscriptions/{id} — an omitted field is left untouched;
 * include_appearances: null goes back to following the server-wide setting.
 */
export interface SubscriptionUpdate {
  enabled?: boolean
  auto_download?: boolean
  release_filter?: ReleaseFilter
  include_appearances?: boolean | null
  download_priority?: JobPriority
}

/* --------------------------------------------------- subscription export/import */

export interface ExportSubscriptionItem {
  artist_name: string
  provider: string
  artist_source_id: string
  artist_image_url?: string
  enabled: boolean
  auto_download: boolean
  release_filter: ReleaseFilter
  /** Written only for a subscription with its own choice. */
  include_appearances?: boolean | null
  download_priority: JobPriority
}

export interface SubscriptionExport {
  format: string
  version: number
  exported_at: string
  subscriptions: ExportSubscriptionItem[]
}

export type ImportItemStatus =
  | 'new'
  | 'would_update'
  | 'unchanged'
  | 'invalid'
  | 'duplicate'

export interface ImportPreviewItem {
  index: number
  artist_name: string
  provider: string
  artist_source_id: string
  artist_image_url?: string
  enabled: boolean
  auto_download: boolean
  release_filter: ReleaseFilter
  include_appearances?: boolean | null
  download_priority: JobPriority
  status: ImportItemStatus
  existing_id?: string
  changes?: string[]
  error?: string
}

export interface ImportPreview {
  total: number
  new: number
  existing: number
  would_update: number
  unchanged: number
  invalid: number
  duplicates: number
  warnings?: string[]
  items: ImportPreviewItem[]
}

export interface ImportError {
  index: number
  artist_name?: string
  provider?: string
  artist_source_id?: string
  error: string
}

export interface ImportResult {
  created: number
  updated: number
  unchanged: number
  failed: number
  errors?: ImportError[]
}

/* ----------------------------------------------------------- name matching */

/** How POST /subscriptions/match matched one name. */
export type NameMatchStatus = 'matched' | 'subscribed' | 'ambiguous' | 'not_found' | 'failed'

export interface NameMatchCandidate {
  source_id: string
  name: string
  image_url?: string
  source_url?: string
  fans?: number
  /** The artist's name is the searched name, ignoring case and accents. */
  exact: boolean
  /** Set when the artist is already subscribed. */
  subscription_id?: string
}

export interface NameMatch {
  name: string
  status: NameMatchStatus
  /** Best first. */
  candidates: NameMatchCandidate[]
  /** Index of the candidate to offer first, -1 when there is none. */
  selected: number
  error?: string
}

export interface NameMatchResult {
  provider: string
  matches: NameMatch[]
  duplicates: number
}

/* ---------------------------------------------------------- download requests */

export interface ArtistDownloadRequest {
  provider?: string
  media_provider?: string
  artist_id: string
  release_filter?: ReleaseFilter
  skip_existing?: boolean
}

export interface ReleaseDownloadRequest {
  provider?: string
  media_provider?: string
  release_id: string
  skip_existing?: boolean
}

export interface TrackDownloadRequest {
  provider?: string
  media_provider?: string
  track_id: string
  release_id?: string
  skip_existing?: boolean
}

/* ------------------------------------------------------------------- library */

export type HealthStatus =
  | 'healthy'
  | 'missing_file'
  | 'orphan_file'
  | 'invalid_file'
  | 'metadata_mismatch'
  | 'duplicate_file'

export interface ScanIssue {
  id: string
  status: HealthStatus
  track_id?: string
  track_title?: string
  artist_name?: string
  release_id?: string
  release_title?: string
  path: string
  expected?: string
  actual?: string
  details?: string
}

export interface ScanSummary {
  total_files_scanned: number
  healthy: number
  missing_files: number
  orphan_files: number
  invalid_files: number
  metadata_mismatches: number
  duplicate_files: number
}

export interface ScanResult {
  id: string
  status: 'running' | 'completed' | 'failed'
  started_at: string
  finished_at?: string
  duration_ms: number
  files_scanned: number
  summary: ScanSummary
  issues: ScanIssue[]
  warnings?: string[]
}

export interface LibraryStats {
  total_artists?: number
  total_releases?: number
  total_tracks?: number
  total_files: number
  total_bytes: number
  healthy_count: number
  issue_count: number
  codec_breakdown: Record<string, number>
  lyrics_coverage?: Record<LyricsState, number>
}

export interface MusicFile {
  id: string
  track_id: string
  path: string
  size_bytes: number
  format: string
  codec?: string
  container?: string
  bitrate_kbps?: number
  sample_rate?: number
  channels?: number
  duration_ms?: number
  health?: string
  created_at?: string
  updated_at?: string
}

export interface LibraryTrack extends Track {
  /** Browser-local immutable audio key; never supplied by the server. */
  offline_blob_key?: string
  /** The library artist, for linking the name; missing on older servers. */
  artist_id?: string
  file_path?: string
  file_size_bytes?: number
  codec?: string
  bitrate_kbps?: number
  created_at: string
}

export interface LibraryTrackDetail {
  track: Track
  file?: MusicFile
  release?: Release
  artist?: Artist
  lyrics_path?: string
}

export interface LibraryRelease extends Release {
  track_count_in_library: number
  total_size_bytes: number
  created_at: string
}

export interface LibraryReleaseDetail {
  release: Release
  artist?: Artist
  tracks: LibraryTrack[]
  total_size_bytes: number
}

export interface LibraryArtist extends Artist {
  release_count: number
  track_count: number
  total_size_bytes: number
  created_at: string
}

export interface LibraryArtistDetail {
  artist: Artist
  releases: LibraryRelease[]
  tracks: LibraryTrack[]
  release_count: number
  track_count: number
  total_size_bytes: number
  subscribed: boolean
  subscription_id?: string
}

export interface LibrarySearchResults {
  artists: LibraryArtist[]
  releases: LibraryRelease[]
  tracks: LibraryTrack[]
  /** Which groups have further hits; missing on servers before `search.more`. */
  has_more?: { artists: boolean; releases: boolean; tracks: boolean }
}

/* ----------------------------------------------------------- lyrics & compat */

export interface TrackLyrics {
  track_id: string
  state: LyricsState
  provider?: string
  path?: string
  content?: string
  synced?: boolean
  checked_at?: string
}

export interface BackfillResult {
  status: 'running' | 'completed' | 'failed' | 'idle'
  started_at?: string
  finished_at?: string
  candidates: number
  processed: number
  written: number
  instrumental: number
  missing: number
  remaining: number
  warnings?: string[]
}

export const COMPAT_KINDS = [
  'artist_folder',
  'multidisc_name',
  'missing_totals',
  'missing_lyrics',
] as const

export type CompatKind = (typeof COMPAT_KINDS)[number]

export interface CompatIssue {
  id: string
  kind: CompatKind
  track_id: string
  title: string
  from: string
  to?: string
  detail?: string
}

export interface CompatReport {
  files_scanned: number
  issues: CompatIssue[]
  warnings?: string[]
}

export interface ReorganizeRequest {
  confirm: boolean
  issue_ids: string[]
}

export interface ReorganizeResult {
  requested: number
  moved: number
  skipped: number
  warnings?: string[]
}

/* ---------------------------------------------------------------------- auth */

export type Role = 'admin' | 'user'

export interface UserSummary {
  id: string
  username: string
  display_name: string
  role: Role
  enabled: boolean
  created_at: string
  updated_at: string
  last_login_at?: string | null
}

export interface AuthStatus {
  setup_required: boolean
  authenticated: boolean
  user?: UserSummary | null
}

export interface SessionSummary {
  id: string
  user_agent: string
  ip_address: string
  created_at: string
  expires_at: string
  last_seen_at: string
  is_current: boolean
}

export interface SetupRequest {
  username: string
  display_name?: string
  password: string
  /** The token the server writes to its log while no account exists. */
  setup_token: string
}

export interface LoginRequest {
  username: string
  password: string
}

export interface ChangePasswordRequest {
  current_password: string
  new_password: string
}

export interface UpdateProfileRequest {
  display_name: string
}

export interface CreateUserRequest {
  username: string
  display_name?: string
  password: string
  role: Role
}

export interface UpdateUserStatusRequest {
  display_name?: string
  role?: Role
  enabled?: boolean
}

/* ------------------------------------------------------------------- storage */

export type StorageHealthStatus =
  | 'healthy'
  | 'degraded'
  | 'unavailable'
  | 'guard_missing'
  | 'guard_mismatch'
  | 'read_only'
  | 'low_space'
  | 'unknown'

export type GuardStatus = 'disabled' | 'verified' | 'missing' | 'mismatch' | 'invalid'

export interface StorageLibraryStatus {
  path: string
  guard_configured: boolean
  guard_status: GuardStatus
  status: StorageHealthStatus
  status_detail?: string
  fs_type: string
  total_bytes: number
  free_bytes: number
  used_bytes: number
  free_percent: number
  min_free_bytes: number
  is_network_fs: boolean
  last_checked_at: string
}

export interface StorageStagingStatus {
  path: string
  total_bytes: number
  free_bytes: number
  used_bytes: number
  min_free_bytes: number
  max_bytes: number
  current_staged_bytes: number
  active_items: number
  active_partials: number
}

export interface StorageQueueStatus {
  paused: boolean
  waiting_storage_items: number
  waiting_space_items: number
  retry_wait_items: number
}

export interface StorageStatusResponse {
  library: StorageLibraryStatus
  staging: StorageStagingStatus
  queue: StorageQueueStatus
}

/* -------------------------------------------------------- library audit & repair */

export type AuditMode = 'quick' | 'deep'
export type AuditRunStatus = 'running' | 'completed' | 'failed' | 'cancelled'
export type FindingSeverity = 'info' | 'warning' | 'error'

export type FindingCode =
  | 'FILE_MISSING'
  | 'FILE_UNTRACKED'
  | 'LEGACY_DUPLICATE'
  | 'FILE_DUPLICATE'
  | 'AUDIO_INVALID'
  | 'TAG_MISMATCH'
  | 'PATH_MISMATCH'
  | 'COVER_MISSING'
  | 'COVER_INVALID'
  | 'LYRICS_MISSING'
  | 'LYRICS_ORPHANED'
  | 'RELEASE_INCOMPLETE'

export type EvidenceLevel =
  | 'EXACT_CONTENT'
  | 'EXACT_CATALOG_ID'
  | 'STRONG_METADATA'
  | 'WEAK_METADATA'
  | 'UNKNOWN'

export type RepairAction =
  | 'MOVE_CANONICAL'
  | 'RESTORE_TAGS'
  | 'ADOPT_FILE'
  | 'QUARANTINE_FILE'

export interface FindingEvidence {
  level?: EvidenceLevel
  expected_path?: string
  actual_path?: string
  canonical_path?: string
  size_bytes?: number
  duration_ms?: number
  sha256?: string
  mismatched_tags?: string[]
  details?: string
}

export interface AuditFinding {
  id: string
  run_id: string
  finding_code: FindingCode
  severity: FindingSeverity
  relative_path: string
  artist_id?: string
  release_id?: string
  track_id?: string
  artist_name?: string
  release_title?: string
  track_title?: string
  suggested_action?: RepairAction
  evidence: FindingEvidence
  created_at: string
}

export interface AuditRun {
  id: string
  mode: AuditMode
  status: AuditRunStatus
  started_at: string
  finished_at?: string
  scanned: number
  total: number
  findings_count: number
  error_summary?: string
  created_by?: string
  created_at: string
}

export interface RepairPreview {
  finding_id: string
  finding_code: FindingCode
  action: RepairAction
  source_path: string
  destination_path?: string
  allowed: boolean
  message?: string
  db_changes: string[]
  file_changes: string[]
  warnings?: string[]
}

export interface RepairItemAction {
  finding_id: string
  action: RepairAction
}

export interface RepairApplyRequest {
  confirm: boolean
  actions: RepairItemAction[]
}

export interface RepairApplyResult {
  requested: number
  applied: number
  quarantined: number
  failed: number
  warnings?: string[]
}

export type UpdateState =
  | 'up_to_date'
  | 'update_available'
  | 'no_public_release'
  | 'disabled'
  | 'unavailable'
  | 'invalid_release'
  | 'development_version'
  | 'no_channel_release'
  | 'ahead_of_channel'

/** Update channel: regular releases only, or qualified prereleases. */
export type UpdateChannel = 'stable' | 'development'

/** Why an update check could not produce an answer. */
export type UpdateFailure =
  | 'network_error'
  | 'rate_limited'
  | 'unexpected_status'
  | 'invalid_response'
  | 'configuration'

export interface UpdateStatus {
  current_version: string
  latest_version?: string
  state: UpdateState
  release_name?: string
  published_at?: string
  release_url?: string
  release_notes?: string
  checked_at: string
  cached: boolean
  /** Channel the check was made for (absent on older backends: stable). */
  channel?: UpdateChannel
  current_prerelease?: boolean
  latest_prerelease?: boolean
  /** Development channel only: a stable release newer than every prerelease. */
  newer_stable_version?: string
  /** Host commands: read-only preflight, then the transactional update. */
  update_commands?: string[]
  failure?: UpdateFailure
}

/* ----------------------------------------------------------- media sessions */

export type MediaSessionHealthStatus =
  | 'unknown'
  | 'healthy'
  | 'cooldown'
  | 'rate_limited'
  | 'bot_challenge'
  | 'auth_failed'

export interface MediaSession {
  id: string
  name: string
  /**
   * Label of the account the cookies belong to (usually its e-mail address),
   * supplied by the administrator and never verified. Empty or missing (servers
   * before schema 25) when none was given.
   */
  account?: string
  provider_family: string
  enabled: boolean
  health_status: MediaSessionHealthStatus
  has_credentials: boolean
  in_use: boolean
  cooldown_until?: string | null
  last_used_at?: string | null
  last_success_at?: string | null
  last_failure_at?: string | null
  last_failure_reason?: string | null
  /**
   * Failure category of the last explicit probe that did not prove the
   * session healthy (e.g. NO_USABLE_AUDIO_FORMATS); process memory only.
   */
  last_probe_failure?: string | null
  last_probe_at?: string | null
  /** The last explicit probe found metadata and audio; does not imply healthy. */
  last_probe_ok?: boolean
  created_at: string
  updated_at: string
}

export interface MediaSessionProbeResult {
  status: MediaSessionHealthStatus
  tested_at: string
  metadata_ok: boolean
  usable_audio_formats: boolean
  failure_category?: string | null
  cooldown_until?: string | null
}

export interface CreateMediaSessionPayload {
  name: string
  account?: string
  provider_family?: string
  enabled?: boolean
}

export interface UpdateMediaSessionPayload {
  name?: string
  /** An empty string clears the label. */
  account?: string
  enabled?: boolean
}

/** The states of the automatic move to the current file naming scheme. */
export type NamingMigrationState =
  | 'disabled'
  | 'pending'
  | 'running'
  | 'waiting_for_storage'
  | 'incomplete'
  | 'completed'
  | 'failed'

/** One file the naming migration left where it was. */
export interface NamingMigrationSkip {
  path: string
  target?: string
  reason: string
  detail?: string
}

/** GET /library/naming-migration */
export interface NamingMigrationStatus {
  from_scheme: number
  to_scheme: number
  state: NamingMigrationState
  started_at?: string
  finished_at?: string
  planned: number
  moved: number
  skipped: number
  extras_carried: number
  folders_removed: number
  skips?: NamingMigrationSkip[]
  notes?: NamingMigrationSkip[]
  last_error?: string
}

/** The states of a scan for releases that copies would complete. */
export type CompleteReleasesState = 'idle' | 'scanning' | 'scanned' | 'failed' | 'cancelled'

/** One release a backfill would add copies to. total = held + copies + unknown. */
export interface CompleteReleasesRelease {
  release_id: string
  artist: string
  title: string
  total: number
  held: number
  copies: number
  unknown: number
  bytes: number
}

/** The result of a finished scan. */
export interface CompleteReleasesResult {
  releases_examined: number
  /** Releases with at least one copy to make. */
  releases_incomplete: number
  /** Releases without a provider identity; they cannot be looked up. */
  releases_without_source: number
  releases_failed: number
  failed_by_code: Record<string, number>
  copies: number
  bytes: number
  held_tracks: number
  /** Listed recordings the library does not hold; the backfill does not download them. */
  unknown_tracks: number
  /** Free space on the library volume, when the storage could tell. */
  free_bytes?: number
  /** At most 200; releases_truncated says whether there were more. */
  releases: CompleteReleasesRelease[]
  releases_truncated: boolean
}

/** GET /library/complete-releases. Kept in memory: idle again after a restart. */
export interface CompleteReleasesStatus {
  state: CompleteReleasesState
  /** The complete_releases setting for new downloads. */
  setting_enabled: boolean
  /** Releases looked up so far. */
  progress: { done: number; total: number }
  started_at?: string
  finished_at?: string
  /** Until when a scanned, not yet applied result can be applied. */
  expires_at?: string
  applied_at?: string
  error_code?: string
  error?: string
  /** Only when state is scanned. */
  result?: CompleteReleasesResult
}

/** POST /library/complete-releases/apply */
export interface CompleteReleasesApply {
  queued_jobs: number
  /** Releases that already had an unfinished job. */
  already_queued: number
  /** When above zero the scan is not marked applied and can be applied again. */
  failed_jobs: number
  copies: number
  bytes: number
}
