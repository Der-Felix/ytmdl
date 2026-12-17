import type { ProviderPause } from '@/types/api'

// The provider pause notice, composed in the browser so that the resume time
// is shown in the viewer's own time zone. The server sends the same sentence
// in its display zone (UTC in the container) as `message` and `eta_text`;
// those stay the fallback for reasons this module does not know and for other
// clients. Keep the wording in step with backend/internal/jobs/provider_pause.go.

const PROVIDER_NAMES: Record<string, string> = {
  youtube: 'YouTube',
  soundcloud: 'SoundCloud',
}

const EXTRACTION_CODES = new Set(['EXTRACTION_FAILING', 'TOOL_EXTRACTION_BROKEN'])

function reasonText(name: string, code: string): string | null {
  switch (code) {
    case 'SESSION_BOT_CHALLENGE':
      return `${name} verlangt eine Bot-Prüfung.`
    case 'SESSION_AUTH_FAILED':
      return `${name} verlangt eine Anmeldung.`
    case 'SESSION_RATE_LIMITED':
    case 'PROVIDER_RATE_LIMITED':
      return `${name} begrenzt gerade die Anfragen.`
    case 'SESSION_UNAVAILABLE':
      return `${name} nimmt gerade keine Anfragen an.`
    case 'EXTRACTION_FAILING':
    case 'TOOL_EXTRACTION_BROKEN':
      return `${name} liefert keine Tonspuren (yt-dlp kann die Player-Prüfung nicht lösen).`
    default:
      return null
  }
}

/**
 * Renders a resume time in the browser's zone (or `timeZone`): the clock time
 * on the same day, otherwise date and clock time, as the server does.
 */
export function formatResume(resumesAt: string, now: Date = new Date(), timeZone?: string): string {
  const at = new Date(resumesAt)
  const day = new Intl.DateTimeFormat('de-DE', { timeZone, year: 'numeric', month: '2-digit', day: '2-digit' })
  const time = new Intl.DateTimeFormat('de-DE', { timeZone, hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
  if (day.format(at) === day.format(now)) return time.format(at)
  const date = new Intl.DateTimeFormat('de-DE', { timeZone, day: '2-digit', month: '2-digit' })
  return `${date.format(at)} ${time.format(at)}`
}

function resumeKnown(pause: ProviderPause): pause is ProviderPause & { resumes_at: string } {
  return pause.phase === 'paused' && !!pause.resumes_at && !Number.isNaN(Date.parse(pause.resumes_at))
}

/** The notice explaining a pause, with the resume time in local time. */
export function pauseMessage(pause: ProviderPause, now: Date = new Date(), timeZone?: string): string {
  const name = PROVIDER_NAMES[pause.provider] ?? pause.provider
  const reason = reasonText(name, pause.reason_code)
  if (!reason) return pause.message
  const extraction = EXTRACTION_CODES.has(pause.reason_code)
  if (pause.phase === 'probing') {
    return extraction
      ? `${reason} YTMDL prüft gerade an einem einzelnen Titel, ob wieder Tonspuren verfügbar sind.`
      : `${reason} YTMDL prüft gerade an einem einzelnen Titel, ob die Sperre aufgehoben ist.`
  }
  if (!resumeKnown(pause)) {
    return extraction
      ? `${reason} YTMDL prüft am nächsten Titel, ob wieder Tonspuren verfügbar sind. Hilft meist ein Update des Servers.`
      : `${reason} YTMDL prüft am nächsten Titel, ob die Sperre aufgehoben ist.`
  }
  const until = formatResume(pause.resumes_at, now, timeZone)
  return extraction
    ? `${reason} Downloads pausieren bis ${until}, dann wird erneut geprüft. Hilft meist ein Update des Servers.`
    : `${reason} Downloads pausieren bis ${until}, dann wird erneut geprüft.`
}

/** The short state shown in place of an estimate. */
export function pauseEtaText(pause: ProviderPause, now: Date = new Date(), timeZone?: string): string {
  const name = PROVIDER_NAMES[pause.provider] ?? pause.provider
  const extraction = EXTRACTION_CODES.has(pause.reason_code)
  if (resumeKnown(pause)) {
    const until = formatResume(pause.resumes_at, now, timeZone)
    return extraction ? `Keine Tonspuren, pausiert bis ${until}` : `${name} pausiert bis ${until}`
  }
  return extraction ? 'Tonspuren werden erneut geprüft' : `${name} wird erneut geprüft`
}
