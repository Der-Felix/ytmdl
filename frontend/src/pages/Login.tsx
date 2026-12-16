import { useState, type FormEvent } from 'react'

import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Panel } from '@/components/ui/panel'
import { useAuth } from '@/hooks/useAuth'
import { Link,useNavigate } from '@/lib/router'
import { ApiError, errorMessage } from '@/lib/api/client'

export function Login() {
  const { setupRequired, login, setup, loading } = useAuth()
  const navigate = useNavigate()

  const [username, setUsername] = useState('')
  const [displayName, setDisplayName] = useState('')
  const [password, setPassword] = useState('')
  const [confirmPassword, setConfirmPassword] = useState('')
  const [setupToken, setSetupToken] = useState('')
  const [tokenInvalid, setTokenInvalid] = useState(false)
  const [submitting, setSubmitting] = useState(false)
  const [formError, setFormError] = useState<string | null>(null)

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault()
    setFormError(null)
    setTokenInvalid(false)

    if (setupRequired && !setupToken.trim()) {
      setTokenInvalid(true)
      setFormError('Bitte gib das Setup-Token aus dem Server-Log ein.')
      return
    }

    if (!username.trim()) {
      setFormError('Bitte gib einen Benutzernamen ein.')
      return
    }
    if (username.trim().length < 3) {
      setFormError('Der Benutzername muss mindestens 3 Zeichen lang sein.')
      return
    }
    if (!password) {
      setFormError('Bitte gib ein Passwort ein.')
      return
    }

    if (setupRequired) {
      if (password.length < 8) {
        setFormError('Das Passwort muss mindestens 8 Zeichen lang sein.')
        return
      }
      if (password !== confirmPassword) {
        setFormError('Die Passwörter stimmen nicht überein.')
        return
      }
    }

    try {
      setSubmitting(true)
      if (setupRequired) {
        await setup({
          username: username.trim(),
          display_name: displayName.trim() || undefined,
          password,
          setup_token: setupToken.trim(),
        })
      } else {
        await login({
          username: username.trim(),
          password,
        })
      }
      // The login form is shown in place of whatever page was requested, so
      // that page (a device pairing link with its code, for example) appears
      // by itself once the session exists. Only a visit to the login address
      // itself has nowhere to return to.
      if (window.location.pathname === '/login') navigate('/')
    } catch (err) {
      if (err instanceof ApiError && (err.code === 'SETUP_TOKEN_INVALID' || err.code === 'SETUP_TOKEN_UNAVAILABLE')) {
        setTokenInvalid(true)
      }
      setFormError(errorMessage(err))
    } finally {
      setSubmitting(false)
    }
  }

  if (loading) {
    return (
      <div className="flex min-h-[70vh] items-center justify-center">
        <div className="h-8 w-8 animate-spin rounded-full border-2 border-primary border-t-transparent" />
      </div>
    )
  }

  return (
    <div className="flex min-h-[75vh] flex-col items-center justify-center px-4 py-12">
      <div className="w-full max-w-md space-y-6">
 <Link href="/offline" className="block rounded-lg border border-border p-3 text-center text-sm hover:bg-secondary focus-visible:outline-2 focus-visible:outline-ring">Gespeicherte Offline-Musik öffnen</Link>
        <div className="text-center space-y-3">
          <div className="mx-auto flex items-center justify-center">
            <img
              src="/logo-mark.png"
              alt=""
              aria-hidden="true"
              data-testid="brand-logo"
              className="h-14 w-14 object-contain"
            />
          </div>
          <h1 className="font-heading text-2xl font-bold tracking-tight text-foreground sm:text-3xl">
            {setupRequired ? 'YTMDL Ersteinrichtung' : 'Anmelden bei YTMDL'}
          </h1>
          <p className="text-sm text-muted-foreground">
            {setupRequired
              ? 'Erstelle das initiale Administrator-Konto für deine Musikbibliothek.'
              : 'Gib deine Zugangsdaten ein, um fortzufahren.'}
          </p>
        </div>

        <Panel className="p-6 sm:p-8">
          <form onSubmit={handleSubmit} className="space-y-4">
            {formError && (
              <div
                id="login-error"
                role="alert"
                className="rounded-xl border border-destructive/30 bg-destructive/10 p-3.5 text-sm text-destructive"
              >
                {formError}
              </div>
            )}

            {setupRequired && (
              <div className="space-y-1.5">
                <Label htmlFor="setup-token">Setup-Token</Label>
                <Input
                  id="setup-token"
                  name="setup_token"
                  type="text"
                  autoComplete="one-time-code"
                  autoCapitalize="none"
                  autoCorrect="off"
                  spellCheck={false}
                  data-1p-ignore
                  data-lpignore="true"
                  data-bwignore
                  autoFocus
                  required
                  value={setupToken}
                  onChange={(e) => setSetupToken(e.target.value)}
                  aria-invalid={tokenInvalid || undefined}
                  aria-describedby={tokenInvalid && formError ? 'setup-token-help login-error' : 'setup-token-help'}
                  className="font-mono"
                  disabled={submitting}
                />
                <p id="setup-token-help" className="text-xs text-muted-foreground">
                  Der Server schreibt das Token bei jedem Start ohne Konto in sein Container-Log (Zeile mit
                  „setup_token“). Bei getrennten Backend- und Frontend-Containern zeigt es auch <code className="font-mono">ytmdlctl setup-token</code>.
                </p>
              </div>
            )}

            <div className="space-y-1.5">
              <Label htmlFor="username">Benutzername</Label>
              <div className="relative">
                <Input
                  id="username"
                  type="text"
                  autoComplete="username"
                  autoFocus={!setupRequired}
                  required
                  value={username}
                  onChange={(e) => setUsername(e.target.value)}
                  placeholder="z. B. admin"
                  disabled={submitting}
                />
              </div>
            </div>

            {setupRequired && (
              <div className="space-y-1.5">
                <Label htmlFor="display-name">Anzeigename (optional)</Label>
                <Input
                  id="display-name"
                  type="text"
                  autoComplete="name"
                  value={displayName}
                  onChange={(e) => setDisplayName(e.target.value)}
                  placeholder="z. B. Administrator"
                  disabled={submitting}
                />
              </div>
            )}

            <div className="space-y-1.5">
              <Label htmlFor="password">Passwort</Label>
              <Input
                id="password"
                type="password"
                autoComplete={setupRequired ? 'new-password' : 'current-password'}
                required
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder={setupRequired ? 'Mindestens 8 Zeichen' : 'Passwort'}
                disabled={submitting}
              />
            </div>

            {setupRequired && (
              <div className="space-y-1.5">
                <Label htmlFor="confirm-password">Passwort bestätigen</Label>
                <Input
                  id="confirm-password"
                  type="password"
                  autoComplete="new-password"
                  required
                  value={confirmPassword}
                  onChange={(e) => setConfirmPassword(e.target.value)}
                  placeholder="Passwort wiederholen"
                  disabled={submitting}
                />
              </div>
            )}

            <Button
              type="submit"
              variant="default"
              className="w-full mt-2"
              disabled={submitting}
            >
              {submitting
                ? 'Wird verarbeitet...'
                : setupRequired
                  ? 'Administrator erstellen'
                  : 'Anmelden'}
            </Button>
          </form>
        </Panel>
      </div>
    </div>
  )
}
