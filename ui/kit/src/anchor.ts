// Where a ☰ menu goes. The menu stays attached to its button: it grows out of
// the middle of the ☰, opens below it when there is room (above otherwise),
// stays inside the window, and its notch always points at the button's center.

export interface Rect { left: number; top: number; width: number; height: number }
export interface Size { width: number; height: number }

export interface Placement {
  left: number          // menu's left edge, px from the window's left
  top: number           // menu's top edge
  side: 'below' | 'above'
  notch: number         // notch center, px from the menu's left edge
  originX: number       // transform-origin inside the menu: the ☰'s center
  originY: number
  maxHeight: number     // the menu scrolls inside if it doesn't fit
}

export const GAP = 10      // space between the button and the menu (the notch sits in it)
export const MARGIN = 8    // closest the menu gets to the window edge
const NOTCH_INSET = 22     // notch stays this far from the menu's rounded corners

export function place(button: Rect, menu: Size, window: Size): Placement {
  const centerX = button.left + button.width / 2
  const below = window.height - (button.top + button.height) - GAP - MARGIN
  const above = button.top - GAP - MARGIN
  const side = menu.height <= below || below >= above ? 'below' : 'above'
  const room = Math.max(0, side === 'below' ? below : above)
  const height = Math.min(menu.height, room)

  const width = Math.min(menu.width, window.width - 2 * MARGIN)
  const left = clamp(centerX - width / 2, MARGIN, window.width - MARGIN - width)
  const top = side === 'below'
    ? button.top + button.height + GAP
    : button.top - GAP - height

  const notch = clamp(centerX - left, NOTCH_INSET, width - NOTCH_INSET)
  const originY = side === 'below' ? -(GAP + button.height / 2) : height + GAP + button.height / 2

  return { left, top, side, notch, originX: centerX - left, originY, maxHeight: room }
}

function clamp(value: number, min: number, max: number) {
  return max < min ? min : Math.min(Math.max(value, min), max)
}
