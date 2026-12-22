<script lang="ts">
  // A knob (the mockup's mixer row). Drag up or down, scroll, or use the arrow keys.
  // Double-click or press 0 to snap back to `home`. Role slider for screen readers.
  interface Props { value: number, min: number, max: number, home?: number, label: string, deck: 'a' | 'b', show?: (v: number) => string, oninput: (v: number) => void, step?: number }
  let { value, min, max, home = (min + max) / 2, label, deck, show, oninput, step }: Props = $props()
  const span = $derived(max - min)
  const k = $derived(step ?? span / 100)
  // -135° … +135°, like a real pot.
  const turn = $derived(((value - min) / span) * 270 - 135)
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

<div class="knob" style:--c="var(--amp-deck-{deck})">
  <span role="slider" tabindex="0" class="dial" aria-label="{label}, deck {deck.toUpperCase()}" aria-valuemin={min} aria-valuemax={max} aria-valuenow={value}
    aria-valuetext={show?.(value)} title={show?.(value)}
    onpointerdown={down} onkeydown={key} ondblclick={() => set(home)}
    onwheel={e => { e.preventDefault(); set(value + (e.deltaY < 0 ? k : -k) * 2) }}>
    <span class="mark" style:transform="rotate({turn}deg)"></span>
  </span>
  <span class="label">{label}</span>
</div>

<style>
  .knob { display: flex; flex-direction: column; align-items: center; gap: 4px; width: 56px; }
  .dial { position: relative; width: 46px; height: 46px; border-radius: 50%; background: var(--amp-raised-low); border: 2px solid var(--amp-border); cursor: ns-resize; touch-action: none; }
  .dial:focus-visible { outline: 2px solid var(--c); outline-offset: 2px; }
  .mark { position: absolute; left: 50%; top: 5px; width: 3px; height: 12px; margin-left: -1.5px; border-radius: 2px; background: var(--c); transform-origin: 50% 18px; }
  .label { font-size: 11px; font-weight: 700; letter-spacing: .5px; color: var(--amp-text-dim); text-transform: uppercase; }
</style>
