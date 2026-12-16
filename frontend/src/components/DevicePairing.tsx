import { useEffect, useRef, useState, type FormEvent } from 'react'
import { ShieldAlertIcon, TvIcon } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Panel, PanelHeader } from '@/components/ui/panel'
import { errorMessage, request, requestVoid } from '@/lib/api/client'

interface Preview { device_name: string; expires_at: string; requested_at?: string; source_address?: string }

// The device shows eight characters from the base32 alphabet as ABCD-EFGH.
const normalize = (value: string) => value.toUpperCase().replace(/[-\s]/g, '')
const isDeviceCode = (value: string) => /^[A-Z2-7]{8}$/.test(value)

interface LinkCode { first: string; second: string }

// A code from a link (the QR code on the device) is never trusted on its own:
// anyone can send such a link. Only its first half is shown; the user proves
// they are looking at the device by typing the last four characters.
function readLinkCode(): { link: LinkCode | null; malformed: boolean } {
  const raw = new URLSearchParams(window.location.search).get('device_code')
  if (raw === null) return { link: null, malformed: false }
  const code = normalize(raw.slice(0, 20))
  if (!isDeviceCode(code)) return { link: null, malformed: true }
  return { link: { first: code.slice(0, 4), second: code.slice(4) }, malformed: false }
}

function removeCodeFromAddress() {
  const url = new URL(window.location.href)
  if (!url.searchParams.has('device_code')) return
  url.searchParams.delete('device_code')
  // Keep the entry's state: the router counts in-app history there.
  window.history.replaceState(window.history.state, '', `${url.pathname}${url.search}${url.hash}`)
}

// Full width and wrapping on narrow screens, the usual button from sm up.
const decisionButton = 'h-auto min-h-10 w-full whitespace-normal py-2 text-center sm:h-10 sm:w-auto sm:whitespace-nowrap sm:py-0'

const timeFormat = new Intl.DateTimeFormat('de-DE', { dateStyle: 'short', timeStyle: 'medium' })

function remainingText(ms: number) {
  const seconds = Math.max(0, Math.floor(ms / 1000))
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')} min`
}

