<script lang="ts">
  // Analysis at a glance: an empty box while waiting, a filling box while it runs, a ticked box when
  // done, a warning when it failed. Colour + shape + the label for screen readers and hover.
  import { analysisLabel, type Analysis } from '../lib/library'
  let { state, label = false }: { state: Analysis, label?: boolean } = $props()
  const kind = $derived(state === 'waiting' ? 'wait' : state === 'running' ? 'run' : state === 'failed' ? 'fail' : 'done')
  const text = $derived(state === 'waiting' ? 'Waiting for analysis' : state === 'running' ? 'Analysing now' : state === 'failed' ? 'Analysis failed' : `Analysed${state === 'yours' ? ' · your edits kept' : state === 'new_cues' ? ' · new cues to review' : ''}`)
</script>

<span class={['mark', kind]} title={text} role="img" aria-label={text}>
  <svg viewBox="0 0 20 20" aria-hidden="true">
    {#if kind === 'fail'}
      <path d="M10 2.5 19 17.5H1Z" class="box" /><path d="M10 8v4.5M10 15v.01" class="line" />
    {:else}
      <rect x="2" y="2" width="16" height="16" rx="4" class="box" />
      {#if kind === 'done'}<path d="M5.5 10.2 8.6 13.2 14.6 6.8" class="line" />{/if}
      {#if kind === 'run'}<rect x="5" y="5" width="10" height="10" rx="2" class="fill" />{/if}
    {/if}
  </svg>
  {#if label}<span class="lbl">{analysisLabel[state]}</span>{/if}
</span>

<style>
  .mark { display: inline-flex; align-items: center; gap: 6px; flex: none; font-size: 12px; font-weight: 700; }
  svg { width: 18px; height: 18px; }
  .box { fill: none; stroke: currentColor; stroke-width: 2; }
  .line { fill: none; stroke: currentColor; stroke-width: 2.4; stroke-linecap: round; stroke-linejoin: round; }
  .fill { fill: currentColor; opacity: .55; }
  .wait { color: var(--amp-text-dim); }
  .run { color: var(--amp-info); }
  .run .fill { animation: fill 1.2s ease-in-out infinite; }
  @keyframes fill { 50% { opacity: .15 } }
  @media (prefers-reduced-motion: reduce) { .run .fill { animation: none; } }
  .done { color: var(--amp-ok); }
  .done .box { fill: color-mix(in srgb, currentColor 22%, transparent); }
  .fail { color: var(--amp-danger); }
</style>
