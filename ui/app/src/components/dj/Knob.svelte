<script lang="ts">
  // A mixer knob as in the issue 360 mockup: a ring that fills from 7 o'clock in the deck colour.
  // Drag up or down, scroll, or use the arrow keys. Double-click or press 0 to snap back to `home`.
  interface Props { value: number, min: number, max: number, home?: number, label: string, deck: 'a' | 'b', show?: (v: number) => string, oninput: (v: number) => void, step?: number, size?: number }
  let { value, min, max, home = (min + max) / 2, label, deck, show, oninput, step, size = 50 }: Props = $props()
  const span = $derived(max - min)
  const k = $derived(step ?? span / 100)
  const amt = $derived(((value - min) / span) * 75)
  const set = (v: number) => oninput(Math.min(max, Math.max(min, Math.round(v / k) * k)))
  function down(e: PointerEvent) {
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const y0 = e.clientY, v0 = value
    const move = (m: PointerEvent) => set(v0 + ((y0 - m.clientY) / 160) * span * (m.shiftKey ? 0.25 : 1))
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  function key(e: KeyboardEvent) {
    const big = e.shiftKey ? 10 : 1
    if (e.key === 'ArrowUp' || e.key === 'ArrowRight') set(value + k * big)
    else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') set(value - k * big)
    else if (e.key === '0' || e.key === 'Home') set(home)
    else return
    e.preventDefault()
  }
</script>

<div class="knob" style:--c="var(--amp-deck-{deck})" style:--s="{size}px">
  <span role="slider" tabindex="0" class="dial" aria-label="{label} deck {deck.toUpperCase()}" aria-valuemin={min} aria-valuemax={max} aria-valuenow={value}
    aria-valuetext={show?.(value)} title={show?.(value)}
    style:background="conic-gradient(from 225deg, var(--c) 0 {amt}%, var(--amp-raised) {amt}% 75%, transparent 75%)"
    onpointerdown={down} onkeydown={key} ondblclick={() => set(home)}
    onwheel={e => { e.preventDefault(); set(value + (e.deltaY < 0 ? k : -k) * 2) }}>
    <span class="cap"></span>
  </span>
  <span class="label">{label}</span>
</div>

<style>
  .knob { display: flex; flex-direction: column; align-items: center; gap: calc(var(--s) / 8); }
  .dial { width: var(--s); height: var(--s); border-radius: 50%; display: grid; place-items: center; cursor: ns-resize; touch-action: none; }
  .dial:focus-visible { outline: 2px solid var(--c); outline-offset: 2px; }
  .cap { width: calc(var(--s) * .74); height: calc(var(--s) * .74); border-radius: 50%; background: var(--amp-well); border: 1px solid var(--amp-edge); box-sizing: border-box; }
  .label { font-size: calc(var(--s) / 3.8); font-weight: 600; color: var(--amp-text); white-space: nowrap; }
</style>
