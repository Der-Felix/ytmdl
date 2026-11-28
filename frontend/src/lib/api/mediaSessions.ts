import { ApiError, request, requestVoid, type RequestOptions } from '@/lib/api/client'
import type {
  CreateMediaSessionPayload,
  MediaSession,
  MediaSessionProbeResult,
  UpdateMediaSessionPayload,
} from '@/types/api'

export interface UploadCookiesResponse {
  session: MediaSession
  probe: MediaSessionProbeResult
}

export interface ProbeMediaSessionResponse {
  probe: MediaSessionProbeResult
  session: MediaSession
}

/** Lists all media sessions (Admin only). */
export function listMediaSessions(
  options: RequestOptions = {},
): Promise<MediaSession[]> {
  return request<MediaSession[]>('/admin/media-sessions', options)
}

/** Gets a media session by ID (Admin only). */
export function getMediaSession(
  id: string,
  options: RequestOptions = {},
): Promise<MediaSession> {
  return request<MediaSession>(`/admin/media-sessions/${encodeURIComponent(id)}`, options)
}

/** Creates a new media session (Admin only). */
export function createMediaSession(
  payload: CreateMediaSessionPayload,
  options: RequestOptions = {},
): Promise<MediaSession> {
  return request<MediaSession>('/admin/media-sessions', {
    ...options,
    method: 'POST',
    body: payload,
  })
}

/**
 * Installs or replaces cookies for a media session (Admin only). A given
 * `account` is the administrator's choice and wins over the file: a value
 * labels the session, an empty string clears the label. Without `account` the
 * server takes the label from a `# YTMDL-Account:` comment line of the file,
 * if there is one, and otherwise keeps the session's label.
 */
export function uploadMediaSessionCookies(
  id: string,
  file: File | Blob,
  { account, ...options }: RequestOptions & { account?: string } = {},
): Promise<UploadCookiesResponse> {
  const formData = new FormData()
  if (account !== undefined) formData.append('account', account.trim())
  formData.append('cookie_file', file)
  return request<UploadCookiesResponse>(
    `/admin/media-sessions/${encodeURIComponent(id)}/cookies`,
    {
      ...options,
      method: 'POST',
      body: formData,
    },
  )
}

/** Explicitly probes a media session (Admin only). */
export function probeMediaSession(
  id: string,
  options: RequestOptions = {},
): Promise<ProbeMediaSessionResponse> {
  return request<ProbeMediaSessionResponse>(
    `/admin/media-sessions/${encodeURIComponent(id)}/probe`,
    {
      ...options,
      method: 'POST',
    },
  )
}

/** Updates a media session's metadata, such as name or enabled status (Admin only). */
export function updateMediaSession(
  id: string,
  payload: UpdateMediaSessionPayload,
  options: RequestOptions = {},
): Promise<MediaSession> {
  return request<MediaSession>(
    `/admin/media-sessions/${encodeURIComponent(id)}`,
    {
      ...options,
      method: 'PATCH',
      body: payload,
    },
  )
}

/** Deletes a media session (Admin only). */
export function deleteMediaSession(
  id: string,
  options: RequestOptions = {},
): Promise<void> {
  return requestVoid(
    `/admin/media-sessions/${encodeURIComponent(id)}`,
    {
      ...options,
      method: 'DELETE',
    },
  )
}

/** Longest account label the server accepts. */
export const MAX_ACCOUNT_LENGTH = 254

/** How much of a chosen cookie file is read to find the account line. */
const ACCOUNT_SCAN_BYTES = 8 * 1024

/**
 * The account named by a `# YTMDL-Account: …` comment line in the leading
 * comment block of a Netscape cookie text, or '' without one. Mirrors the
 * server: the key is case-insensitive, `#HttpOnly_` lines are cookie records
 * and end the block like any other record.
 */
export function accountFromCookieText(text: string): string {
  for (const raw of text.replace(/^\u{FEFF}/u, '').split(/\r?\n/)) {
    const line = raw.trim()
    if (!line) continue
    if (!line.startsWith('#') || line.startsWith('#HttpOnly_')) return ''
    const body = line.slice(1).trim()
    const colon = body.indexOf(':')
    if (colon < 0 || body.slice(0, colon).trim().toLowerCase() !== 'ytmdl-account') continue
    const value = body.slice(colon + 1).trim()
    if (Array.from(value).length > MAX_ACCOUNT_LENGTH || hasControlCharacter(value)) return ''
    return value
  }
  return ''
}