export function DevicePairing() {
  const [initial] = useState(readLinkCode)
  const [link, setLink] = useState<LinkCode | null>(initial.link)
  const [malformedLink, setMalformedLink] = useState(initial.malformed)
  const [code, setCode] = useState('')
  const [suffix, setSuffix] = useState('')
  const [preview, setPreview] = useState<Preview | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [outcome, setOutcome] = useState<'confirmed' | 'denied' | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const headingRef = useRef<HTMLHeadingElement>(null)
  const inputRef = useRef<HTMLInputElement>(null)
  // Where the focus goes after the next render: the controls that held it
  // are disabled or removed by then, and it must not fall back to <body>.
  const focusNext = useRef<'heading' | 'input' | null>(null)

  useEffect(() => {
    const target = focusNext.current
    if (!target) return
    focusNext.current = null
    // Never the approve button: a second Enter must not approve.
    if (target === 'heading') headingRef.current?.focus()
    else inputRef.current?.focus()
  })

  // The code is in memory now; it does not stay in the address bar or history.
  useEffect(removeCodeFromAddress, [])

  useEffect(() => {
    if (!preview) return
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [preview])

  const fullCode = link ? link.first + link.second : normalize(code)
  const remaining = preview ? Date.parse(preview.expires_at) - now : 0
  const expired = preview !== null && remaining <= 0

  function reset() { setPreview(null); setOutcome(null); setError(null) }

  async function inspect(event: FormEvent) {
    event.preventDefault()
    // Enter in the field only ever runs this step, never the decision.
    if (busy || preview) return
    setError(null); setOutcome(null)
    if (link) {
      const typed = normalize(suffix)
      if (typed.length !== 4) { setError('Bitte die letzten vier Zeichen vom Gerät eingeben.'); return }
      if (typed !== link.second) {
        setError('Die Zeichen passen nicht zum Code aus dem Link. Es wurde nichts gesendet. Prüfe den Code auf deinem Gerät oder tippe ihn ganz ein.')
        return
      }
    }
    setBusy(true)
    try {
      const result = await request<Preview>('/auth/device/preview', { method: 'POST', body: { user_code: fullCode } })
      focusNext.current = 'heading'
      setNow(Date.now()); setPreview(result)
    }
    catch (failure) { focusNext.current = 'input'; setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  function finish(result: 'confirmed' | 'denied') {
    setPreview(null); setCode(''); setSuffix(''); setLink(null); setOutcome(result)
  }

  async function decide(action: 'confirm' | 'deny') {
    setBusy(true); setError(null)
    try {
      await requestVoid(`/auth/device/${action}`, { method: 'POST', body: { user_code: fullCode } })
      focusNext.current = 'input'
      finish(action === 'confirm' ? 'confirmed' : 'denied')
    } catch (failure) { focusNext.current = 'input'; setError(errorMessage(failure)); setPreview(null) }
    finally { setBusy(false) }
  }

  function typeWholeCode() {
    setLink(null); setSuffix(''); setMalformedLink(false); reset()
  }

  return (
    <section aria-labelledby="device-pairing-heading" className="space-y-3">
      <PanelHeader title={<span id="device-pairing-heading">Apple TV & Geräte anmelden</span>} description="Bestätige den kurzen Code auf einem Gerät, das bereits angemeldet ist." />
      <Panel className="space-y-4 p-6">
        {malformedLink && <p role="status" className="text-sm text-muted-foreground">Der Code aus dem Link ist unvollständig oder ungültig. Bitte den Code von deinem Gerät hier eintippen.</p>}
        {link ? (
          <form onSubmit={inspect} className="max-w-md space-y-3">
            <p className="text-sm">
              Code aus dem Link: <span className="font-mono font-medium tracking-wider">{link.first}-····</span>
            </p>
            <Label htmlFor="device-code-suffix">Letzte vier Zeichen vom Gerät</Label>
            <p id="device-code-suffix-hint" className="text-xs text-muted-foreground">Schau auf den Bildschirm deines Geräts und tippe die vier Zeichen nach dem Bindestrich ab.</p>
            <Input ref={inputRef} id="device-code-suffix" aria-describedby="device-code-suffix-hint" value={suffix} placeholder="····" autoCapitalize="characters" autoComplete="off" spellCheck={false} maxLength={4} disabled={busy} className="max-w-32 font-mono tracking-wider" onChange={(event) => { setSuffix(event.target.value.toUpperCase()); reset() }} />
            <div className="flex flex-wrap gap-2">
              <Button type="submit" disabled={busy || preview !== null || normalize(suffix).length !== 4}>Code abgleichen</Button>
              <Button type="button" variant="ghost" disabled={busy} onClick={typeWholeCode}>Code stattdessen ganz eintippen</Button>
            </div>
          </form>
        ) : (
          <form onSubmit={inspect} className="max-w-md space-y-3">
            <Label htmlFor="device-code">Code vom gewünschten Gerät</Label>
            <Input ref={inputRef} id="device-code" value={code} placeholder="ABCD-EFGH" autoCapitalize="characters" autoComplete="off" spellCheck={false} maxLength={20} disabled={busy} onChange={(event) => { setCode(event.target.value.toUpperCase()); reset() }} />
            <Button type="submit" disabled={busy || preview !== null || normalize(code).length !== 8}>Gerät prüfen</Button>
          </form>
        )}
        {preview && <div className="space-y-3 rounded-xl border border-primary/20 bg-primary/5 p-4">
          <h3 ref={headingRef} tabIndex={-1} className="flex items-center gap-2 rounded-sm font-medium break-all outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"><TvIcon className="h-5 w-5 shrink-0" aria-hidden="true" />{preview.device_name} anmelden?</h3>
          <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-sm">
            <dt className="text-muted-foreground">Gerätename</dt>
            <dd className="break-all">{preview.device_name} <span className="text-muted-foreground">(vom Gerät selbst gewählt)</span></dd>
            {preview.requested_at && <><dt className="text-muted-foreground">Angefragt</dt><dd className="tabular-nums">{timeFormat.format(new Date(preview.requested_at))}</dd></>}
            {preview.source_address && <><dt className="text-muted-foreground">Von Adresse</dt><dd className="break-all font-mono">{preview.source_address}</dd></>}
            <dt className="text-muted-foreground">Gültig noch</dt>
            <dd className="tabular-nums">{expired ? 'abgelaufen' : remainingText(remaining)}</dd>
          </dl>
          <p className="flex items-start gap-2 rounded-lg border border-warning/30 bg-warning/10 p-3 text-sm font-medium text-foreground">
            <ShieldAlertIcon className="mt-0.5 h-4 w-4 shrink-0 text-warning" aria-hidden="true" />
            Nur bestätigen, wenn du die Anmeldung gerade selbst an deinem Gerät gestartet hast.
          </p>
          <p className="text-sm text-muted-foreground">Das Gerät erhält die Rechte deines Kontos, einschließlich Verwaltungsrechten bei einem Administratorkonto. Du kannst seine Sitzung hier im Profil jederzeit beenden.</p>
          {expired
            ? <p role="alert" className="text-sm text-destructive">Der Code ist abgelaufen. Bitte am Gerät einen neuen anfordern.</p>
            : <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
                <Button type="button" disabled={busy} className={decisionButton} onClick={() => decide('confirm')}>Dieses Gerät ausdrücklich freigeben</Button>
                <Button type="button" variant="destructive" disabled={busy} className={decisionButton} onClick={() => decide('deny')}>Ablehnen</Button>
              </div>}
        </div>}
        {error && <p role="alert" className="text-sm text-destructive">{error}</p>}
        {outcome === 'confirmed' && <p role="status" className="text-sm text-muted-foreground">Gerät freigegeben. Die Anmeldung wird auf dem Gerät abgeschlossen; die Sitzung erscheint nach dem Aktualisieren im Profil.</p>}
        {outcome === 'denied' && <p role="status" className="text-sm text-muted-foreground">Anmeldung abgelehnt. Das Gerät erhält keinen Zugang; die Anmeldung dort ist beendet.</p>}
      </Panel>
    </section>
  )
}
