import { afterEach, describe, expect, it } from 'bun:test'
import { cleanup, fireEvent, render, screen } from '@testing-library/react'

import { DownloadButton } from './DownloadButton'
import { Toaster } from '@/components/ui/toast'
import { ApiError } from '@/lib/api/client'

const LIMIT_MESSAGE =
  'Du hast bereits 50 wartende Aufträge, mehr sind pro Benutzer nicht erlaubt. Als wartend zählt jeder nicht abgeschlossene Auftrag, an dem gerade kein Download läuft, und jeder pausierte. Warte, bis einige fertig sind, oder brich wartende Aufträge ab.'

function limitReached(): Promise<never> {
  return Promise.reject(new ApiError({ code: 'JOB_LIMIT_REACHED', message: LIMIT_MESSAGE, status: 409 }))
}

afterEach(cleanup)

describe('DownloadButton at the limit of waiting jobs', () => {
  it('shows the server message under a labelled button', async () => {
    render(<DownloadButton label="Release herunterladen" start={limitReached} />)
    fireEvent.click(screen.getByRole('button', { name: /Release herunterladen/ }))
    const alert = await screen.findByRole('alert')
    expect(alert.textContent).toBe(LIMIT_MESSAGE)
  })

  it('reports the message as a toast for an icon-only button', async () => {
    render(
      <>
        <Toaster />
        <DownloadButton iconOnly size="sm" label="„Titel“ herunterladen" start={limitReached} />
      </>,
    )
    fireEvent.click(screen.getByRole('button', { name: '„Titel“ herunterladen' }))
    const alert = await screen.findByRole('alert')
    expect(alert.textContent).toContain('Download nicht gestartet')
    expect(alert.textContent).toContain('50 wartende Aufträge')
  })
})