/** Reads the first few KB of a chosen cookie file and returns its account line. */
export async function readAccountFromCookieFile(file: Blob): Promise<string> {
  try {
    return accountFromCookieText(await file.slice(0, ACCOUNT_SCAN_BYTES).text())
  } catch {
    return ''
  }
}

function hasControlCharacter(value: string): boolean {
  for (const ch of value) {
    const code = ch.codePointAt(0) ?? 0
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) return true
  }
  return false
}

/** Client-side check of an account label; returns a German error or null. */
export function validateAccount(value: string): string | null {
  const trimmed = value.trim()
  if (Array.from(trimmed).length > MAX_ACCOUNT_LENGTH) {
    return `Das Konto darf höchstens ${MAX_ACCOUNT_LENGTH} Zeichen lang sein.`
  }
  if (hasControlCharacter(trimmed)) {
    return 'Das Konto darf keine Zeilenumbrüche oder Steuerzeichen enthalten.'
  }
  return null
}

/** Checks whether a session is a synthetic/external legacy session. */
export function isLegacySession(session: Pick<MediaSession, 'id'> | string): boolean {
  const id = typeof session === 'string' ? session : session.id
  return id === 'legacy:default_cookiefile' || id.startsWith('legacy:')
}

/** Centralized mapping of backend error codes to user-facing German messages. */
export function mapMediaSessionError(err: unknown, fallback?: string): string {
  if (err instanceof ApiError) {
    switch (err.code) {
      case 'SESSION_IN_USE':
        return 'Die Session wird gerade für einen Download verwendet. Versuche es nach Abschluss des Downloads erneut.'
      case 'SESSION_RATE_LIMITED':
      case 'RATE_LIMITED':
      case 'PROVIDER_RATE_LIMITED':
        return 'YouTube begrenzt diese Session derzeit. YTMDL verwendet sie bis zum Ende der Abkühlzeit nicht.'
      case 'SESSION_BOT_CHALLENGE':
        return 'Diese YouTube-Session muss erneuert werden. Exportiere neue Cookies aus einer funktionierenden Browser-Sitzung.'
      case 'SESSION_AUTH_FAILED':
        return 'Die Anmeldung dieser Session ist nicht mehr gültig.'
      case 'SESSION_NOT_FOUND':
        return 'Die angeforderte Session wurde nicht gefunden.'
      case 'FORBIDDEN':
      case 'UNAUTHENTICATED':
        return 'Für diese Aktion sind Administratorrechte erforderlich.'
      case 'CSRF_INVALID':
        return 'Die Sitzung ist abgelaufen oder das Sicherheits-Token ist ungültig. Bitte lade die Seite neu.'
      case 'INVALID_REQUEST':
        if (/session account/i.test(err.message)) {
          return `Das Konto darf höchstens ${MAX_ACCOUNT_LENGTH} Zeichen lang sein und keine Steuerzeichen enthalten.`
        }
        if (/session name must not be empty/i.test(err.message)) {
          return 'Bitte gib einen Namen für die Session ein.'
        }
        if (/\d+\s*MiB|\d+\s*MB|limit|too large|exceeds/i.test(err.message)) {
          return 'Die Cookie-Datei überschreitet das Limit von 25 MB.'
        }
        if (/Netscape|malformed|format|cookie/i.test(err.message)) {
          return 'Die Cookie-Datei ist ungültig oder entspricht nicht dem Netscape-Format.'
        }
        return err.message || 'Die Anfrage ist ungültig.'
      default:
        if (err.status === 409) {
          return 'Die Session wird gerade für einen Download verwendet. Versuche es nach Abschluss des Downloads erneut.'
        }
        if (err.message) return err.message
    }
  }
  if (err instanceof Error) {
    return err.message || fallback || 'Ein unerwarteter Fehler ist aufgetreten.'
  }
  return fallback || 'Ein unbekannter Fehler ist aufgetreten.'
}
