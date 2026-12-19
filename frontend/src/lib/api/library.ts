import { ApiError, request, requestList, type ListResult } from '@/lib/api/client'
import type { HistoryTrack } from '@/lib/api/libraryTools'
import type {
  AuditFinding,
  AuditRun,
  BackfillResult,
  CompatReport,
  CompleteReleasesApply,
  CompleteReleasesStatus,
  Job,
  LibraryArtist,
  LibraryArtistDetail,
  LibraryRelease,
  LibraryReleaseDetail,
  LibrarySearchResults,
  LibraryStats,
  LibraryTrack,
  LibraryTrackDetail,
  ListIndex,
  NamingMigrationStatus,
  ReorganizeRequest,
  ReorganizeResult,
  RepairApplyRequest,
  RepairApplyResult,
  RepairPreview,
  ScanResult,
  TrackLyrics,
} from '@/types/api'

/** GET /library/artists */
export async function libraryArtists(
  options: {
    genre?: string
    genreMissing?: boolean
    q?: string
    sort?: string
    order?: string
    limit?: number
    offset?: number
    signal?: AbortSignal
  } = {},
): Promise<ListResult<LibraryArtist>> {
  return requestList<LibraryArtist>('/library/artists', {
    query: { ...artistListParams(options), limit: options.limit, offset: options.offset },
    signal: options.signal,
  })
}

/** Filters and order of the artist list. */
export interface ArtistListQuery {
  genre?: string
  genreMissing?: boolean
  q?: string
  sort?: string
  order?: string
}

/** The artist list's filters and order in the server's parameter names. */
export function artistListParams(query: ArtistListQuery): ListParams {
  return {
    genre: query.genre,
    genre_missing: query.genreMissing || undefined,
    q: query.q,
    sort: query.sort,
    order: query.order,
  }
}

/** GET /library/artists/{id} */
export async function libraryArtistDetail(
  id: string,
  options: { signal?: AbortSignal } = {},
): Promise<LibraryArtistDetail> {
  return request<LibraryArtistDetail>(`/library/artists/${encodeURIComponent(id)}`, {
    signal: options.signal,
  })
}

/**
 * GET /library/artists/{id}/top-tracks — the signed-in user's most played
 * tracks of the artist, most played first (limit 1–20). Empty without history.
 */
export async function libraryArtistTopTracks(
  id: string,
  options: { limit?: number; signal?: AbortSignal } = {},
): Promise<HistoryTrack[]> {
  return request<HistoryTrack[]>(`/library/artists/${encodeURIComponent(id)}/top-tracks`, {
    query: { limit: options.limit },
    signal: options.signal,
  })
}

/** GET /library/releases — optionally restricted to one artist. */
export async function libraryReleases(
  options: {
    genre?: string
    genreMissing?: boolean
    q?: string
    artistId?: string
    releaseType?: string
    year?: number
    /** Only releases with at least one track in the library. */
    inLibrary?: boolean
    sort?: string
    order?: string
    limit?: number
    offset?: number
    signal?: AbortSignal
  } = {},
): Promise<ListResult<LibraryRelease>> {
  return requestList<LibraryRelease>('/library/releases', {
    query: { ...releaseListParams(options), limit: options.limit, offset: options.offset },
    signal: options.signal,
  })
}

/** Filters and order of the release list. */
export interface ReleaseListQuery {
  genre?: string
  genreMissing?: boolean
  q?: string
  artistId?: string
  releaseType?: string
  year?: number
  /** Only releases with at least one track in the library. */
  inLibrary?: boolean
  sort?: string
  order?: string
}

/** The release list's filters and order in the server's parameter names. */
export function releaseListParams(query: ReleaseListQuery): ListParams {
  return {
    genre: query.genre,
    genre_missing: query.genreMissing || undefined,
    q: query.q,
    artist_id: query.artistId,
    release_type: query.releaseType,
    year: query.year,
    in_library: query.inLibrary || undefined,
    sort: query.sort,
    order: query.order,
  }
}

/** GET /library/releases/{id} */
export async function libraryReleaseDetail(
  id: string,
  options: { signal?: AbortSignal } = {},
): Promise<LibraryReleaseDetail> {
  return request<LibraryReleaseDetail>(`/library/releases/${encodeURIComponent(id)}`, {
    signal: options.signal,
  })
}

