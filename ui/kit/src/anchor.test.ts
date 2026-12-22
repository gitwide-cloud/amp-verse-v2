import { describe, expect, it } from 'vitest'
import { GAP, MARGIN, place } from './anchor'

const win = { width: 1440, height: 900 }
const menu = { width: 400, height: 320 }

describe('☰ menu placement', () => {
  it('opens below, centered on the ☰, with the notch on its center', () => {
    const p = place({ left: 700, top: 100, width: 40, height: 40 }, menu, win)
    expect(p.side).toBe('below')
    expect(p.top).toBe(140 + GAP)
    expect(p.left).toBe(720 - 200)
    expect(p.notch).toBe(200)
    expect(p.originX).toBe(200)
    expect(p.originY).toBe(-(GAP + 20))
  })

  it('opens above when there is no room below', () => {
    const p = place({ left: 700, top: 820, width: 40, height: 40 }, menu, win)
    expect(p.side).toBe('above')
    expect(p.top + menu.height + GAP).toBe(820)
    expect(p.originY).toBe(menu.height + GAP + 20)
  })

  it('stays inside the window at the right edge, notch still on the ☰', () => {
    const p = place({ left: 1390, top: 20, width: 40, height: 40 }, menu, win)
    expect(p.left + menu.width).toBe(win.width - MARGIN)
    expect(p.left + p.notch).toBe(1410)
  })

  it('keeps the notch off the rounded corner at the left edge', () => {
    const p = place({ left: 0, top: 20, width: 40, height: 40 }, menu, win)
    expect(p.left).toBe(MARGIN)
    expect(p.notch).toBeGreaterThanOrEqual(22)
  })

  it('shrinks to a phone and scrolls when too tall', () => {
    const phone = { width: 390, height: 500 }
    const p = place({ left: 330, top: 200, width: 44, height: 44 }, { width: 400, height: 600 }, phone)
    expect(p.left).toBe(MARGIN)
    expect(p.maxHeight).toBeLessThan(600)
    expect(p.top).toBeGreaterThanOrEqual(0)
  })
})
