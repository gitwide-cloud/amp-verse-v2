import { describe, expect, it } from 'vitest'
import { dragOffset, easeInOut, rubberBand, settlePage } from './motion'

describe('motion rules', () => {
  it('eases in and out symmetrically', () => {
    expect(easeInOut(0)).toBe(0)
    expect(easeInOut(1)).toBe(1)
    expect(easeInOut(0.5)).toBeCloseTo(0.5)
    expect(easeInOut(0.25)).toBeCloseTo(1 - easeInOut(0.75))
  })
  it('rubber-bands past an edge: resists more the further you pull', () => {
    const a = rubberBand(50, 400), b = rubberBand(200, 400), c = rubberBand(2000, 400)
    expect(a).toBeGreaterThan(0); expect(a).toBeLessThan(50)
    expect(b - a).toBeLessThan(150)
    expect(c).toBeLessThan(400)
    expect(rubberBand(-50, 400)).toBeCloseTo(-a)
  })
  it('drags 1:1 between pages and rubber-bands at the ends', () => {
    expect(dragOffset(1, -120, 390, 3)).toBe(-120)
    expect(Math.abs(dragOffset(0, 120, 390, 3))).toBeLessThan(120)
    expect(Math.abs(dragOffset(2, -120, 390, 3))).toBeLessThan(120)
  })
  it('follows through: a quick flick moves a page even if the drag was short', () => {
    expect(settlePage(0, -40, -0.8, 390, 3)).toBe(1)
    expect(settlePage(1, 30, 0.6, 390, 3)).toBe(0)
  })
  it('a slow short drag snaps back; a long one moves one page, never two', () => {
    expect(settlePage(1, -60, -0.05, 390, 3)).toBe(1)
    expect(settlePage(0, -300, -0.1, 390, 3)).toBe(1)
    expect(settlePage(0, -900, -3, 390, 3)).toBe(1)
    expect(settlePage(2, -300, -2, 390, 3)).toBe(2)
  })
})
