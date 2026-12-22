import { describe, expect, it } from 'vitest'
import { contrast, declaredIn, deriveTokens, parseColor, serverSafe } from './derive'

const skin = (tokens: Record<string, string>) => (n: string) => tokens[n] ?? ''
const ratio = (a: string, b: string) => contrast(parseColor(a)!, parseColor(b)!)

const modernBlack = { '--amp-bg-deep': '#090b0f', '--amp-panel': '#10141b', '--amp-text': '#f2f4f7', '--amp-accent': '#22d3ee', '--amp-gold': '#ffd229', '--amp-accent-yellow': '#ffd229', '--amp-accent-violet': '#a78bfa', '--amp-accent-green': '#3ddc84' }
const acesUnited = { '--amp-bg-deep': '#01060f', '--amp-panel': '#071936', '--amp-text': '#ffffff', '--amp-accent': '#1e90ff', '--amp-gold': '#1e90ff', '--amp-accent-yellow': '#ffd34d', '--amp-accent-violet': '#5aa9ff', '--amp-accent-green': '#3ddc84' }
const materialLight = { '--amp-bg-deep': '#f3edf7', '--amp-panel': '#f7f2fa', '--amp-text': '#1d1b20', '--amp-accent': '#6750a4', '--amp-gold': '#b58300', '--amp-accent-yellow': '#7c5800', '--amp-accent-violet': '#7d5260', '--amp-accent-green': '#386a20' }

describe('derived skin colours', () => {
  it('reproduces the default decks: yellow A, cyan B', () => {
    const d = deriveTokens(skin(modernBlack), new Set())
    expect(d['--amp-deck-b']).toBe('#22d3ee')
    expect(d['--amp-deck-a']).toBe('#ffd229')
  })
  it('gives a blue-and-white team skin a white deck A and a blue deck B', () => {
    const d = deriveTokens(skin(acesUnited), new Set())
    expect(d['--amp-deck-b']).toBe('#1e90ff')
    expect(d['--amp-deck-a']).toBe('#ffffff')
  })
  it('keeps everything a skin set itself', () => {
    const d = deriveTokens(skin({ ...acesUnited, '--amp-deck-a': '#ff0000' }), new Set(['--amp-deck-a', '--amp-on-accent']))
    expect(d['--amp-deck-a']).toBeUndefined()
    expect(d['--amp-on-accent']).toBeUndefined()
    expect(d['--amp-on-deck-a']).toBeDefined()
  })
  it('keeps text on every derived fill readable', () => {
    for (const t of [modernBlack, acesUnited, materialLight]) {
      const d = deriveTokens(skin(t), new Set())
      expect(ratio(d['--amp-on-accent'], t['--amp-accent'])).toBeGreaterThanOrEqual(4.5)
      expect(ratio(d['--amp-on-deck-a'], d['--amp-deck-a'])).toBeGreaterThanOrEqual(4.5)
      expect(ratio(d['--amp-on-deck-b'], d['--amp-deck-b'])).toBeGreaterThanOrEqual(4)
      expect(ratio(d['--amp-deck-a'], t['--amp-panel'])).toBeGreaterThanOrEqual(3)
    }
  })
  it('finds the tokens a stylesheet sets', () => {
    expect([...declaredIn(':root { --amp-accent: red; --x: 1 } :root [data-part="nav"] { --amp-text:#fff }')]).toEqual(['--amp-accent', '--amp-text'])
  })
  it('sends the server only values its filter accepts', () => {
    const safe = serverSafe({
      '--amp-accent': '#1e90ff', '--amp-scrim': 'rgba(5, 7, 10, .45)', '--amp-ease-out': 'cubic-bezier(.22, 1, .36, 1)',
      '--amp-shadow-menu': '0 24px 60px #000c', '--amp-dur': '220ms',
      '--amp-font': "Inter, system-ui, sans-serif", '--amp-font-display': "'Space Grotesk', Inter, sans-serif",
      '--amp-label': '700 11px/1.2 var(--amp-font)', '--amp-x': 'url(a.png)', '--amp-long': 'a'.repeat(65),
    })
    expect(Object.keys(safe).sort()).toEqual(['--amp-accent', '--amp-dur', '--amp-ease-out', '--amp-font', '--amp-scrim', '--amp-shadow-menu'])
  })
})
