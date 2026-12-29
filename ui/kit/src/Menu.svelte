<script lang="ts" module>
  export interface MenuItem {
    label: string
    children?: MenuItem[]
    hint?: string
    danger?: boolean
    disabled?: boolean
    divider?: boolean        // draw a line above this item
    onselect?: () => void
  }
</script>

<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { MARGIN, place, type Placement } from './anchor'
  import { DUR, POP_SCALE, easeOut, focusStage, reducedMotion } from './motion'

  // Closing mirrors opening: shrink back toward the ☰ to 0.95 and fade.
  function shrink(_node: Element) {
    return { duration: reducedMotion() ? 0 : DUR.fast, easing: easeOut,
      css: (t: number) => `opacity:${t};transform:scale(${POP_SCALE + (1 - POP_SCALE) * t})` }
  }
  function fade(_node: Element) {
    return { duration: reducedMotion() ? 0 : DUR.fast, css: (t: number) => `opacity:${t}` }
  }

  interface Props {
    anchor: HTMLElement      // the ☰ button the menu belongs to
    title: string
    subtitle?: string
    swatch?: string          // color square in the header (song art color, etc.)
    items: MenuItem[]
    width?: number
    onclose: () => void
  }
  let { anchor, title, subtitle, swatch, items, width = 400, onclose }: Props = $props()

  let sheet: HTMLDivElement
  let p: Placement | undefined = $state()

  let path = $state<string[]>([])
  // Resolve against live items so revoked actions cannot survive in an open submenu.
  const level = $derived.by(() => {
    let rows = items
    for (const label of path) {
      const parent = rows.find(row => row.label === label && !row.disabled)
      if (!parent?.children?.length) return { rows: items, depth: 0 }
      rows = parent.children
    }
    return { rows, depth: path.length }
  })
  const heading = $derived(level.depth ? path[level.depth - 1] : title)
  let list: HTMLDivElement
  async function navigate(next: string[], restore?: string) {
    path = next
    await tick()
    if (!list) return
    list.scrollTop = 0
    measure()
    const buttons = [...list.querySelectorAll<HTMLButtonElement>('button:enabled')]
    const target = buttons.find(b => b.dataset.label === restore) ?? buttons[0]
    ;(target ?? sheet.querySelector<HTMLButtonElement>('header button'))?.focus()
  }
  function back() {
    void navigate(path.slice(0, -1), heading)
  }

  function measure() {
    if (!sheet || !anchor?.isConnected) return onclose()
    const r = anchor.getBoundingClientRect()
    const frame = getComputedStyle(sheet.parentElement!)
    const top = parseFloat(frame.paddingTop)
    const bottom = parseFloat(frame.paddingBottom)
    const next = place(
      { left: r.left, top: r.top - top, width: r.width, height: r.height },
      { width, height: sheet.offsetHeight + list.scrollHeight - list.clientHeight },
      { width: innerWidth, height: innerHeight - top - bottom },
    )
    p = { ...next, top: next.top + top }
  }

  // Move the layer to <body> so no parent's overflow or transform can clip it.
  function portal(node: HTMLElement) {
    document.body.appendChild(node)
    return () => node.remove()
  }

  function choose(item: MenuItem) {
    if (item.disabled) return
    if (item.children?.length) return void navigate([...path.slice(0, level.depth), item.label])
    anchor?.focus()
    onclose()
    item.onselect?.()
  }

  function keys(e: KeyboardEvent) {
    const buttons = [...sheet.querySelectorAll<HTMLButtonElement>('[role=menuitem]:not([disabled])')]
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement)
    if (e.key === 'ArrowLeft' && level.depth) { e.preventDefault(); back() }
    else if (e.key === 'ArrowRight' && buttons[at]?.hasAttribute('aria-haspopup')) { e.preventDefault(); buttons[at].click() }
    else if (e.key === 'ArrowDown') { e.preventDefault(); buttons[(at + 1) % buttons.length]?.focus() }
    else if (e.key === 'ArrowUp') { e.preventDefault(); buttons[(at - 1 + buttons.length) % buttons.length]?.focus() }
    else if (e.key === 'Home') { e.preventDefault(); buttons[0]?.focus() }
    else if (e.key === 'End') { e.preventDefault(); buttons.at(-1)?.focus() }
    else if (e.key === 'Tab') { e.preventDefault(); anchor?.focus(); onclose() }
  }

  onMount(() => {
    // Magnetic: follow the ☰ while the page scrolls, resizes or reflows.
    let frame = 0
    const follow = () => { cancelAnimationFrame(frame); frame = requestAnimationFrame(measure) }
    const observer = new ResizeObserver(follow)
    observer.observe(sheet)
    observer.observe(anchor)
    observer.observe(sheet.parentElement!)
    observer.observe(document.documentElement)
    addEventListener('scroll', follow, true)
    addEventListener('resize', follow)
    // Place first, then focus once the sheet is visible (hidden elements can't take focus).
    tick().then(measure).then(tick).then(() => {
      sheet?.querySelector<HTMLButtonElement>('[role=menuitem]:not([disabled])')?.focus()
    })
    const escape = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.preventDefault(); if (level.depth) back(); else { anchor?.focus(); onclose() } } }
    addEventListener('keydown', escape)
    const trigger = anchor
    trigger.setAttribute('aria-expanded', 'true')
    const release = focusStage()
    return () => {
      release()
      cancelAnimationFrame(frame)
      observer.disconnect()
      removeEventListener('scroll', follow, true)
      removeEventListener('resize', follow)
      removeEventListener('keydown', escape)
      trigger.setAttribute('aria-expanded', 'false')
    }
  })
</script>

