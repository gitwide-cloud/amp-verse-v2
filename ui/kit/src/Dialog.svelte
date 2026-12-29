<script lang="ts">
  // A centred dialog. Grows from 0.95, steps the stage back, closes on Escape or the scrim.
  // The title and the buttons stay in place; only the middle scrolls, so buttons never hide.
  import type { Snippet } from 'svelte'
  import { fade } from 'svelte/transition'
  import { DUR, POP_SCALE, easeOut, focusStage, reducedMotion } from './motion'

  interface Props { open: boolean, title: string, onclose: () => void, children: Snippet, actions?: Snippet, width?: number }
  let { open, title, onclose, children, actions, width = 460 }: Props = $props()
  let box: HTMLElement | undefined = $state()

  $effect(() => {
    if (!open) return
    const release = focusStage()
    const before = document.activeElement as HTMLElement | null
    queueMicrotask(() => box?.querySelector<HTMLElement>('input, select, textarea, button:not(.x)')?.focus())
    return () => { release(); before?.focus?.() }
  })
  // Render at the end of <body>, outside the stage: the stage blurs and scales while a dialog is open,
  // and anything inside it (this dialog included) would blur and shift with it.
  function portal(node: HTMLElement) { document.body.appendChild(node); return { destroy: () => node.remove() } }
  function pop(_: Element) {
    if (reducedMotion()) return { duration: DUR.fast, css: (t: number) => `opacity:${t}` }
    return { duration: DUR.base, easing: easeOut, css: (t: number) => `opacity:${t};transform:scale(${POP_SCALE + (1 - POP_SCALE) * t})` }
  }
</script>

<svelte:window onkeydown={e => { if (open && e.key === 'Escape') onclose() }} />

{#if open}
  <div class="layer" use:portal>
    <button class="scrim" aria-label="Close" tabindex="-1" onclick={onclose} transition:fade={{ duration: DUR.fast }}></button>
    <div class="box" data-part="dialog" role="dialog" aria-modal="true" aria-label={title} bind:this={box} style:max-width="{width}px" transition:pop>
      <div class="head">
        <h2 class="amp-display">{title}</h2>
        <button class="x" aria-label="Close" onclick={onclose}>✕</button>
      </div>
      <div class="body">{@render children()}</div>
      {#if actions}<div class="actions">{@render actions()}</div>{/if}
    </div>
  </div>
{/if}

<style>
  .layer { position: fixed; inset: 0; z-index: 50; display: grid; place-items: center; --top: max(env(safe-area-inset-top, 0px), var(--amp-host-safe-top, 0px)); --bottom: max(env(safe-area-inset-bottom, 0px), var(--amp-user-safe-bottom, var(--amp-host-safe-bottom, 0px))); padding: calc(16px + var(--top)) 16px calc(16px + var(--bottom)); box-sizing: border-box; }
  .scrim { position: absolute; inset: 0; border: 0; background: var(--amp-scrim); backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75); -webkit-backdrop-filter: blur(var(--amp-focus-blur)) brightness(.75); }
  .box {
    position: relative; width: 100%; background: var(--amp-panel); border: 1px solid var(--amp-border);
    border-radius: var(--amp-radius-lg); box-shadow: var(--amp-shadow-menu); padding: 20px;
    display: flex; flex-direction: column; gap: 14px; box-sizing: border-box; max-height: calc(100vh - 32px - var(--top) - var(--bottom)); max-height: calc(100dvh - 32px - var(--top) - var(--bottom)); overflow: hidden;
  }
  .body { flex: 1 1 auto; min-height: 0; overflow: auto; overscroll-behavior: contain; display: flex; flex-direction: column; gap: 10px; margin: 0 -20px; padding: 0 20px; }
  .head { display: flex; align-items: center; gap: 12px; }
  h2 { flex: 1; margin: 0; font-size: 20px; }
  .x { width: 34px; height: 34px; border: 0; border-radius: 10px; background: var(--amp-raised-low); color: var(--amp-text-soft); cursor: pointer; }
  .actions { flex: none; display: flex; justify-content: flex-end; gap: 8px; flex-wrap: wrap; padding-top: 12px; margin-top: -2px; border-top: 1px solid var(--amp-line); }
</style>
