import { describe, expect, it } from 'bun:test'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'

import { DragDropManager, StyleInjector } from '@dnd-kit/dom'

// The policy as nginx sends it; the backend's webapp tests keep its copy equal.
function documentPolicy(): string {
  const conf = readFileSync(new URL('../../nginx.conf', import.meta.url), 'utf8')
  const map = /map \$uri \$ytmdl_csp \{([\s\S]*?)\n\}/.exec(conf)
  const policy = map && /^\s*default\s+"([^"]*)";/m.exec(map[1]!)
  if (!policy) throw new Error('nginx.conf has no $ytmdl_csp default')
  return policy[1]!
}

function directive(policy: string, name: string): string[] {
  const entry = policy
    .split(';')
    .map((part) => part.trim().split(/\s+/))
    .find((parts) => parts[0] === name)
  return entry ? entry.slice(1) : []
}

describe('Content-Security-Policy', () => {
  // The queue's drag and drop (@dnd-kit/dom) inserts <style> elements with
  // fixed text. The policy allows exactly these by their hashes. When an update
  // of the library changes a text, this fails: put the new hashes into
  // frontend/nginx.conf and backend/internal/webapp (DocumentPolicy).
  it('allows exactly the styles drag and drop inserts', () => {
    const manager = new DragDropManager()
    const injector = manager.registry.plugins.get(StyleInjector) as unknown as {
      registeredRules: Map<string, boolean>
    }
    const hashes = [...injector.registeredRules.keys()].map(
      (css) => `'sha256-${createHash('sha256').update(css).digest('base64')}'`,
    )
    manager.destroy()
    expect(hashes.length).toBeGreaterThan(0)
    const allowed = directive(documentPolicy(), 'style-src').filter((source) => source.startsWith("'sha256-"))
    expect([...allowed].sort()).toEqual([...hashes].sort())
  })

  it('allows no inline or evaluated code', () => {
    const policy = documentPolicy()
    expect(policy).not.toContain("'unsafe-inline'")
    expect(policy).not.toContain("'unsafe-eval'")
    expect(directive(policy, 'script-src')).toEqual(["'self'", "'wasm-unsafe-eval'"])
    // Some installations are reached over plain HTTP in the LAN.
    expect(policy).not.toContain('upgrade-insecure-requests')
  })
})
