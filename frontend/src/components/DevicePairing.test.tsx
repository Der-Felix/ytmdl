import { afterEach, expect, test } from 'bun:test'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { DevicePairing } from './DevicePairing'

const originalFetch = globalThis.fetch
const setURL = (url: string) => (window as unknown as { happyDOM: { setURL(url: string): void } }).happyDOM.setURL(url)
afterEach(() => {
  cleanup()
  globalThis.fetch = originalFetch
  window.history.replaceState(null, '', '/')
  setURL('http://localhost/')
})

// Compares the nodes outside expect(): a failed toBe() on a DOM node prints the
// whole tree, which takes seconds and runs the test into its time limit while
// waitFor() still waits for the focus effect.
const hasFocus = (element: HTMLElement) => document.activeElement === element

const previewBody = { data: { device_name: 'Apple TV', expires_at: new Date(Date.now() + 240_000).toISOString(), requested_at: new Date(Date.now() - 60_000).toISOString(), source_address: '192.0.2.44' } }
function mockServer(calls: { url: string; body: unknown }[]) {
  globalThis.fetch = (async (input, init) => {
    calls.push({ url: String(input), body: init?.body ? JSON.parse(String(init.body)) : null })
    expect(init?.method).toBe('POST')
    if (String(input).endsWith('/preview')) return new Response(JSON.stringify(previewBody), { headers: { 'Content-Type': 'application/json' } })
    return new Response(null, { status: 204 })
  }) as typeof fetch
}

test('a code from a link shows only its first half and needs the last four characters typed', async () => {
  setURL('http://localhost/profile?device_code=ABCD-EFGH')
  document.cookie = 'ytmdl_csrf=fixture-csrf; path=/'
  const calls: { url: string; body: unknown }[] = []
  mockServer(calls)
  const { container } = render(<DevicePairing />)
  await waitFor(() => expect(window.location.search).toBe(''))
  expect(container.textContent).toContain('ABCD-')
  expect(container.innerHTML).not.toContain('EFGH')
  expect(screen.queryByLabelText('Code vom gewünschten Gerät')).toBeNull()
  const suffix = screen.getByLabelText('Letzte vier Zeichen vom Gerät') as HTMLInputElement
  expect(suffix.value).toBe('')
  expect(calls).toHaveLength(0)

  fireEvent.change(suffix, { target: { value: 'efgx' } })
  fireEvent.submit(suffix.form!)
  expect((await screen.findByRole('alert')).textContent).toContain('Es wurde nichts gesendet')
  expect(calls).toHaveLength(0)

  fireEvent.change(suffix, { target: { value: 'efgh' } })
  fireEvent.submit(suffix.form!)
  await screen.findByText('Apple TV anmelden?')
  expect(calls).toEqual([{ url: '/api/v1/auth/device/preview', body: { user_code: 'ABCDEFGH' } }])
  expect(screen.getByText('Nur bestätigen, wenn du die Anmeldung gerade selbst an deinem Gerät gestartet hast.')).toBeTruthy()
  expect(screen.getByText('192.0.2.44')).toBeTruthy()
  expect(screen.getByText('(vom Gerät selbst gewählt)')).toBeTruthy()

  // Enter in the field again does not approve anything.
  fireEvent.submit(suffix.form!)
  expect(calls).toHaveLength(1)
  fireEvent.click(screen.getByRole('button', { name: 'Dieses Gerät ausdrücklich freigeben' }))
  await screen.findByRole('status')
  expect(calls.map((call) => call.url)).toEqual(['/api/v1/auth/device/preview', '/api/v1/auth/device/confirm'])
  expect(calls[1].body).toEqual({ user_code: 'ABCDEFGH' })
})

test('a sign-in the user did not start can be denied', async () => {
  setURL('http://localhost/profile?device_code=ABCD-EFGH')
  document.cookie = 'ytmdl_csrf=fixture-csrf; path=/'
  const calls: { url: string; body: unknown }[] = []
  mockServer(calls)
  render(<DevicePairing />)
  const suffix = screen.getByLabelText('Letzte vier Zeichen vom Gerät')
  fireEvent.change(suffix, { target: { value: 'EFGH' } })
  fireEvent.click(screen.getByRole('button', { name: 'Code abgleichen' }))
  await screen.findByText('Apple TV anmelden?')
  fireEvent.click(screen.getByRole('button', { name: 'Ablehnen' }))
  expect((await screen.findByRole('status')).textContent).toContain('Anmeldung abgelehnt')
  expect(calls.map((call) => call.url)).toEqual(['/api/v1/auth/device/preview', '/api/v1/auth/device/deny'])
})

