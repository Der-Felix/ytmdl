import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import {
  AlertCircleIcon,
  CheckCircle2Icon,
  CheckIcon,
  ClipboardPasteIcon,
  CopyIcon,
  ExternalLinkIcon,
  Loader2Icon,
  SparklesIcon,
} from 'lucide-react'

import { Cover } from '@/components/music/Cover'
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
import { Input } from '@/components/ui/input'
import { Progress } from '@/components/ui/progress'
import {
  MAX_PASTED_NAMES,
  SUGGESTION_COUNT,
  buildArtistPrompt,
  parseArtistNames,
} from '@/lib/ai-fill'
import { errorMessage, isAbortError } from '@/lib/api/client'
import {
  MAX_MATCH_NAMES,
  matchSubscriptionNames,
  subscribe,
} from '@/lib/api/subscriptions'
import { cn } from '@/lib/utils'
import { formatNumber, pluralize } from '@/lib/utils/format'
import type { NameMatch, NameMatchCandidate, NameMatchStatus } from '@/types/api'

/** The provider the names are looked up on; subscriptions are Deezer artists. */
const PROVIDER = 'deezer'

interface SubscriptionAiDialogProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** The names of every subscribed artist, for the prompt. */
  artistNames: string[]
  /** Called once new subscriptions were created. */
  onSubscribed: () => void
}

type Stage = 'compose' | 'checking' | 'review' | 'subscribing' | 'done'

/** The choice made for one matched name. */
interface Choice {
  index: number
  checked: boolean
}

interface Outcome {
  created: number
  errors: { name: string; error: string }[]
}

/** The order the review lists the names in: what needs a decision first. */
const STATUS_ORDER: Record<NameMatchStatus, number> = {
  ambiguous: 0,
  matched: 1,
  failed: 2,
  not_found: 3,
  subscribed: 4,
}

/**
 * Filling the subscriptions with an AI assistant.
 *
 * Step one copies a prompt with every subscribed artist for ChatGPT, Claude or
 * any other assistant. Step two takes the answer back: each name is looked up
 * on Deezer, and nothing is subscribed until the admin has seen which artist
 * every name was matched to.
 */
