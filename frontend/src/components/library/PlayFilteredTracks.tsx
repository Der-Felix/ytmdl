import { useEffect, useRef, useState } from 'react'
import { Loader2, Play, Shuffle } from 'lucide-react'

import { Button } from '@/components/ui/button'
import { usePlayerActions } from '@/hooks/usePlayer'
import type { QueueContext } from '@/lib/audio/types'
import { loadFilteredTracks, PLAY_ALL_CAP } from '@/lib/library-play-all'
import type { TrackQuery } from '@/lib/library-play-all'
import { notifyError } from '@/lib/notify'
import { cn } from '@/lib/utils'
import { formatNumber } from '@/lib/utils/format'

/**
 * "Alle abspielen" and "Zufällig" above the library's title list: they play
 * what the current filter returns, up to PLAY_ALL_CAP titles.
 */
export function PlayFilteredTracks({ query, total, context, className }: { query: TrackQuery; total: number; context: QueueContext; className?: string }) {
  const { playAlbum, playShuffled } = usePlayerActions()
  const [busy, setBusy] = useState<'play' | 'shuffle' | null>(null)
  const request = useRef<AbortController | null>(null)
  useEffect(() => () => request.current?.abort(), [])

  const start = async (mode: 'play' | 'shuffle') => {
    request.current?.abort()
    const controller = new AbortController()
    request.current = controller
    setBusy(mode)
    try {
      const tracks = await loadFilteredTracks(query, controller.signal)
      if (controller.signal.aborted || tracks.length === 0) return
      if (mode === 'shuffle') playShuffled(tracks, context)
      else playAlbum(tracks, 0, context)
    } catch (error) {
      if (!controller.signal.aborted) notifyError('Die Titel konnten nicht geladen werden', error)
    } finally {
      if (request.current === controller) {
        request.current = null
        setBusy(null)
      }
    }
  }

  const capped = total > PLAY_ALL_CAP
  return (
    <div className={cn('flex flex-wrap items-center gap-2', className)}>
      <Button variant="default" size="sm" disabled={busy !== null || total === 0} onClick={() => void start('play')}>
        {busy === 'play' ? <Loader2 className="animate-spin" aria-hidden /> : <Play className="fill-current" aria-hidden />}
        Alle abspielen
      </Button>
      <Button size="sm" disabled={busy !== null || total === 0} onClick={() => void start('shuffle')}>
        {busy === 'shuffle' ? <Loader2 className="animate-spin" aria-hidden /> : <Shuffle aria-hidden />}
        Zufällig
      </Button>
      <span className={cn('text-xs text-muted-foreground tabular-nums', capped && 'lg:hidden')}>{formatNumber(total)} Titel</span>
      {capped && (
        <span className="figures hidden text-xs text-muted-foreground lg:inline">
          {`Spielt die ersten ${formatNumber(PLAY_ALL_CAP)} von ${formatNumber(total)} Titeln`}
        </span>
      )}
    </div>
  )
}