/** GET /library/tracks — optionally restricted to one release. */
export async function libraryTracks(
  options: {
    genre?: string
    genreMissing?: boolean
    q?: string
    artistId?: string
    releaseId?: string
    lyricsState?: string
    year?: number
    favorite?: boolean
    sort?: string
    order?: string
    limit?: number
    offset?: number
    signal?: AbortSignal
  } = {},
): Promise<ListResult<LibraryTrack>> {
  return requestList<LibraryTrack>('/library/tracks', {
    query: { ...trackListParams(options), limit: options.limit, offset: options.offset },
    signal: options.signal,
  })
}

/** Filters and order of the title list. */
export interface TrackListQuery {
  genre?: string
  genreMissing?: boolean
  q?: string
  artistId?: string
  releaseId?: string
  lyricsState?: string
  year?: number
  favorite?: boolean
  sort?: string
  order?: string
}

/** The title list's filters and order in the server's parameter names. */
export function trackListParams(query: TrackListQuery): ListParams {
  return {
    genre: query.genre,
    genre_missing: query.genreMissing || undefined,
    q: query.q,
    artist_id: query.artistId,
    release_id: query.releaseId,
    lyrics_state: query.lyricsState,
    year: query.year,
    favorite: query.favorite ? true : undefined,
    sort: query.sort,
    order: query.order,
  }
}

/* ------------------------------------------------------ lists by position */

/** The three library lists that are read by position. */
export type LibraryListKind = 'artists' | 'releases' | 'tracks'

/** A list's filters and order as query parameters. */
export type ListParams = Record<string, string | number | boolean | undefined>

/** Rows of a list read by position. */
export interface ListWindow<T> {
  items: T[]
  /** Rows follow behind these. */
  hasMore: boolean
}

/**
 * GET /library/{kind}?after=…&offset=… — `limit` rows behind a position
 * (empty: the beginning), leaving out `offset` (at most 999) rows first.
 */
export async function libraryListWindow<T>(
  kind: LibraryListKind,
  params: ListParams,
  window: { after: string; offset: number; limit: number; signal?: AbortSignal },
): Promise<ListWindow<T>> {
  const res = await requestList<T>(`/library/${kind}`, {
    query: { ...params, after: window.after, offset: window.offset || undefined, limit: window.limit },
    keepEmpty: ['after'],
    signal: window.signal,
  })
  return { items: res.items, hasMore: res.meta.has_more ?? false }
}

/** GET /library/index/{kind}: length, positions and letters of a whole list. */
export async function libraryListIndex(
  kind: LibraryListKind,
  params: ListParams,
  signal?: AbortSignal,
): Promise<ListIndex> {
  const index = await request<ListIndex>(`/library/index/${kind}`, { query: params, signal })
  return { ...index, positions: index.positions ?? [], letters: index.letters ?? [] }
}

/** GET /library/tracks/{id} */
export async function libraryTrackDetail(
  id: string,
  options: { signal?: AbortSignal } = {},
): Promise<LibraryTrackDetail> {
  return request<LibraryTrackDetail>(`/library/tracks/${encodeURIComponent(id)}`, {
    signal: options.signal,
  })
}

/** GET /library/search */
export async function librarySearch(
  q: string,
  options: { limit?: number; signal?: AbortSignal } = {},
): Promise<LibrarySearchResults> {
  return request<LibrarySearchResults>('/library/search', {
    query: {
      q,
      limit: options.limit,
    },
    signal: options.signal,
  })
}

/** GET /library/stats */
export async function libraryStats(
  options: { signal?: AbortSignal } = {},
): Promise<LibraryStats> {
  return request<LibraryStats>('/library/stats', {
    signal: options.signal,
  })
}

/** POST /library/scan */
export async function startLibraryScan(
  options: { signal?: AbortSignal } = {},
): Promise<ScanResult> {
  return request<ScanResult>('/library/scan', {
    method: 'POST',
    signal: options.signal,
  })
}

/** GET /library/scan */
export async function getLibraryScan(
  options: {
    status?: string
    limit?: number
    offset?: number
    signal?: AbortSignal
  } = {},
): Promise<ScanResult> {
  return request<ScanResult>('/library/scan', {
    query: {
      status: options.status,
      limit: options.limit,
      offset: options.offset,
    },
    signal: options.signal,
  })
}

/** POST /library/tracks/{id}/redownload */
export async function redownloadLibraryTrack(
  trackId: string,
  options: { signal?: AbortSignal } = {},
): Promise<Job> {
  return request<Job>(`/library/tracks/${encodeURIComponent(trackId)}/redownload`, {
    method: 'POST',
    signal: options.signal,
  })
}

