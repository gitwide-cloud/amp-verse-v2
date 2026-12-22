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

// ── Stage: how modules (Music, DJ, Lab, Cast…) hand over to each other ──────────────

// Screen changes: about half as long as before (was 420 ms in, 320 ms out) and no full-screen blur.
export const STAGE = { inMs: 200, outMs: 140, outScale: 0.97, inScale: 1.015, focusScale: 0.985, focusBlur: 3 }

/** Where the last tap or click landed, so a module can open out of the thing that opened it. */
let lastPointer: { x: number, y: number } | null = null
if (typeof addEventListener === 'function') {
  addEventListener('pointerdown', e => { lastPointer = { x: e.clientX, y: e.clientY } }, true)
  addEventListener('keydown', () => { lastPointer = null }, true)
}

/** Origin of a reveal inside a box: the last tap (even outside the box), else the box's center. */
export function revealOrigin(box: { left: number, top: number, width: number, height: number },
                             pointer: { x: number, y: number } | null = lastPointer) {
  const x = pointer ? pointer.x - box.left : box.width / 2
  const y = pointer ? pointer.y - box.top : box.height / 2
  // Radius that reaches the farthest corner, so the mask fully opens.
  const radius = Math.max(...[[0, 0], [box.width, 0], [0, box.height], [box.width, box.height]]
    .map(([cx, cy]) => Math.hypot(cx - x, cy - y)))
  return { x, y, radius }
}

/**
 * Incoming module: a circular mask opens from the tap while it fades in.
 * Kept cheap on purpose: no blur on the whole screen (blur repaints every pixel every frame and
 * made module switches lag on Windows), and short enough to feel instant.
 */
export function stageIn(node: Element) {
  if (reducedMotion()) return { duration: DUR.fast, css: (t: number) => `opacity:${t}` }
  const o = revealOrigin(node.getBoundingClientRect())
  return {
    duration: STAGE.inMs, easing: easeOut,
    css: (t: number) =>
      `clip-path:circle(${(t * o.radius).toFixed(1)}px at ${o.x}px ${o.y}px);opacity:${Math.min(1, t * 1.6).toFixed(3)};` +
      `transform:scale(${(STAGE.inScale - (STAGE.inScale - 1) * t).toFixed(4)});transform-origin:${o.x}px ${o.y}px;will-change:clip-path,opacity,transform`,
  }
}

/** Outgoing module: steps back and fades, quickly. */
export function stageOut(node: Element) {
  if (reducedMotion()) return { duration: DUR.fast, css: (t: number) => `opacity:${t}` }
  const o = revealOrigin(node.getBoundingClientRect())
  return {
    duration: STAGE.outMs, easing: easeIn,
    css: (t: number, u: number) =>
      `opacity:${t};pointer-events:none;will-change:opacity,transform;` +
      `transform:scale(${(1 - (1 - STAGE.outScale) * u).toFixed(4)});transform-origin:${o.x}px ${o.y}px`,
  }
}

export const easeIn = (t: number) => t * t * t

/** Runs `fn` once the incoming module has finished opening, so heavy work doesn't land mid-animation. Returns a cancel. */
export function afterStage(fn: () => void): () => void {
  const t = setTimeout(fn, (reducedMotion() ? DUR.fast : STAGE.inMs) + 40)
  return () => clearTimeout(t)
}
/** How many rows a long list draws while its module is still opening. */
export const FIRST_ROWS = 40

/**
 * Stage focus: while a menu, sheet or dialog is open, the module behind it steps back
 * (slight scale, blur, dim). Returns a function that releases the focus.
 */
let focusCount = 0
export function focusStage(): () => void {
  if (typeof document === 'undefined') return () => {}
  focusCount++
  document.documentElement.dataset.ampFocus = ''
  let released = false
  return () => {
    if (released) return
    released = true
    if (--focusCount === 0) delete document.documentElement.dataset.ampFocus
  }
}
