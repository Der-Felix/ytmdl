import { describe, expect, it } from 'bun:test'
import { render, screen } from '@testing-library/react'

import { NextUpCard } from './NextUpCard'
import type { NextUpJob } from '@/types/api'

const sampleNextJobs: NextUpJob[] = [
  {
    job_id: 'job-next-1',
    artist: 'Metallica',
    release: 'Master of Puppets',
    open_tracks: 8,
    total_tracks: 8,
    cover_url: 'https://example.com/cover.jpg',
  },
  {
    job_id: 'job-next-2',
    artist: 'Iron Maiden',
    release: 'The Number of the Beast',
    open_tracks: 1,
    total_tracks: 8,
  },
]

describe('NextUpCard', () => {
  it('renders empty state when queue has no next jobs', () => {
    render(<NextUpCard jobs={[]} />)

    expect(screen.getByText('Keine anstehenden Aufträge')).toBeDefined()
    expect(screen.getByText('Keine')).toBeDefined()
  })

  it('renders next-up jobs in exact priority order with track count badges', () => {
    render(<NextUpCard jobs={sampleNextJobs} />)

    expect(screen.getByText('Metallica')).toBeDefined()
    expect(screen.getByText('Master of Puppets')).toBeDefined()
    expect(screen.getByText('8 Titel offen')).toBeDefined()

    expect(screen.getByText('Iron Maiden')).toBeDefined()
    expect(screen.getByText('The Number of the Beast')).toBeDefined()
    expect(screen.getByText('1 Titel offen')).toBeDefined()

    expect(screen.getByText('2 in Vorschau')).toBeDefined()
  })

  it('names a job without a label an unknown job, not an album', () => {
    // The label names any kind of job (artist, playlist, single track).
    render(<NextUpCard jobs={[{ job_id: 'job-unlabelled', artist: '', release: '', open_tracks: 3, total_tracks: 3 }]} />)

    expect(screen.getByText('Unbekannter Auftrag')).toBeDefined()
    expect(screen.queryByText('Unbekanntes Album')).toBeNull()
  })

  it('renders "Anzahl unbekannt" when open_tracks is missing or invalid', () => {
    const jobsWithMissingTracks = [
      {
        job_id: 'job-unknown-1',
        artist: 'Pink Floyd',
        release: 'The Wall',
        open_tracks: undefined as unknown as number,
        total_tracks: 26,
      },
      {
        job_id: 'job-unknown-2',
        artist: 'Led Zeppelin',
        release: 'Led Zeppelin IV',
        open_tracks: NaN,
        total_tracks: 8,
      },
    ]

    render(<NextUpCard jobs={jobsWithMissingTracks} />)

    const unknownBadges = screen.getAllByText('Anzahl unbekannt')
    expect(unknownBadges.length).toBe(2)
    expect(screen.queryByText('0 Titel offen')).toBeNull()
  })
})
