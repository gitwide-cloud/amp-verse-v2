<script lang="ts">
  let { open, playing, height, chat, toggle }: {
    open:boolean, playing:boolean, height:number, chat:boolean, toggle:()=>void
  } = $props()
  let area: HTMLDivElement
  let x = $state(1)
  let y = $state(1)
  let drag: { id:number, x:number, y:number, left:number, top:number } | undefined
  let moved = false
  const label = $derived(open ? 'Hide player' : 'Show player')
  const clamp = (n:number) => Math.max(0, Math.min(1, n))

  function start(e:PointerEvent & {currentTarget:HTMLButtonElement}) {
    if (!e.isPrimary || e.button !== 0 || drag) return
    e.currentTarget.setPointerCapture(e.pointerId)
    moved = false
    drag = {id:e.pointerId, x:e.clientX, y:e.clientY, left:x, top:y}
  }
  function move(e:PointerEvent) {
    if (!drag || drag.id !== e.pointerId) return
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y
    if (!moved && Math.hypot(dx, dy) < 6) return
    moved = true
    x = clamp(drag.left + dx / Math.max(1, area.clientWidth))
    y = clamp(drag.top + dy / Math.max(1, area.clientHeight))
  }
  function finish(e:PointerEvent) {
    if (drag?.id !== e.pointerId) return
    drag = undefined
    if (!moved && e.type === 'pointerup') press()
    if (moved && (1 - y) * area.clientHeight < 32) y = 1
  }
  // Pointer releases are handled above. Keep keyboard and assistive activation.
  function press() {
    if (!open) y = 1
    toggle()
  }
</script>

<div bind:this={area} class={["travel", {chat, open}]} style:--bar={open ? height + 'px' : '0px'}>
  <button class={["player-toggle", {playing}]} style:left={x*100+'%'} style:top={y*100+'%'}
    aria-label={label} aria-expanded={open} title={label}
    onpointerdown={start} onpointermove={move} onpointerup={finish}
    onpointercancel={finish} onlostpointercapture={finish} onclick={e => { if (!e.detail) press() }}>
    <span></span><span></span><span></span><span></span>
  </button>
</div>

<style>
  .travel {
    position: fixed; z-index: 16; pointer-events: none;
    inset: calc(8px + var(--amp-safe-top)) 56px calc(56px + var(--amp-safe-bottom)) 8px;
  }
  .travel.open { bottom: calc(44px + var(--bar)); }
  .travel.chat { bottom: calc(180px + var(--amp-safe-bottom)); }
  .travel.chat.open { bottom: calc(104px + var(--amp-safe-bottom) + var(--bar)); }
  .player-toggle {
    pointer-events: auto; position: absolute; touch-action: none; user-select: none;
    cursor: grab; width: 44px; height: 44px; padding: 0; box-sizing: border-box;
    display: flex; align-items: center; justify-content: center; gap: 3px;
    background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: 12px;
    color: var(--amp-text-soft); box-shadow: var(--amp-shadow-menu);
  }
  .player-toggle:active { cursor: grabbing; }
  .player-toggle.playing { color: var(--amp-accent); }
  .player-toggle span { width: 3px; height: 11px; border-radius: 2px; background: currentColor; }
  .player-toggle span:nth-child(2) { height: 22px; animation-delay: -.4s; }
  .player-toggle span:nth-child(3) { height: 16px; animation-delay: -.8s; }
  .player-toggle span:last-child { height: 8px; animation-delay: -.2s; }
  @media (prefers-reduced-motion: no-preference) {
    .player-toggle.playing span { animation-name: levels; animation-duration: .58s; animation-iteration-count: infinite; animation-direction: alternate; }
  }
  @keyframes levels { to { transform: scaleY(.35); } }
</style>
