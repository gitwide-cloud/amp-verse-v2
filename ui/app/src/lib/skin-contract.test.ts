// Keeps the skin contract (kit/src/skin-contract.ts) and the screens in step:
// every part a skin can target exists in the markup, and nothing in the markup or the built-in
// skins uses a name the contract doesn't publish.
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { BUILT_IN, PARTS, PENDING_PARTS, TOKENS, partNames, tokenNames } from '@amp/kit/skin-contract'

const root = join(__dirname, '../../..')
function files(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (name === 'node_modules' || name === 'dev') continue
    if (statSync(p).isDirectory()) files(p, out)
    else if (/\.(svelte|css)$/.test(name)) out.push(p)
  }
  return out
}
const sources = [...files(join(root, 'app/src')), ...files(join(root, 'kit/src'))].map(p => ({ p, text: readFileSync(p, 'utf8') }))
const markup = sources.filter(f => f.p.endsWith('.svelte')).map(f => f.text).join('\n')
const skinsCss = readFileSync(join(root, 'kit/src/skins.css'), 'utf8')
const tokensCss = readFileSync(join(root, 'kit/src/tokens.css'), 'utf8')

describe('skin contract', () => {
  it('has unique names', () => {
    expect(partNames.size).toBe(PARTS.length)
    expect(tokenNames.size).toBe(TOKENS.length)
  })
  it('every part is used in the screens', () => {
    const used = new Set([...markup.matchAll(/data-part="([a-z-]+)"/g)].map(m => m[1]))
    const missing = PARTS.map(p => p.name).filter(n => !used.has(n) && !PENDING_PARTS.has(n))
    expect(missing).toEqual([])
  })
  it('the screens only use published part names', () => {
    const used = [...markup.matchAll(/data-part="([a-z-]+)"/g)].map(m => m[1])
    expect(used.filter(n => !partNames.has(n))).toEqual([])
  })
  it('every token is defined by the default skin', () => {
    const defined = new Set([...tokensCss.matchAll(/(--amp-[a-z0-9-]+)\s*:/g)].map(m => m[1]))
    expect(TOKENS.map(t => t.name).filter(n => !defined.has(n))).toEqual([])
  })
  it('built-in skins only set published tokens and only target published parts', () => {
    const set = [...skinsCss.matchAll(/(--amp-[a-z0-9-]+)\s*:/g)].map(m => m[1])
    expect(set.filter(n => !tokenNames.has(n))).toEqual([])
    const parts = [...skinsCss.matchAll(/data-part='([a-z-]+)'/g)].map(m => m[1])
    expect(parts.filter(n => !partNames.has(n))).toEqual([])
  })
  it('every built-in skin has a block in skins.css (except the default)', () => {
    for (const s of BUILT_IN.filter(s => s.id !== 'modern-black')) expect(skinsCss).toContain(`[data-amp-skin='${s.id}']`)
  })
  it('screens use tokens, not fixed colours', () => {
    const offenders = sources
      .filter(f => !/tokens\.css$|skins\.css$|Settings\.svelte$|Library\.svelte$|ConnectionCover\.svelte$|Remote\.svelte$/.test(f.p)) // the reconnect cover uses the boot logo's own colours; the QR code needs a white quiet zone in every skin to scan
      .flatMap(f => [...f.text.matchAll(/#[0-9a-fA-F]{3,8}\b(?![\w-])/g)].map(m => `${f.p.replace(root, '')}: ${m[0]}`))
      .filter(s => !/&#\d|#\/|href|#main-nav|#amp-/.test(s))
    expect(offenders).toEqual([])
  })
})
