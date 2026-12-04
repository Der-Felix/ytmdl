import type { ReactNode } from 'react'

import { AuthContext, type AuthContextValue } from '@/contexts/auth-context'
import type { Role } from '@/types/api'

/** A signed-in account of the given role, for components that read useAuth. */
function authAs(role: Role): AuthContextValue {
  const now = new Date().toISOString()
  return {
    user: {
      id: `usr-${role}`,
      username: role,
      display_name: role,
      role,
      enabled: true,
      created_at: now,
      updated_at: now,
      last_login_at: null,
    },
    role,
    isAdmin: role === 'admin',
    setupRequired: false,
    loading: false,
    error: null,
    login: async () => {
      throw new Error('not used in tests')
    },
    setup: async () => {
      throw new Error('not used in tests')
    },
    logout: async () => {},
    refresh: async () => {},
    setUser: () => {},
  }
}

/** Wraps a tree in a signed-in account of the given role. */
export function AsRole({ role, children }: { role: Role; children: ReactNode }) {
  return <AuthContext.Provider value={authAs(role)}>{children}</AuthContext.Provider>
}
