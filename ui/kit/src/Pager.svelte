<script lang="ts" generics="T">
  // Swipeable pages (phone DJ: Deck A · Mixer · Deck B).
  // Follows the finger 1:1, rubber-bands past the first and last page,
  // and on release follows through with the flick's speed, easing in and out to rest.
  import type { Snippet } from 'svelte'
  import { DUR, dragOffset, easeInOut, reducedMotion, settlePage } from './motion'
  interface Props { pages: T[], page?: number, label: string, children: Snippet<[T, number]> }
  let { pages, page = $bindable(0), label, children }: Props = $props()

  let width = $state(1)
  let offset = $state(0)
  let animating = 0
  let startX = 0, lastX = 0, lastT = 0, velocity = 0, dragging = false, decided = false, horizontal = false, startY = 0

  function animateTo(target: number) {
    cancelAnimationFrame(animating)
    const fromPx = -page * width + offset
    page = target
    const toPx = -target * width
    const t0 = performance.now(), dur = reducedMotion() ? 0 : DUR.slow
    const step = (now: number) => {
      const t = dur ? Math.min(1, (now - t0) / dur) : 1
      offset = fromPx + (toPx - fromPx) * easeInOut(t) - toPx
      if (t < 1) animating = requestAnimationFrame(step); else offset = 0
    }
    animating = requestAnimationFrame(step)
  }
  function down(e: PointerEvent) {
    cancelAnimationFrame(animating)
    dragging = true; decided = false; horizontal = false
    startX = lastX = e.clientX; startY = e.clientY; lastT = e.timeStamp; velocity = 0
  }
  function move(e: PointerEvent) {
    if (!dragging) return
    if (!decided) {
      const dx = Math.abs(e.clientX - startX), dy = Math.abs(e.clientY - startY)
      if (dx < 6 && dy < 6) return
      decided = true; horizontal = dx > dy
      if (horizontal) (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
    }
    if (!horizontal) return
    const dt = Math.max(1, e.timeStamp - lastT)
    velocity = 0.8 * ((e.clientX - lastX) / dt) + 0.2 * velocity
    lastX = e.clientX; lastT = e.timeStamp
    offset = dragOffset(page, e.clientX - startX, width, pages.length)
  }
  function up() {
    if (!dragging) return
    dragging = false
    if (!horizontal) return
    animateTo(settlePage(page, lastX - startX, velocity, width, pages.length))
  }
  export function go(target: number) { animateTo(Math.max(0, Math.min(pages.length - 1, target))) }
</script>

<div class="viewport" bind:clientWidth={width} role="region" aria-roledescription="carousel" aria-label={label}
  onpointerdown={down} onpointermove={move} onpointerup={up} onpointercancel={up}>
  <div class="track" style:transform="translateX({-page * width + offset}px)">
    {#each pages as item, i}
      <div class="page" role="group" aria-roledescription="page" aria-label="{i + 1} of {pages.length}" aria-hidden={i !== page}>
        {@render children(item, i)}
      </div>
    {/each}
  </div>
</div>

<style>
  .viewport { overflow: hidden; touch-action: pan-y; width: 100%; }
  .track { display: flex; will-change: transform; }
  .page { flex: 0 0 100%; min-width: 0; }
</style>
