<script lang="ts">
  // A button that becomes its own progress bar while the work runs (stem prep, export, download),
  // then shows the result. progress: null = idle, 0..1 = running, 1 with done = finished.
  import type { Snippet } from 'svelte'
  interface Props {
    progress: number | null
    done?: boolean
    label: string          // "Prepare stems"
    running?: string       // "Preparing stems"
    finished?: string      // "Stems ready"
    onclick?: () => void
    oncancel?: () => void
    icon?: Snippet
  }
  let { progress, done = false, label, running = label, finished = 'Done', onclick, oncancel, icon }: Props = $props()
  const busy = $derived(progress !== null && !done)
  const pct = $derived(Math.round((progress ?? 0) * 100))
</script>

{#if busy}
  <div class="bar" role="progressbar" aria-label={running} aria-valuemin="0" aria-valuemax="100" aria-valuenow={pct}>
    <span class="fill" style:--p={progress ?? 0}></span>
    <span class="text">{running} · {pct}%</span>
    {#if oncancel}<button class="cancel" aria-label="Cancel {running}" onclick={oncancel}>✕</button>{/if}
  </div>
{:else}
  <button class={['go', { done }]} {onclick} disabled={done}>
    {#if icon}{@render icon()}{/if}{done ? finished : label}
  </button>
{/if}

<style>
  .go, .bar {
    height: 44px; min-width: 200px; border-radius: var(--amp-radius); font: 700 14px var(--amp-font);
    transition: background var(--amp-dur) var(--amp-ease-in-out);
  }
  .go { display: inline-flex; align-items: center; justify-content: center; gap: 8px; padding: 0 18px; border: 0; cursor: pointer; background: var(--amp-accent); color: var(--amp-bg); }
  .go.done { background: var(--amp-raised-low); color: var(--amp-ok-soft); cursor: default; }
  .bar { position: relative; display: inline-flex; align-items: center; overflow: hidden; background: var(--amp-raised-low); border: 1px solid var(--amp-border); animation: morph var(--amp-dur) var(--amp-ease-in-out); }
  .fill { position: absolute; inset: 0; background: color-mix(in srgb, var(--amp-accent) 35%, transparent); transform-origin: left; transform: scaleX(var(--p)); transition: transform var(--amp-dur-slow) var(--amp-ease-in-out); }
  .text { position: relative; flex: 1; text-align: center; color: var(--amp-text); }
  .cancel { position: relative; width: 36px; height: 36px; margin-right: 4px; border: 0; border-radius: 8px; background: transparent; color: var(--amp-text-muted); cursor: pointer; }
  @keyframes morph { from { transform: scaleY(.9); opacity: .6; } to { transform: none; opacity: 1; } }
</style>
