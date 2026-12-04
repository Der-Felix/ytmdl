/**
 * Filling the subscriptions with an AI assistant: the prompt that hands the
 * subscribed artists to ChatGPT, Claude or another assistant, and the parser
 * that reads the names back out of its answer.
 *
 * Nothing here talks to an AI service. The admin copies the prompt into the
 * assistant of their choice and pastes the answer back.
 */

/** How many artists the prompt asks for. */
export const SUGGESTION_COUNT = 30

/** The most names one paste is checked for; the rest are dropped. */
export const MAX_PASTED_NAMES = 200

/** A name longer than this, or with more words, is a sentence, not an artist. */
const MAX_NAME_LENGTH = 80
const MAX_NAME_WORDS = 6

/**
 * The prompt for the assistant. The artists are sorted so that two copies of
 * the same library produce the same text.
 */
export function buildArtistPrompt(artistNames: string[], wish = ''): string {
  const names = [...new Set(artistNames.map((name) => name.trim()).filter(Boolean))].sort(
    (a, b) => a.localeCompare(b, 'de', { sensitivity: 'base' }),
  )
  const focus = wish.trim()

  const lines = [
    `Ich sammle Musik und habe diese ${names.length} Künstler abonniert.`,
    `Schlag mir ${SUGGESTION_COUNT} weitere Künstler vor, die zu diesem Geschmack passen.`,
  ]
  if (focus) lines.push(`Mein Wunsch dazu: ${focus}`)
  lines.push(
    '',
    'So soll deine Antwort aussehen:',
    '- Nur Künstlernamen, ein Name pro Zeile.',
    '- Keine Künstler, die schon in meiner Liste stehen.',
    '- Keine Nummern, Überschriften, Erklärungen oder Genres.',
    '- Schreib die Namen so, wie sie bei Deezer oder Spotify stehen.',
    '',
    'Meine Künstler:',
    ...names,
  )
  return lines.join('\n')
}

const BULLET = /^\s*(?:[-*•·–—>]+|\d{1,3}\s*[.):]|\(\d{1,3}\))\s*/
const EMPHASIS = /\*\*|__|`/g
const QUOTES = /^["'„“”‚‘’«»]+|["'„“”‚‘’«»]+$/g
// An explanation after the name: "Name – passt wegen …", "Name: Indie-Pop".
const EXPLANATION = /\s+[–—-]\s+.*$|:\s+.*$/
// A trailing note in brackets: "Name (Deutschrap)".
const TRAILING_NOTE = /\s*[([][^)\]]*[)\]]\s*$/

/**
 * The artist names in an assistant's answer.
 *
 * Assistants rarely keep exactly to "one name per line": they number the list,
 * add bullets, bold text, a heading or a short reason after each name. Those
 * are stripped, and so are an opening and a closing sentence set apart by a
 * blank line. A short answer that puts the names on one line separated by
 * commas is split at the commas; a longer one is not, because a name such as
 * "Earth, Wind & Fire" contains a comma itself.
 */
export function parseArtistNames(text: string): string[] {
  // Blocks are separated by blank lines. An assistant sets its opening and
  // closing sentence apart from the list ("Hier sind ein paar Vorschläge:",
  // "Viel Spaß beim Reinhören!"), so a block of a single line is dropped as
  // soon as another block holds an actual list.
  const blocks = text
    .split(/\r?\n\s*\r?\n/)
    .map((block) =>
      block
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter(Boolean),
    )
    .filter((block) => block.length > 0)
  const hasList = blocks.some((block) => block.length >= 3)
  let lines = blocks.filter((block) => !hasList || block.length > 1).flat()

  if (lines.length < 3 && lines.some((line) => /[,;]/.test(line))) {
    lines = lines.flatMap((line) => line.split(/[,;]/))
  }

  const seen = new Set<string>()
  const names: string[] = []
  for (const raw of lines) {
    if (raw.startsWith('#') || raw.endsWith(':')) continue // a heading

    const name = raw
      .replace(BULLET, '')
      .replace(EMPHASIS, '')
      .replace(EXPLANATION, '')
      .replace(TRAILING_NOTE, '')
      .replace(QUOTES, '')
      .replace(/\s+/g, ' ')
      .trim()
    if (!name || name.length > MAX_NAME_LENGTH) continue
    if (name.split(' ').length > MAX_NAME_WORDS) continue

    const key = name.toLocaleLowerCase('de')
    if (seen.has(key)) continue
    seen.add(key)
    names.push(name)
  }
  return names
}