export function SubscriptionAiDialog({
  open,
  onOpenChange,
  artistNames,
  onSubscribed,
}: SubscriptionAiDialogProps) {
  const [stage, setStage] = useState<Stage>('compose')
  const [wish, setWish] = useState('')
  const [copyState, setCopyState] = useState<'idle' | 'copied' | 'failed'>('idle')
  const [answer, setAnswer] = useState('')
  const [progress, setProgress] = useState({ done: 0, total: 0 })
  const [matches, setMatches] = useState<NameMatch[]>([])
  const [duplicates, setDuplicates] = useState(0)
  const [choices, setChoices] = useState<Record<number, Choice>>({})
  const [outcome, setOutcome] = useState<Outcome | null>(null)
  const [error, setError] = useState<string | null>(null)
  const abortRef = useRef<AbortController | null>(null)
  const promptRef = useRef<HTMLTextAreaElement>(null)

  const prompt = useMemo(() => buildArtistPrompt(artistNames, wish), [artistNames, wish])
  const parsedNames = useMemo(() => parseArtistNames(answer), [answer])
  const namesToCheck = parsedNames.slice(0, MAX_PASTED_NAMES)

  useEffect(() => () => abortRef.current?.abort(), [])

  function reset() {
    abortRef.current?.abort()
    abortRef.current = null
    setStage('compose')
    setCopyState('idle')
    setAnswer('')
    setProgress({ done: 0, total: 0 })
    setMatches([])
    setDuplicates(0)
    setChoices({})
    setOutcome(null)
    setError(null)
  }

  function handleOpenChange(next: boolean) {
    if (!next) reset()
    onOpenChange(next)
  }

  async function copyPrompt() {
    try {
      await navigator.clipboard.writeText(prompt)
      setCopyState('copied')
    } catch {
      // Without a secure context or the permission the clipboard refuses;
      // the text is then shown selected for a manual copy.
      setCopyState('failed')
      requestAnimationFrame(() => promptRef.current?.select())
    }
  }

  async function checkNames() {
    const names = namesToCheck
    if (names.length === 0) return

    const controller = new AbortController()
    abortRef.current = controller
    setError(null)
    setStage('checking')
    setProgress({ done: 0, total: names.length })

    const found: NameMatch[] = []
    let dropped = parsedNames.length - names.length
    try {
      for (let start = 0; start < names.length; start += MAX_MATCH_NAMES) {
        const chunk = names.slice(start, start + MAX_MATCH_NAMES)
        const result = await matchSubscriptionNames(
          { provider: PROVIDER, names: chunk },
          controller.signal,
        )
        found.push(...result.matches)
        dropped += result.duplicates
        setProgress({ done: start + chunk.length, total: names.length })
      }
    } catch (err) {
      if (isAbortError(err)) return
      setError(errorMessage(err))
      setStage('compose')
      return
    }

    const ordered = found
      .map((match, position) => ({ match, position }))
      .sort(
        (a, b) =>
          STATUS_ORDER[a.match.status] - STATUS_ORDER[b.match.status] ||
          a.position - b.position,
      )
      .map(({ match }) => match)

    const initial: Record<number, Choice> = {}
    ordered.forEach((match, i) => {
      if (match.selected < 0) return
      initial[i] = { index: match.selected, checked: match.status === 'matched' }
    })

    setMatches(ordered)
    setDuplicates(dropped)
    setChoices(initial)
    setStage('review')
  }

  const chosen = useMemo(
    () =>
      matches.flatMap((match, i) => {
        const choice = choices[i]
        const candidate = choice ? match.candidates[choice.index] : undefined
        if (!choice?.checked || !candidate || candidate.subscription_id) return []
        return [{ match, candidate }]
      }),
    [matches, choices],
  )

  const counts = useMemo(() => {
    const result: Record<NameMatchStatus, number> = {
      matched: 0,
      ambiguous: 0,
      subscribed: 0,
      not_found: 0,
      failed: 0,
    }
    for (const match of matches) result[match.status] += 1
    return result
  }, [matches])

  async function subscribeChosen() {
    // Two names can lead to the same artist; it is subscribed once.
    const unique = [...new Map(chosen.map((item) => [item.candidate.source_id, item])).values()]
    if (unique.length === 0) return

    const controller = new AbortController()
    abortRef.current = controller
    setError(null)
    setStage('subscribing')
    setProgress({ done: 0, total: unique.length })

    const result: Outcome = { created: 0, errors: [] }
    for (const [i, { candidate }] of unique.entries()) {
      try {
        await subscribe(
          {
            provider: PROVIDER,
            artist_source_id: candidate.source_id,
            artist_name: candidate.name,
            artist_image_url: candidate.image_url,
          },
          controller.signal,
        )
        result.created += 1
      } catch (err) {
        if (isAbortError(err)) return
        result.errors.push({ name: candidate.name, error: errorMessage(err) })
      }
      setProgress({ done: i + 1, total: unique.length })
    }

    setOutcome(result)
    setStage('done')
    if (result.created > 0) onSubscribed()
  }

  function choose(position: number, patch: Partial<Choice>) {
    setChoices((current) => {
      const previous = current[position]
      if (!previous) return current
      return { ...current, [position]: { ...previous, ...patch } }
    })
  }

  const busy = stage === 'checking' || stage === 'subscribing'

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent className="flex max-h-[88vh] max-w-2xl flex-col">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <SparklesIcon className="size-5 text-primary" />
            Mit KI ergänzen
          </DialogTitle>
          <DialogDescription>
            {stage === 'compose' &&
              'Gib deine Künstler an ChatGPT, Claude oder eine andere KI und lass dir passende vorschlagen.'}
            {stage === 'checking' && 'Die Namen werden bei Deezer gesucht.'}
            {stage === 'review' &&
              'Prüfe, welcher Künstler zu jedem Namen gefunden wurde. Abonniert wird erst, wenn du bestätigst.'}
            {stage === 'subscribing' && 'Die ausgewählten Künstler werden abonniert.'}
            {stage === 'done' && 'Fertig.'}
          </DialogDescription>
        </DialogHeader>

        <div className="-mx-6 flex-1 space-y-5 overflow-y-auto px-6 py-1">
          {error && (
            <div
              role="alert"
              className="flex items-start gap-2.5 rounded-xl border border-destructive/30 bg-destructive/10 p-3 text-xs text-destructive"
            >
              <AlertCircleIcon className="mt-0.5 size-4 shrink-0" />
              <span>{error}</span>
            </div>
          )}

          {stage === 'compose' && (
            <>
              <Step number={1} title="Liste für die KI kopieren">
                <p className="text-sm text-muted-foreground">
                  Der Text enthält deine {pluralize(artistNames.length, 'Künstler', 'Künstler')}{' '}
                  und bittet um {SUGGESTION_COUNT} Vorschläge, einen Namen pro Zeile.
                </p>
                <div className="flex flex-col gap-2 sm:flex-row">
                  <Input
                    value={wish}
                    onChange={(e) => {
                      setWish(e.target.value)
                      setCopyState('idle')
                    }}
                    placeholder="Wunsch, optional: z. B. mehr Deutschrap aus den 2000ern"
                    aria-label="Wunsch an die KI"
                    maxLength={200}
                  />
                  <Button
                    onClick={() => void copyPrompt()}
                    disabled={artistNames.length === 0}
                    className="shrink-0 gap-1.5"
                  >
                    {copyState === 'copied' ? (
                      <CheckIcon className="size-4" />
                    ) : (
                      <CopyIcon className="size-4" />
                    )}
                    {copyState === 'copied' ? 'Kopiert' : 'Für KI kopieren'}
                  </Button>
                </div>
                {copyState === 'failed' && (
                  <p className="text-xs text-warning">
                    Der Browser hat das Kopieren nicht erlaubt. Der Text unten ist markiert: kopiere
                    ihn mit Strg+C oder ⌘C.
                  </p>
                )}
                <details className="group" open={copyState === 'failed'}>
                  <summary className="cursor-pointer text-xs text-muted-foreground select-none hover:text-foreground">
                    Text ansehen
                  </summary>
                  <textarea
                    ref={promptRef}
                    readOnly
                    value={prompt}
                    rows={8}
                    aria-label="Text für die KI"
                    className="mt-2 w-full resize-y rounded-xl border border-input bg-muted px-3.5 py-2.5 font-mono text-xs text-foreground outline-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                  />
                </details>
              </Step>

              <Step number={2} title="Antwort der KI einfügen">
                <textarea
                  value={answer}
                  onChange={(e) => setAnswer(e.target.value)}
                  rows={7}
                  placeholder={'Die Antwort hier einfügen, ein Künstler pro Zeile.\nNummern, Aufzählungszeichen und kurze Erklärungen werden entfernt.'}
                  aria-label="Antwort der KI"
                  className="w-full resize-y rounded-xl border border-input bg-muted px-3.5 py-2.5 text-sm text-foreground outline-none placeholder:text-muted-foreground focus-visible:border-primary/50 focus-visible:bg-secondary focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                />
                <p className="text-xs text-muted-foreground tabular-nums" aria-live="polite">
                  {parsedNames.length === 0
                    ? 'Noch keine Namen erkannt.'
                    : `${pluralize(parsedNames.length, 'Name', 'Namen')} erkannt.`}
                  {parsedNames.length > MAX_PASTED_NAMES &&
                    ` Geprüft werden die ersten ${MAX_PASTED_NAMES}.`}
                </p>
              </Step>
            </>
          )}

          {busy && (
            <div className="space-y-3 py-6" aria-live="polite">
              <div className="flex items-center gap-2 text-sm text-foreground">
                <Loader2Icon className="size-4 animate-spin text-primary" />
                <span className="tabular-nums">
                  {stage === 'checking'
                    ? `${formatNumber(progress.done)} von ${formatNumber(progress.total)} Namen geprüft`
                    : `${formatNumber(progress.done)} von ${formatNumber(progress.total)} abonniert`}
                </span>
              </div>
              <Progress
                value={progress.total > 0 ? (progress.done / progress.total) * 100 : null}
              />
              {stage === 'checking' && (
                <p className="text-xs text-muted-foreground">
                  Deezer begrenzt die Anfragen, darum dauert das bei vielen Namen etwas.
                </p>
              )}
            </div>
          )}

          {stage === 'review' && (
            <div className="space-y-3">
              <div className="flex flex-wrap gap-1.5 text-xs">
                <Badge variant="success">{counts.matched} gefunden</Badge>
                {counts.ambiguous > 0 && (
                  <Badge variant="warning">{counts.ambiguous} zur Auswahl</Badge>
                )}
                {counts.subscribed > 0 && (
                  <Badge variant="neutral">{counts.subscribed} schon abonniert</Badge>
                )}
                {counts.not_found > 0 && (
                  <Badge variant="neutral">{counts.not_found} nicht gefunden</Badge>
                )}
                {counts.failed > 0 && (
                  <Badge variant="destructive">{counts.failed} Suche fehlgeschlagen</Badge>
                )}
                {duplicates > 0 && (
                  <Badge variant="outline">{duplicates} doppelt, übersprungen</Badge>
                )}
              </div>

              {matches.length === 0 ? (
                <p className="py-6 text-center text-sm text-muted-foreground">
                  Keiner der Namen konnte geprüft werden.
                </p>
              ) : (
                <ul className="divide-y divide-border overflow-hidden rounded-xl border border-border">
                  {matches.map((match, position) => (
                    <MatchRow
                      key={`${position}-${match.name}`}
                      match={match}
                      choice={choices[position]}
                      onChange={(patch) => choose(position, patch)}
                    />
                  ))}
                </ul>
              )}
            </div>
          )}

          {stage === 'done' && outcome && (
            <div className="space-y-4">
              <div className="flex items-start gap-3 rounded-xl border border-success/30 bg-success/10 p-4 text-success">
                <CheckCircle2Icon className="mt-0.5 size-5 shrink-0" />
                <div className="space-y-1">
                  <p className="text-sm font-semibold">
                    {pluralize(outcome.created, 'Künstler', 'Künstler')} abonniert
                  </p>
                  <p className="text-xs text-success/85">
                    Die neuen Abos folgen den Standard-Einstellungen für Abonnements und werden
                    gleich das erste Mal geprüft.
                  </p>
                </div>
              </div>
              {outcome.errors.length > 0 && (
                <div className="space-y-1.5">
                  <p className="text-xs font-semibold text-destructive">Nicht abonniert:</p>
                  <ul className="space-y-1 rounded-xl border border-destructive/20 bg-destructive/5 p-3 text-xs text-destructive">
                    {outcome.errors.map((item) => (
                      <li key={item.name}>
                        {item.name}: {item.error}
                      </li>
                    ))}
                  </ul>
                </div>
              )}
            </div>
          )}
        </div>

        <DialogFooter className="gap-2 border-t border-border pt-4 sm:gap-2">
          {stage === 'compose' && (
            <>
              <Button variant="ghost" onClick={() => handleOpenChange(false)}>
                Abbrechen
              </Button>
              <Button
                onClick={() => void checkNames()}
                disabled={namesToCheck.length === 0}
                className="gap-1.5"
              >
                <ClipboardPasteIcon className="size-4" />
                {namesToCheck.length > 0
                  ? `${pluralize(namesToCheck.length, 'Namen', 'Namen')} prüfen`
                  : 'Namen prüfen'}
              </Button>
            </>
          )}

          {busy && (
            <Button variant="ghost" onClick={() => handleOpenChange(false)}>
              Abbrechen
            </Button>
          )}

          {stage === 'review' && (
            <>
              <Button variant="ghost" onClick={() => setStage('compose')}>
                Zurück
              </Button>
              <Button
                onClick={() => void subscribeChosen()}
                disabled={chosen.length === 0}
                className="gap-1.5"
              >
                <CheckIcon className="size-4" />
                {chosen.length > 0
                  ? `${pluralize(chosen.length, 'Künstler', 'Künstler')} abonnieren`
                  : 'Nichts ausgewählt'}
              </Button>
            </>
          )}

          {stage === 'done' && <Button onClick={() => handleOpenChange(false)}>Fertig</Button>}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function Step({
  number,
  title,
  children,
}: {
  number: number
  title: string
  children: ReactNode
}) {
  return (
    <section className="space-y-3" aria-labelledby={`ai-fill-step-${number}`}>
      <h3
        id={`ai-fill-step-${number}`}
        className="flex items-center gap-2.5 text-sm font-semibold text-foreground"
      >
        <span className="flex size-6 items-center justify-center rounded-full bg-accent text-xs font-semibold text-accent-foreground tabular-nums">
          {number}
        </span>
        {title}
      </h3>
      <div className="space-y-2.5 pl-8.5">{children}</div>
    </section>
  )
}

function MatchRow({
  match,
  choice,
  onChange,
}: {
  match: NameMatch
  choice: Choice | undefined
  onChange: (patch: Partial<Choice>) => void
}) {
  const candidate: NameMatchCandidate | undefined = choice
    ? match.candidates[choice.index]
    : undefined
  const alreadySubscribed = Boolean(candidate?.subscription_id)
  const selectable = Boolean(candidate) && !alreadySubscribed
  const checked = selectable && Boolean(choice?.checked)
  const renamed =
    candidate && candidate.name.toLocaleLowerCase('de') !== match.name.toLocaleLowerCase('de')
  // The list of other candidates is open where a choice is needed and one
  // click away where the match is clear.
  const canPick = match.candidates.length > 1 && Boolean(choice)
  const [picking, setPicking] = useState(match.status === 'ambiguous')

  return (
    <li
      className={cn(
        'flex items-center gap-3 px-3 py-2.5',
        !selectable && 'bg-muted/40',
      )}
    >
      <Checkbox
        checked={checked}
        disabled={!selectable}
        onCheckedChange={(value) => onChange({ checked: value === true })}
        aria-label={`${candidate?.name ?? match.name} abonnieren`}
      />
      <Cover
        src={candidate?.image_url}
        alt=""
        shape="circle"
        className={cn('size-9 shrink-0 sm:size-10', !candidate && 'opacity-60')}
      />
      <div className="min-w-0 flex-1 space-y-1">
        <div className="flex min-w-0 items-center gap-1.5">
          <span
            className={cn(
              'truncate text-sm font-medium',
              candidate ? 'text-foreground' : 'text-muted-foreground',
            )}
          >
            {candidate?.name ?? match.name}
          </span>
          {candidate?.source_url && (
            <a
              href={candidate.source_url}
              target="_blank"
              rel="noreferrer"
              className="shrink-0 text-muted-foreground hover:text-foreground focus-ring rounded"
              aria-label={`${candidate.name} bei Deezer öffnen`}
            >
              <ExternalLinkIcon className="size-3.5" />
            </a>
          )}
        </div>
        <p className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-muted-foreground tabular-nums">
          {/* On a phone the status moves under the name, where it does not
              take the width the name needs. */}
          <MatchBadge
            status={match.status}
            alreadySubscribed={alreadySubscribed}
            className="sm:hidden"
          />
          <span className="min-w-0 truncate">
            {[
              renamed ? `Eingegeben: ${match.name}` : null,
              candidate?.fans ? `${formatNumber(candidate.fans)} Fans` : null,
              match.status === 'failed' ? match.error : null,
            ]
              .filter(Boolean)
              .join(' · ') || ' '}
          </span>
          {canPick && !picking && (
            <button
              type="button"
              onClick={() => setPicking(true)}
              className="shrink-0 rounded underline decoration-border underline-offset-2 hover:text-foreground hover:decoration-current focus-ring"
            >
              Anderen wählen
            </button>
          )}
        </p>
        {canPick && picking && choice && (
          <select
            value={choice.index}
            onChange={(e) => {
              const index = Number(e.target.value)
              onChange({ index, checked: !match.candidates[index]?.subscription_id })
            }}
            aria-label={`Künstler für ${match.name} wählen`}
            className="w-full max-w-sm rounded-lg border border-border bg-background px-2 py-1 text-xs text-foreground focus-ring"
          >
            {match.candidates.map((option, index) => (
              <option key={option.source_id} value={index}>
                {option.name}
                {option.fans ? ` · ${formatNumber(option.fans)} Fans` : ''}
                {option.subscription_id ? ' · schon abonniert' : ''}
              </option>
            ))}
          </select>
        )}
      </div>
      <MatchBadge
        status={match.status}
        alreadySubscribed={alreadySubscribed}
        className="hidden sm:inline-flex"
      />
    </li>
  )
}

function MatchBadge({
  status,
  alreadySubscribed,
  className,
}: {
  status: NameMatchStatus
  alreadySubscribed: boolean
  className?: string
}) {
  const [variant, label] = alreadySubscribed
    ? (['neutral', 'Schon abonniert'] as const)
    : MATCH_BADGES[status]
  return (
    <Badge variant={variant} className={className}>
      {label}
    </Badge>
  )
}

const MATCH_BADGES: Record<
  NameMatchStatus,
  readonly ['success' | 'warning' | 'neutral' | 'destructive', string]
> = {
  matched: ['success', 'Gefunden'],
  ambiguous: ['warning', 'Auswahl'],
  subscribed: ['neutral', 'Schon abonniert'],
  not_found: ['neutral', 'Nicht gefunden'],
  failed: ['destructive', 'Fehlgeschlagen'],
}
