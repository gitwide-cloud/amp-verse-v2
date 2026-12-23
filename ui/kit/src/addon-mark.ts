// Add-on icons: one letter and the AMP bolt, like the app's own "A⚡V" icon.
// The letter is the add-on's first letter; if another add-on already has it, its second letter.
// Official add-ons keep a fixed letter, so their launcher icons and the in-app marks agree.

export const OFFICIAL_LETTERS: Record<string, string> = {
  cast: 'C', remote: 'R', lab: 'L', downloader: 'D', podcasts: 'P', dj: 'J', discord: 'B', updater: 'U',
}

export interface Named { id: string, name: string }

const letters = (name: string) => [...name.normalize('NFKD').toUpperCase()].filter(c => /\p{L}|\p{N}/u.test(c))

/** A letter for each add-on: official ones first, then the rest by id, so the choice doesn't depend on list order. */
export function addonLetters(list: Named[], manifest: Record<string, string | undefined> = {}): Map<string, string> {
  const out = new Map<string, string>()
  const taken = new Set<string>()
  const pick = (a: Named, wanted?: string) => {
    if (out.has(a.id)) return
    const own = letters(a.name)
    const l = wanted ?? own.find((c, i) => i < 2 && !taken.has(c)) ?? own[0] ?? '?'
    out.set(a.id, l); taken.add(l)
  }
  const sorted = [...list].sort((a, b) => a.id.localeCompare(b.id))
  for (const a of sorted) if (OFFICIAL_LETTERS[a.id]) pick(a, OFFICIAL_LETTERS[a.id])
  for (const a of sorted) { const m = manifest[a.id]?.trim().toUpperCase(); if (m && m.length === 1) pick(a, m) }
  for (const a of sorted) pick(a)
  return out
}

export const BOLT = 'M44 0 L10 56 H30 L16 100 L52 40 H32 Z'

export interface MarkColors { tileTop: string, tileBottom: string, rim: string, chromeTop: string, chromeMid: string, chromeBottom: string, bolt: string }

/** Launcher colours: the same as the app icon. */
export const LAUNCHER: MarkColors = {
  tileTop: '#2a2d33', tileBottom: '#0d0e11', rim: '#ffb21a', chromeTop: '#ffffff', chromeMid: '#9aa3ad', chromeBottom: '#e6eaef', bolt: '#ffd229',
}

/** The icon as SVG in a 100×100 box. `glow` adds the gold glow of the launcher icon (too soft for small sizes). */
export function addonIconSvg(letter: string, c: MarkColors, opts: { glow?: boolean, id?: string, font?: string } = {}): string {
  const id = (opts.id ?? 'am').replace(/[^a-z0-9_-]/gi, '')
  const font = opts.font ?? `Saira, 'Arial Black', 'Segoe UI Black', Impact, sans-serif`
  const esc = letter.replace(/[<>&"']/g, '')
  const glow = opts.glow
    ? `<filter id="${id}g" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation="2.4" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter>`
    : ''
  const f = opts.glow ? ` filter="url(#${id}g)"` : ''
  return `<svg viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg" aria-hidden="true">`
    + `<defs><linearGradient id="${id}t" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${c.tileTop}"/><stop offset="1" stop-color="${c.tileBottom}"/></linearGradient>`
    + `<linearGradient id="${id}c" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${c.chromeTop}"/><stop offset=".55" stop-color="${c.chromeMid}"/><stop offset="1" stop-color="${c.chromeBottom}"/></linearGradient>${glow}</defs>`
    + `<rect x="5" y="5" width="90" height="90" rx="21" fill="url(#${id}t)" stroke="${c.rim}" stroke-width="3"${f}/>`
    + `<text x="41" y="71" text-anchor="middle" font-family="${font}" font-style="italic" font-weight="900" font-size="58" fill="url(#${id}c)">${esc}</text>`
    + `<path d="${BOLT}" transform="translate(59 25) scale(.5)" fill="${c.bolt}"${f}/>`
    + `</svg>`
}
