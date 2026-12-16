import { afterEach, beforeEach, expect, it } from 'bun:test'

// Other test files replace '@/lib/api/settings' with mock.module, and bun
// shares that replacement across files of one run; the query string loads
// this module itself.
const { getHealth } = (await import('./settings.ts?real')) as typeof import('./settings')

let originalFetch: typeof fetch
let seen: RequestInit | undefined

beforeEach(() => {
  originalFetch = globalThis.fetch
  globalThis.fetch = (async (_url: RequestInfo | URL, init?: RequestInit) => {
    seen = init
    return new Response(JSON.stringify({ data: { status: 'ok', checks: { database: { ok: true } } } }), {
      status: 200,
      headers: { 'Content-Type': 'application/json' },
    })
  }) as typeof fetch
})

afterEach(() => {
  globalThis.fetch = originalFetch
})

// The health answer depends on the session. One fetched before the sign-in
// (status and database only) must never be served from a cache afterwards.
it('asks for the health answer past every cache', async () => {
  const health = await getHealth()
  expect(seen?.cache).toBe('no-store')
  // A signed-out answer has no version; the type allows that.
  expect(health.version).toBeUndefined()
})
