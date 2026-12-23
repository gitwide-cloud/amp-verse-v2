import { describe, expect, it } from 'vitest'
import { addonIconSvg, addonLetters, LAUNCHER } from './addon-mark'

describe('addonLetters', () => {
  it('keeps the official letters', () => {
    const m = addonLetters([{ id: 'downloader', name: 'Downloader' }, { id: 'dj', name: 'DJ' }, { id: 'lab', name: 'Lab' }])
    expect([m.get('downloader'), m.get('dj'), m.get('lab')]).toEqual(['D', 'DJ', 'L'])
  })
  it('uses the first two letters when the first is taken', () => {
    const m = addonLetters([{ id: 'lab', name: 'Lab' }, { id: 'lyrics', name: 'Lyrics' }])
    expect(m.get('lyrics')).toBe('LY')
  })
  it('does not depend on list order', () => {
    const a = addonLetters([{ id: 'zeta', name: 'Sonos' }, { id: 'alpha', name: 'Spotify' }])
    const b = addonLetters([{ id: 'alpha', name: 'Spotify' }, { id: 'zeta', name: 'Sonos' }])
    expect([...a]).toEqual([...b])
    expect(a.get('alpha')).toBe('S'); expect(a.get('zeta')).toBe('SO')
  })
  it('gives a second Cast-like add-on CA', () => {
    expect(addonLetters([{ id: 'cast', name: 'Cast' }, { id: 'chromecast', name: 'Chromecast' }]).get('chromecast')).toBe('CH')
    expect(addonLetters([{ id: 'cloud', name: 'Cloud' }, { id: 'zcast', name: 'Cast' }]).get('zcast')).toBe('CA')
  })
  it('takes a letter the manifest asks for', () => {
    expect(addonLetters([{ id: 'lyrics', name: 'Lyrics' }], { lyrics: 'k' }).get('lyrics')).toBe('K')
  })
})

it('draws the letter and the bolt, without markup from the name', () => {
  const s = addonIconSvg('<', LAUNCHER)
  expect(s).toContain('M44 0 L10 56')
  expect(s).not.toContain('><<')
})
