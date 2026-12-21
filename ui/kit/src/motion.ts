// Shared motion rules for every screen:
// - popovers grow from 0.95 out of the thing that opened them (origin aware);
// - anything that moves eases in and out;
// - swipes follow the finger, then follow through with the flick's speed;
// - dragging past an edge rubber-bands instead of stopping dead.

export const POP_SCALE = 0.95
export const DUR = { fast: 140, base: 220, slow: 320 }
export const HOLD_MS = 900

/** Ease in-out (cubic), t in 0..1. Matches --amp-ease-in-out closely. */
export const easeInOut = (t: number) => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2)
/** Ease out (cubic) for things coming to rest. */
export const easeOut = (t: number) => 1 - Math.pow(1 - t, 3)

/**
 * Rubber band: how far content moves when dragged `overshoot` px past an edge.
 * Starts almost 1:1 and resists more the further you pull, never passing `dimension`.
 */
export function rubberBand(overshoot: number, dimension: number, c = 0.55): number {
  if (overshoot === 0 || dimension <= 0) return 0
  const sign = Math.sign(overshoot)
  const x = Math.abs(overshoot)
  return sign * (1 - 1 / ((x * c) / dimension + 1)) * dimension
}

/** How far a flick carries on after release (follow-through), in px, for a velocity in px/ms. */
export function project(velocity: number, deceleration = 0.998): number {
  return (velocity * deceleration) / (1 - deceleration)
}

/**
 * Which page a pager settles on after a swipe.
 * offset: drag distance in px (negative = dragged left); velocity in px/ms.
 */
export function settlePage(current: number, offset: number, velocity: number, width: number, count: number): number {
  const travel = -(offset + project(velocity) * 0.2)
  let target = current + Math.round(travel / width)
  if (Math.abs(velocity) > 0.35 && target === current) target = current + (velocity < 0 ? 1 : -1)
  target = Math.max(current - 1, Math.min(current + 1, target))
  return Math.max(0, Math.min(count - 1, target))
}

/** Drag offset to show while the finger is down: 1:1 inside, rubber band past the first/last page. */
export function dragOffset(current: number, raw: number, width: number, count: number): number {
  const atStart = current === 0 && raw > 0
  const atEnd = current === count - 1 && raw < 0
  return atStart || atEnd ? rubberBand(raw, width) : raw
}

export const reducedMotion = () =>
  typeof matchMedia === 'function' && matchMedia('(prefers-reduced-motion: reduce)').matches