/** POST /library/tracks/{id}/retag */
export async function retagLibraryTrack(
  trackId: string,
  options: { signal?: AbortSignal } = {},
): Promise<void> {
  await request<void>(`/library/tracks/${encodeURIComponent(trackId)}/retag`, {
    method: 'POST',
    signal: options.signal,
  })
}

/** DELETE /library/tracks/{id} */
export async function deleteLibraryTrack(
  trackId: string,
  options: { signal?: AbortSignal } = {},
): Promise<void> {
  await request<void>(`/library/tracks/${encodeURIComponent(trackId)}`, {
    method: 'DELETE',
    signal: options.signal,
  })
}

/** DELETE /library/releases/{id} */
export async function deleteLibraryRelease(
  releaseId: string,
  options: { signal?: AbortSignal } = {},
): Promise<void> {
  await request<void>(`/library/releases/${encodeURIComponent(releaseId)}`, {
    method: 'DELETE',
    signal: options.signal,
  })
}

/** DELETE /library/scan/issues/{id} */
export async function deleteLibraryOrphanIssue(
  issueId: string,
  options: { signal?: AbortSignal } = {},
): Promise<void> {
  await request<void>(`/library/scan/issues/${encodeURIComponent(issueId)}`, {
    method: 'DELETE',
    signal: options.signal,
  })
}

/** GET /library/tracks/{id}/lyrics */
export async function trackLyrics(
  trackId: string,
  options: { signal?: AbortSignal } = {},
): Promise<TrackLyrics> {
  return request<TrackLyrics>(`/library/tracks/${encodeURIComponent(trackId)}/lyrics`, {
    signal: options.signal,
  })
}

/** POST /library/tracks/{id}/lyrics/refresh */
export async function refreshTrackLyrics(
  trackId: string,
  options: { signal?: AbortSignal } = {},
): Promise<TrackLyrics> {
  return request<TrackLyrics>(`/library/tracks/${encodeURIComponent(trackId)}/lyrics/refresh`, {
    method: 'POST',
    signal: options.signal,
  })
}

/** DELETE /library/tracks/{id}/lyrics */
export async function deleteTrackLyrics(
  trackId: string,
  options: { signal?: AbortSignal } = {},
): Promise<void> {
  await request<void>(`/library/tracks/${encodeURIComponent(trackId)}/lyrics`, {
    method: 'DELETE',
    signal: options.signal,
  })
}

/** POST /library/lyrics/backfill */
export async function startLyricsBackfill(
  options: { signal?: AbortSignal } = {},
): Promise<BackfillResult> {
  return request<BackfillResult>('/library/lyrics/backfill', {
    method: 'POST',
    signal: options.signal,
  })
}

/** GET /library/lyrics/backfill */
export async function getLyricsBackfillStatus(
  options: { signal?: AbortSignal } = {},
): Promise<BackfillResult> {
  return request<BackfillResult>('/library/lyrics/backfill', {
    signal: options.signal,
  })
}

/** GET /library/compatibility */
export async function getCompatibilityReport(
  options: { signal?: AbortSignal } = {},
): Promise<CompatReport> {
  return request<CompatReport>('/library/compatibility', {
    signal: options.signal,
  })
}

/** POST /library/reorganize */
export async function reorganizeLibrary(
  data: ReorganizeRequest,
  options: { signal?: AbortSignal } = {},
): Promise<ReorganizeResult> {
  return request<ReorganizeResult>('/library/reorganize', {
    method: 'POST',
    body: data,
    signal: options.signal,
  })
}

/* -------------------------------------------------------- library audit & repair */

/** POST /library/audits */
export async function startLibraryAudit(
  mode: 'quick' | 'deep' = 'quick',
  options: { signal?: AbortSignal } = {},
): Promise<AuditRun> {
  return request<AuditRun>('/library/audits', {
    method: 'POST',
    body: { mode },
    signal: options.signal,
  })
}

/** GET /library/audits */
export async function listLibraryAudits(
  options: {
    limit?: number
    offset?: number
    signal?: AbortSignal
  } = {},
): Promise<ListResult<AuditRun>> {
  return requestList<AuditRun>('/library/audits', {
    query: {
      limit: options.limit,
      offset: options.offset,
    },
    signal: options.signal,
  })
}

/**
 * GET /library/naming-migration. A server that predates the endpoint answers
 * 404; that is "nothing to show", so it resolves to null instead of failing.
 */
