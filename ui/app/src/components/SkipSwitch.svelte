<script lang="ts">
  // On = this song is left out of Play all and Shuffle (it still plays when picked). Same switch in
  // Library and in the Player's song list.
  import { skips } from '../lib/skips.svelte'
  let { id, title }: { id: string, title: string } = $props()
  const on = $derived(skips.has(id))
</script>

<button class={['skip', on && 'on']} role="switch" aria-checked={on}
  aria-label="Skip {title} in Play all and Shuffle" title={on ? 'Skipped in Play all and Shuffle' : 'Skip in Play all and Shuffle'}
  onclick={e => { e.stopPropagation(); skips.toggle(id) }} onpointerdown={e => e.stopPropagation()}><span></span></button>

<style>
  .skip { flex: none; width: 34px; height: 20px; border-radius: 10px; border: 0; padding: 2px; background: var(--amp-field); cursor: pointer; display: flex; }
  .skip span { width: 16px; height: 16px; border-radius: 8px; background: var(--amp-text-dim); transition: transform var(--amp-dur) var(--amp-ease-out); }
  .skip.on { background: var(--amp-warn); }
  .skip.on span { transform: translateX(14px); background: var(--amp-on-accent); }
</style>
