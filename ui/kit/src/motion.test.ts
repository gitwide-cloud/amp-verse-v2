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

import { vi } from 'vitest'
import { focusStage, revealOrigin } from './motion'

describe('stage', () => {
  const box = { left: 200, top: 0, width: 800, height: 600 }

  it('opens the mask from the tap, reaching the farthest corner', () => {
    const o = revealOrigin(box, { x: 200, y: 0 })        // tap on the stage's top-left corner
    expect([o.x, o.y]).toEqual([0, 0])
    expect(o.radius).toBeCloseTo(1000)                   // to the bottom-right corner
  })

  it('opens from a nav button outside the stage', () => {
    const o = revealOrigin(box, { x: 100, y: 300 })
    expect(o.x).toBe(-100)
    expect(o.radius).toBeCloseTo(Math.hypot(900, 300))
  })

  it('opens from the center after keyboard navigation', () => {
    const o = revealOrigin(box, null)
    expect([o.x, o.y]).toEqual([400, 300])
    expect(o.radius).toBeCloseTo(500)
  })

  it('stage focus holds while any layer is open and releases once', () => {
    vi.stubGlobal('document', { documentElement: { dataset: {} as Record<string, string> } })
    const a = focusStage(), b = focusStage()
    expect('ampFocus' in document.documentElement.dataset).toBe(true)
    a(); a()                                             // a second release is ignored
    expect('ampFocus' in document.documentElement.dataset).toBe(true)
    b()
    expect('ampFocus' in document.documentElement.dataset).toBe(false)
    vi.unstubAllGlobals()
  })
})
