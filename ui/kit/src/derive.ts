// Fills in colours a skin didn't set, from the colours it did set.
// A skin only has to choose the core colours (surfaces, text, accent). Anything an add-on screen
// needs (deck colours, the text colour on a coloured fill) is worked out here so it matches,
// and so text on it stays readable. Pure functions: no DOM.

type RGB = [number, number, number]

export function parseColor(input: string): RGB | null {
  const s = input.trim().toLowerCase()
  let m = s.match(/^#([0-9a-f]{3,8})$/)
  if (m) {
    let h = m[1]
    if (h.length === 3 || h.length === 4) h = h.slice(0, 3).split('').map(c => c + c).join('')
    if (h.length !== 6 && h.length !== 8) return null
    return [0, 2, 4].map(i => parseInt(h.slice(i, i + 2), 16)) as RGB
  }
  m = s.match(/^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/)
  if (m) return [Number(m[1]), Number(m[2]), Number(m[3])]
  return null
}

export const hex = ([r, g, b]: RGB) => '#' + [r, g, b].map(v => Math.round(Math.max(0, Math.min(255, v))).toString(16).padStart(2, '0')).join('')

export function luminance([r, g, b]: RGB) {
  const f = (v: number) => { const c = v / 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4 }
  return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b)
}
export function contrast(a: RGB, b: RGB) {
  const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p)
  return (x + 0.05) / (y + 0.05)
}

function hue([r, g, b]: RGB) {
  const [R, G, B] = [r / 255, g / 255, b / 255], max = Math.max(R, G, B), min = Math.min(R, G, B), d = max - min
  if (d < 0.08) return null // grey, white or black: no real hue
  const h = max === R ? ((G - B) / d) % 6 : max === G ? (B - R) / d + 2 : (R - G) / d + 4
  return (h * 60 + 360) % 360
}
/** How different two colours look: hue apart (0–180) plus lightness apart, roughly. */
function distance(a: RGB, b: RGB) {
  const ha = hue(a), hb = hue(b)
  const dh = ha === null || hb === null ? (ha === hb ? 0 : 90) : Math.min(Math.abs(ha - hb), 360 - Math.abs(ha - hb))
  return dh + Math.abs(luminance(a) - luminance(b)) * 300
}

/** Black-ish or white-ish, whichever reads better on `fill`, using the skin's own darkest and lightest colours. */
export function onColor(fill: RGB, dark: RGB, light: RGB) {
  return contrast(fill, dark) >= contrast(fill, light) ? dark : light
}

export interface Derivation { name: string, from: string }
/** What each derived token is made from. Shown in SKIN_BUILDER.md. */
export const DERIVED: Derivation[] = [
  { name: '--amp-on-accent', from: 'Dark or light, whichever reads better on --amp-accent.' },
  { name: '--amp-on-text', from: 'Dark or light, whichever reads better on --amp-text.' },
  { name: '--amp-deck-b', from: '--amp-accent.' },
  { name: '--amp-deck-a', from: 'The first of --amp-gold, --amp-text, --amp-accent-yellow, --amp-accent-violet, --amp-accent-green that looks clearly different from deck B and stands out on --amp-panel.' },
  { name: '--amp-on-deck-a', from: 'Dark or light, whichever reads better on --amp-deck-a.' },
  { name: '--amp-on-deck-b', from: 'Dark or light, whichever reads better on --amp-deck-b.' },
]

/**
 * Works out every token in DERIVED that `declared` doesn't contain.
 * `get(name)` returns the token's current value (a colour string) or ''.
 */
export function deriveTokens(get: (name: string) => string, declared: Set<string>): Record<string, string> {
  const c = (name: string, fallback: string): RGB => parseColor(get(name)) ?? parseColor(fallback)!
  const out: Record<string, string> = {}
  const panel = c('--amp-panel', '#10141b'), bg = c('--amp-bg-deep', '#090b0f'), text = c('--amp-text', '#f2f4f7')
  // The skin's own "ink" pair: its deepest background and its main text, ordered dark → light.
  const [dark, light] = luminance(bg) < luminance(text) ? [bg, text] : [text, bg]
  const has = (n: string) => declared.has(n)
  const accent = c('--amp-accent', '#22d3ee')

  if (!has('--amp-on-accent')) out['--amp-on-accent'] = hex(onColor(accent, dark, light))
  if (!has('--amp-on-text')) out['--amp-on-text'] = hex(onColor(text, dark, light))

  const deckB = has('--amp-deck-b') ? c('--amp-deck-b', '#22d3ee') : accent
  if (!has('--amp-deck-b')) out['--amp-deck-b'] = hex(deckB)

  let deckA = c('--amp-deck-a', '#ffd229')
  if (!has('--amp-deck-a')) {
    const options = ['--amp-gold', '--amp-text', '--amp-accent-yellow', '--amp-accent-violet', '--amp-accent-green']
      .map(n => parseColor(get(n))).filter((v): v is RGB => !!v)
      .filter(v => contrast(v, panel) >= 3)
    // First in the skin's own order (logo colour, then text) that is clearly different from deck B.
    deckA = options.find(v => distance(v, deckB) >= 60) ?? options.sort((p, q) => distance(q, deckB) - distance(p, deckB))[0] ?? text
    out['--amp-deck-a'] = hex(deckA)
  }
  if (!has('--amp-on-deck-a')) out['--amp-on-deck-a'] = hex(onColor(deckA, dark, light))
  if (!has('--amp-on-deck-b')) out['--amp-on-deck-b'] = hex(onColor(deckB, dark, light))
  return out
}

/** The --amp- custom properties a stylesheet sets anywhere. */
export function declaredIn(css: string): Set<string> {
  return new Set([...css.matchAll(/(--amp-[a-z0-9-]+)\s*:/g)].map(m => m[1]))
}

/**
 * The resolved tokens the server accepts (skins.set_resolved, issue #17): plain values up to 64
 * characters with no quotes, slashes, semicolons, braces or url(). Font stacks and the label
 * shorthand are left out; the server's /_amp/kit.css already has the defaults for those.
 */
const SERVER_SAFE = /^[#(),.%\-\w\s]+$/
export function serverSafe(tokens: Record<string, string>): Record<string, string> {
  return Object.fromEntries(Object.entries(tokens).filter(([, v]) => v.length <= 64 && SERVER_SAFE.test(v) && !/url\(/i.test(v)))
}
