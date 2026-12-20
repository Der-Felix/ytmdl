import type { ReactNode } from 'react'
import { X } from 'lucide-react'

import { Badge } from '@/components/ui/badge'
import { cn } from '@/lib/utils'

/** One active filter with a button that removes it. */
export function FilterChip({
  children,
  removeLabel,
  onRemove,
  className,
}: {
  children: ReactNode
  removeLabel: string
  onRemove: () => void
  className?: string
}) {
  return (
    <Badge
      variant="outline"
      className={cn('gap-1.5 py-0.5 px-2 text-xs bg-muted/90 text-foreground border-border', className)}
    >
      {children}
      <button type="button" onClick={onRemove} className="hover:text-foreground" aria-label={removeLabel}>
        <X className="size-3" />
      </button>
    </Badge>
  )
}

/** The sort menu of a list. */
export function SortSelect({
  value,
  onChange,
  children,
}: {
  value: string
  onChange: (value: string) => void
  children: ReactNode
}) {
  return (
    <div className="flex items-center gap-2">
      <span className="text-muted-foreground/80">Sortierung:</span>
      <select
        aria-label="Sortierung"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className="bg-card border border-border rounded px-2 py-1 text-xs text-foreground/80 focus:outline-none focus:border-accent"
      >
        {children}
      </select>
    </div>
  )
}