test('a malformed code in the link is dropped calmly and manual entry still works', async () => {
  setURL('http://localhost/profile?device_code=AB%3Cscript%3E')
  const calls: { url: string; body: unknown }[] = []
  mockServer(calls)
  const { container } = render(<DevicePairing />)
  await waitFor(() => expect(window.location.search).toBe(''))
  expect(screen.getByRole('status').textContent).toContain('unvollständig oder ungültig')
  expect(container.innerHTML).not.toContain('script')
  expect((screen.getByLabelText('Code vom gewünschten Gerät') as HTMLInputElement).value).toBe('')
  expect(screen.queryByRole('alert')).toBeNull()
  expect(calls).toHaveLength(0)
})

test('typing the whole code by hand needs an explicit confirmation', async () => {
  document.cookie = 'ytmdl_csrf=fixture-csrf; path=/'
  const calls: { url: string; body: unknown }[] = []
  mockServer(calls)
  render(<DevicePairing />)
  fireEvent.change(screen.getByLabelText('Code vom gewünschten Gerät'), { target: { value: 'abcd-efgh' } })
  fireEvent.click(screen.getByRole('button', { name: 'Gerät prüfen' }))
  await screen.findByText('Apple TV anmelden?')
  expect(calls).toHaveLength(1)
  fireEvent.click(screen.getByRole('button', { name: 'Dieses Gerät ausdrücklich freigeben' }))
  await screen.findByRole('status')
  expect(calls.map((call) => call.url)).toEqual(['/api/v1/auth/device/preview', '/api/v1/auth/device/confirm'])
})

test('changing a previewed code removes the approval action', async () => {
  document.cookie = 'ytmdl_csrf=fixture-csrf; path=/'
  globalThis.fetch = (async () => new Response(JSON.stringify({ data: { device_name: 'Apple TV', expires_at: '2026-10-04T12:00:00Z' } }), { headers: { 'Content-Type': 'application/json' } })) as typeof fetch
  render(<DevicePairing />)
  const input = screen.getByLabelText('Code vom gewünschten Gerät')
  fireEvent.change(input, { target: { value: 'ABCD-EFGH' } })
  fireEvent.click(screen.getByRole('button', { name: 'Gerät prüfen' }))
  await screen.findByText('Apple TV anmelden?')
  await waitFor(() => expect((input as HTMLInputElement).disabled).toBe(false))
  fireEvent.change(input, { target: { value: 'WXYZ-2345' } })
  expect(screen.queryByRole('button', { name: 'Dieses Gerät ausdrücklich freigeben' })).toBeNull()
})

test('after the check the focus lands on the confirmation heading, never on the approve button', async () => {
  setURL('http://localhost/profile?device_code=ABCD-EFGH')
  document.cookie = 'ytmdl_csrf=fixture-csrf; path=/'
  const calls: { url: string; body: unknown }[] = []
  mockServer(calls)
  render(<DevicePairing />)
  const suffix = screen.getByLabelText('Letzte vier Zeichen vom Gerät') as HTMLInputElement
  suffix.focus()
  fireEvent.change(suffix, { target: { value: 'EFGH' } })
  fireEvent.submit(suffix.form!)
  const heading = await screen.findByRole('heading', { name: 'Apple TV anmelden?' })
  await waitFor(() => expect(hasFocus(heading)).toBe(true))
  expect(hasFocus(screen.getByRole('button', { name: 'Dieses Gerät ausdrücklich freigeben' }))).toBe(false)
  fireEvent.click(screen.getByRole('button', { name: 'Ablehnen' }))
  await screen.findByRole('status')
  await waitFor(() => expect(hasFocus(screen.getByLabelText('Code vom gewünschten Gerät'))).toBe(true))
  expect(calls).toHaveLength(2)
})