export async function getNamingMigration(
  options: { signal?: AbortSignal } = {},
): Promise<NamingMigrationStatus | null> {
  try {
    return await request<NamingMigrationStatus>('/library/naming-migration', {
      signal: options.signal,
    })
  } catch (err) {
    if (err instanceof ApiError && err.status === 404) return null
    throw err
  }
}

/* ------------------------------------------------------ complete releases */

/**
 * GET /library/complete-releases. A server that predates the endpoint answers
 * 404; that is "nothing to show", so it resolves to null instead of failing.
 */
export async function getCompleteReleases(
  options: { signal?: AbortSignal } = {},
): Promise<CompleteReleasesStatus | null> {
  try {
    return await request<CompleteReleasesStatus>('/library/complete-releases', {
      signal: options.signal,
    })
  } catch (err) {
    if (err instanceof ApiError && err.status === 404) return null
    throw err
  }
}

/** POST /library/complete-releases/scan — starts a scan (202, state scanning). */
export async function startCompleteReleasesScan(
  options: { signal?: AbortSignal } = {},
): Promise<CompleteReleasesStatus> {
  return request<CompleteReleasesStatus>('/library/complete-releases/scan', {
    method: 'POST',
    signal: options.signal,
  })
}

/** DELETE /library/complete-releases/scan — cancels the running scan. */
export async function cancelCompleteReleasesScan(
  options: { signal?: AbortSignal } = {},
): Promise<CompleteReleasesStatus> {
  return request<CompleteReleasesStatus>('/library/complete-releases/scan', {
    method: 'DELETE',
    signal: options.signal,
  })
}

/** POST /library/complete-releases/apply — queues one copies-only job per release. */
export async function applyCompleteReleases(
  options: { signal?: AbortSignal } = {},
): Promise<CompleteReleasesApply> {
  return request<CompleteReleasesApply>('/library/complete-releases/apply', {
    method: 'POST',
    signal: options.signal,
  })
}

/** GET /library/audits/current */
export async function getCurrentLibraryAudit(
  options: { signal?: AbortSignal } = {},
): Promise<AuditRun | null> {
  return request<AuditRun | null>('/library/audits/current', {
    signal: options.signal,
  })
}

/** GET /library/audits/{id} */
export async function getLibraryAudit(
  id: string,
  options: { signal?: AbortSignal } = {},
): Promise<AuditRun> {
  return request<AuditRun>(`/library/audits/${encodeURIComponent(id)}`, {
    signal: options.signal,
  })
}

/** GET /library/audits/{id}/findings */
export async function listLibraryAuditFindings(
  id: string,
  options: {
    severity?: string
    findingCode?: string
    artistId?: string
    releaseId?: string
    trackId?: string
    limit?: number
    offset?: number
    signal?: AbortSignal
  } = {},
): Promise<ListResult<AuditFinding>> {
  return requestList<AuditFinding>(`/library/audits/${encodeURIComponent(id)}/findings`, {
    query: {
      severity: options.severity,
      finding_code: options.findingCode,
      artist_id: options.artistId,
      release_id: options.releaseId,
      track_id: options.trackId,
      limit: options.limit,
      offset: options.offset,
    },
    signal: options.signal,
  })
}

/** POST /library/audits/{id}/cancel */
export async function cancelLibraryAudit(
  id: string,
  options: { signal?: AbortSignal } = {},
): Promise<{ status: string }> {
  return request<{ status: string }>(`/library/audits/${encodeURIComponent(id)}/cancel`, {
    method: 'POST',
    signal: options.signal,
  })
}

/** POST /library/repairs/preview */
export async function previewLibraryRepairs(
  findingIds: string[],
  options: { signal?: AbortSignal } = {},
): Promise<RepairPreview[]> {
  return request<RepairPreview[]>('/library/repairs/preview', {
    method: 'POST',
    body: { finding_ids: findingIds },
    signal: options.signal,
  })
}

/** POST /library/repairs/apply */
export async function applyLibraryRepairs(
  req: RepairApplyRequest,
  options: { signal?: AbortSignal } = {},
): Promise<RepairApplyResult> {
  return request<RepairApplyResult>('/library/repairs/apply', {
    method: 'POST',
    body: req,
    signal: options.signal,
  })
}



export function libraryGenres(signal?: AbortSignal): Promise<string[]> {
  return request<string[]>('/library/genres', { signal })
}

export function updateArtistGenres(id: string, genres: string[], signal?: AbortSignal): Promise<string[]> {
  return request<string[]>(`/library/artists/${encodeURIComponent(id)}/genres`, { method: 'PUT', body: { genres }, signal })
}
