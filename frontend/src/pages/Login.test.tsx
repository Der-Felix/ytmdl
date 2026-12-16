import { afterEach, describe, expect, test, mock } from 'bun:test'
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'

import { ApiError } from '@/lib/api/client'
import type { SetupRequest } from '@/types/api'

import { Login } from '@/pages/Login'
import { AuthProvider } from '@/hooks/useAuth'

const admin = {
  id: 'user_1',
  username: 'admin',
  display_name: 'Admin User',
  role: 'admin',
  enabled: true,
  created_at: new Date().toISOString(),
  updated_at: new Date().toISOString(),
}
let setupError: Error | null = null
const setupCalls: SetupRequest[] = []

// Mock getAuthStatus
mock.module('@/lib/api/auth', () => ({
  getAuthStatus: async () => ({
    setup_required: true,
    authenticated: false,
    user: null,
  }),
  setupAdmin: async (body: SetupRequest) => {
    setupCalls.push(body)
    if (setupError) throw setupError
    return admin
  },
  login: async () => ({
    id: 'user_1',
    username: 'admin',
    display_name: 'Admin User',
    role: 'admin',
    enabled: true,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
  }),
  logout: async () => {},
  getMe: async () => ({
    id: 'user_1',
    username: 'admin',
    display_name: 'Admin User',
    role: 'admin',
    enabled: true,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
  }),
}))

afterEach(() => {
  cleanup()
  setupError = null
  setupCalls.length = 0
})

function fillSetup(token: string) {
  fireEvent.change(screen.getByLabelText('Setup-Token'), { target: { value: token } })
  fireEvent.change(screen.getByLabelText('Benutzername'), { target: { value: 'admin' } })
  fireEvent.change(screen.getByLabelText('Passwort', { exact: true }), { target: { value: 'fixture-password' } })
  fireEvent.change(screen.getByLabelText('Passwort bestätigen'), { target: { value: 'fixture-password' } })
  fireEvent.click(screen.getByRole('button', { name: 'Administrator erstellen' }))
}

describe('Login Page', () => {
  test('renders setup form when setup is required', async () => {
    render(
      <AuthProvider>
        <Login />
      </AuthProvider>,
    )

    // Initially or after loading, finds Ersteinrichtung
    const heading = await screen.findByText(/YTMDL Ersteinrichtung/i)
    expect(heading).toBeDefined()
    expect(screen.getByText(/Administrator erstellen/i)).toBeDefined()

    // Brand logo should be rendered
    const logo = screen.getByTestId('brand-logo')
    expect(logo).toBeDefined()
    expect(logo.getAttribute('src')).toBe('/logo-mark.png')
  })

  test('asks for the setup token from the server log and sends it', async () => {
    render(
      <AuthProvider>
        <Login />
      </AuthProvider>,
    )
    const field = await screen.findByLabelText('Setup-Token')
    expect(field.getAttribute('autocomplete')).toBe('one-time-code')
    expect(field.hasAttribute('required')).toBe(true)
    expect(field.getAttribute('data-1p-ignore')).not.toBeNull()
    const help = document.getElementById(field.getAttribute('aria-describedby') ?? '')
    expect(help?.textContent).toContain('Container-Log')

    fillSetup('  0123abcd  ')
    await waitFor(() => expect(setupCalls).toHaveLength(1))
    expect(setupCalls[0]!.setup_token).toBe('0123abcd')
  })

  test('refuses an empty token without asking the server', async () => {
    render(
      <AuthProvider>
        <Login />
      </AuthProvider>,
    )
    await screen.findByLabelText('Setup-Token')
    fillSetup('   ')
    // A field of blanks passes the browser's own required check.
    expect(await screen.findByRole('alert')).toBeDefined()
    expect(setupCalls).toHaveLength(0)
    expect(screen.getByLabelText('Setup-Token').getAttribute('aria-invalid')).toBe('true')
  })

  test('shows a refused token at the field', async () => {
    setupError = new ApiError({ code: 'SETUP_TOKEN_INVALID', message: 'Das Setup-Token fehlt oder ist falsch.', status: 403 })
    render(
      <AuthProvider>
        <Login />
      </AuthProvider>,
    )
    await screen.findByLabelText('Setup-Token')
    fillSetup('wrong')
    const alert = await screen.findByRole('alert')
    expect(alert.textContent).toContain('Setup-Token')
    const field = screen.getByLabelText('Setup-Token')
    expect(field.getAttribute('aria-invalid')).toBe('true')
    expect(field.getAttribute('aria-describedby')).toContain(alert.id)
  })
})
