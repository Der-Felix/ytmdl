// The Content-Security-Policy in the browser checks: the policies as
// frontend/nginx.conf sends them (the backend's tests hold the single image to
// the same text), and a collector that fails a run on any violation.
import fs from 'node:fs'

export function policies() {
  const conf = fs.readFileSync(new URL('../../frontend/nginx.conf', import.meta.url), 'utf8')
  const block = /map \$uri \$ytmdl_csp \{([\s\S]*?)\n\}/.exec(conf)
  if (!block) throw new Error('frontend/nginx.conf has no $ytmdl_csp map')
  const entries = Object.fromEntries(
    [...block[1].matchAll(/^\s*(\S+)\s+"([^"]*)";/gm)].map((m) => [m[1], m[2]]),
  )
  if (!entries.default || !entries['~^/api/']) throw new Error('frontend/nginx.conf lacks a policy')
  return { document: entries.default, api: entries['~^/api/'] }
}

// The headers nginx adds to a response for the given path.
export function securityHeaders(pathname) {
  const { document, api } = policies()
  return {
    'Content-Security-Policy': pathname.startsWith('/api/') ? api : document,
    'X-Frame-Options': 'SAMEORIGIN',
    'X-Content-Type-Options': 'nosniff',
  }
}

// Collects every violation in the context's pages: the securitypolicyviolation
// event and the browser's console message (which also covers violations the
// event does not reach, such as a blocked worker). Call before the first page
// opens; read .violations at the end.
export async function watchViolations(context, label) {
  const violations = []
  await context.exposeBinding('__ytmdlCSPViolation', (_source, text) => {
    violations.push(text)
  })
  await context.addInitScript(() => {
    document.addEventListener('securitypolicyviolation', (event) => {
      window.__ytmdlCSPViolation(
        event.effectiveDirective + ' blocked ' + (event.blockedURI || 'inline') +
          ' at ' + location.pathname + (event.sample ? ' (' + event.sample.slice(0, 60) + ')' : ''),
      )
    })
  })
  const consoleSeen = (message) => {
    const text = message.text()
    if (/Content[ -]Security[ -]Policy/i.test(text)) violations.push('console: ' + text.slice(0, 300))
  }
  context.on('page', (page) => page.on('console', consoleSeen))
  for (const page of context.pages()) page.on('console', consoleSeen)
  return {
    violations,
    assertNone() {
      if (violations.length) {
        throw new Error(label + ': Content-Security-Policy violations:\n  ' + [...new Set(violations)].join('\n  '))
      }
    },
  }
}