<div class="layer" {@attach portal}>
  <button class="scrim" aria-label="Close menu" tabindex="-1" onclick={onclose} out:fade|global></button>
  <div
    bind:this={sheet}
    class={['sheet', { above: p?.side === 'above', ready: !!p }]}
    out:shrink|global
    role="dialog"
    aria-modal="true"
    aria-label="{title} options"
    tabindex="-1"
    onkeydown={keys}
    style:width="min({width}px, calc(100vw - {2 * MARGIN}px))"
    style:left="{p?.left ?? -9999}px"
    style:top="{p?.top ?? -9999}px"
    style:max-height={p ? `${p.maxHeight}px` : undefined}
    style:transform-origin={p ? `${p.originX}px ${p.originY}px` : undefined}
    style:--notch="{p?.notch ?? 0}px"
  >
    <span class="notch" aria-hidden="true"></span>
    <header>
      {#if level.depth}
        <button class="close" aria-label="Back to {path[level.depth - 2] ?? title}" onclick={back}>
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="m14 6-6 6 6 6"/></svg>
        </button>
      {:else if swatch}<span class="swatch" style:background={swatch}></span>{/if}
      <div class="titles">
        <div class="title">{heading}</div>
        {#if level.depth || subtitle}<div class="subtitle">{level.depth ? title : subtitle}</div>{/if}
      </div>
      <button class="close" aria-label="Close" onclick={() => { anchor?.focus(); onclose() }}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18"/></svg>
      </button>
    </header>
    <div bind:this={list} class="items" data-part="menu" role="menu" aria-label={heading}>
      {#each level.rows as item}
        {#if item.divider}<div class="divider" role="separator"></div>{/if}
        <button role="menuitem" data-label={item.label} aria-haspopup={item.children?.length ? "menu" : undefined} class={{ danger: item.danger }} disabled={item.disabled} onclick={() => choose(item)}>
          <span>{item.label}</span>
          {#if item.hint}<span class="hint">{item.hint}</span>{/if}
          {#if item.children?.length}<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="m9 6 6 6-6 6"/></svg>{/if}
        </button>
      {/each}
    </div>
  </div>
</div>

<style>
  .layer { position: fixed; inset: 0; z-index: 1000; --top: max(env(safe-area-inset-top, 0px), var(--amp-host-safe-top, 0px)); --bottom: max(env(safe-area-inset-bottom, 0px), var(--amp-user-safe-bottom, var(--amp-host-safe-bottom, 0px))); padding: var(--top) 0 var(--bottom); box-sizing: border-box; }
  .scrim {
    position: absolute; inset: 0; width: 100%; border: 0; cursor: default;
    background: var(--amp-scrim); animation: fade-in var(--amp-dur-fast) var(--amp-ease-out);
    backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75); -webkit-backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75);
  }
  .sheet {
    position: fixed; display: flex; flex-direction: column; box-sizing: border-box;
    background: var(--amp-panel); border: 1px solid var(--amp-border);
    border-radius: var(--amp-radius-xl); box-shadow: var(--amp-shadow-menu);
    visibility: hidden;
  }
  .sheet.ready { visibility: visible; animation: grow var(--amp-dur) var(--amp-ease-out); }
  .notch {
    position: absolute; left: calc(var(--notch) - 8px); top: -8px;
    width: 16px; height: 16px; transform: rotate(45deg);
    background: var(--amp-panel); border: 1px solid var(--amp-border);
    border-right: 0; border-bottom: 0; border-radius: 3px 0 0 0;
  }
  .above .notch { top: auto; bottom: -8px; transform: rotate(225deg); }
  header {
    display: flex; gap: 14px; align-items: center; padding: 18px 18px 14px;
    border-bottom: 1px solid var(--amp-line); flex: none;
  }
  .swatch { width: 52px; height: 52px; border-radius: var(--amp-radius); flex: none; }
  .titles { flex: 1; min-width: 0; }
  .title { font: 700 19px var(--amp-font-display); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .subtitle { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 13px; color: var(--amp-text-muted); }
  .close {
    width: 40px; height: 40px; border-radius: var(--amp-radius); border: 0; flex: none;
    background: var(--amp-raised-low); color: var(--amp-text); cursor: pointer;
    display: flex; align-items: center; justify-content: center;
  }
  .items { overscroll-behavior: contain; padding: 8px; overflow-y: auto; border-radius: 0 0 var(--amp-radius-xl) var(--amp-radius-xl); }
  .items button {
    width: 100%; display: flex; justify-content: space-between; align-items: center; gap: 10px;
    text-align: left; border: 0; border-radius: var(--amp-radius); padding: 12px 14px;
    background: none; color: var(--amp-text); font: 500 15px var(--amp-font); cursor: pointer;
  }
  .items button:hover, .items button:focus-visible { background: var(--amp-raised); outline: none; }
  .items button.danger { color: var(--amp-danger-soft); }
  .items button:disabled { color: var(--amp-text-dim); cursor: default; }
  .items span { overflow-wrap: anywhere; }
  .items svg { flex: none; }
  @media (pointer: coarse) {
    .items button, .close { min-height: 48px; }
    .close { width: 48px; }
    header { padding: 8px; gap: 8px; }
    .items button:has(.hint) { flex-direction: column; align-items: flex-start; gap: 3px; }
  }
  .hint { color: var(--amp-text-dim); font-size: 13px; }
  .divider { height: 1px; background: var(--amp-line); margin: 6px 8px; }
  /* Origin aware: grows out of the ☰ (transform-origin is set to its center) from 0.95. */
  @keyframes grow { from { opacity: 0; transform: scale(var(--amp-pop-scale)); } to { opacity: 1; transform: none; } }
  @keyframes fade-in { from { opacity: 0; } to { opacity: 1; } }
</style>
