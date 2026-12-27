import { expect, test } from '@playwright/test'
import { spectrum, neon } from '../app/src/lib/sections'

test('DJ colours follow structural cues before energy, without needing numbered pads', () => {
  const energy = [0, 0.35, 0.6, 1]
  expect(neon(energy, 0.9).glow).toBeGreaterThan(neon(energy, 0).glow)
  const intro = { seconds: 0, kind: 'intro', label: 'Intro' }
  const bands = spectrum([intro], 40, energy)
  expect(bands.map(b => b.seconds)).toEqual([0, 10, 20, 30])
  expect(new Set(bands.map(b => b.tone)).size).toBe(4)
  const drop = { seconds: 15, kind: 'hotcue', label: 'Drop' }
  expect(spectrum([drop], 40, energy)).toEqual([bands[0], { seconds: 15, tone: 'var(--amp-danger)' }])
  expect(spectrum([], 40, [])).toEqual([bands[0]])
})
