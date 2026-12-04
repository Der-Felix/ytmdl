import { describe, expect, it } from 'bun:test'

import { buildArtistPrompt, parseArtistNames, SUGGESTION_COUNT } from './ai-fill'

describe('buildArtistPrompt', () => {
  it('lists every artist once, sorted, after the instructions', () => {
    const prompt = buildArtistPrompt(['Zara Larsson', 'ABBA', ' Ärzte ', 'ABBA'])
    expect(prompt).toContain('diese 3 Künstler')
    expect(prompt).toContain(`${SUGGESTION_COUNT} weitere Künstler`)
    expect(prompt.endsWith('Meine Künstler:\nABBA\nÄrzte\nZara Larsson')).toBe(true)
    expect(prompt).not.toContain('Mein Wunsch')
  })

  it('adds the wish when there is one', () => {
    expect(buildArtistPrompt(['ABBA'], '  mehr Deutschrap  ')).toContain(
      'Mein Wunsch dazu: mehr Deutschrap',
    )
  })
})

describe('parseArtistNames', () => {
  it('reads one name per line', () => {
    expect(parseArtistNames('Kraftklub\nAnnenMayKantereit\n\nBilderbuch\n')).toEqual([
      'Kraftklub',
      'AnnenMayKantereit',
      'Bilderbuch',
    ])
  })

  it('strips numbering, bullets, emphasis, quotes and explanations', () => {
    const answer = [
      'Hier sind ein paar Vorschläge:',
      '## Deutschrap',
      '1. **Casper** – rauer Indie-Rap',
      '2) "Marteria"',
      '- Kummer (Chemnitz)',
      '* Haftbefehl: Straßenrap aus Offenbach',
      '• Ok Kid',
    ].join('\n')
    expect(parseArtistNames(answer)).toEqual(['Casper', 'Marteria', 'Kummer', 'Haftbefehl', 'Ok Kid'])
  })

  it('drops an opening and a closing sentence set apart from the list', () => {
    const answer = [
      'Gern! Hier kommen Vorschläge',
      '',
      '1. Casper',
      '2. Kummer',
      '3. Ok Kid',
      '',
      'Viel Spaß beim Reinhören!',
    ].join('\n')
    expect(parseArtistNames(answer)).toEqual(['Casper', 'Kummer', 'Ok Kid'])
  })

  it('keeps every group of a list sorted into genres', () => {
    const answer = 'Deutschrap:\nCasper\nKummer\n\nIndie:\nKraftklub\nBilderbuch'
    expect(parseArtistNames(answer)).toEqual(['Casper', 'Kummer', 'Kraftklub', 'Bilderbuch'])
  })

  it('keeps hyphens and commas that belong to a name', () => {
    expect(parseArtistNames('Run-D.M.C.\nEarth, Wind & Fire\nAC/DC')).toEqual([
      'Run-D.M.C.',
      'Earth, Wind & Fire',
      'AC/DC',
    ])
  })

  it('splits a short comma separated answer', () => {
    expect(parseArtistNames('Casper, Marteria; Kummer')).toEqual(['Casper', 'Marteria', 'Kummer'])
  })

  it('drops repeated names and sentences', () => {
    expect(
      parseArtistNames(
        'Casper\ncasper\nIch hoffe, diese Vorschläge gefallen dir und passen zu deiner Sammlung.\nKummer',
      ),
    ).toEqual(['Casper', 'Kummer'])
  })
})
