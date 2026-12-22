<script lang="ts">
  // Round filter chip with a status dot (device chips on the Library screen).
  import type { Snippet } from 'svelte'
  interface Props { selected?: boolean, dot?: string, onclick?: () => void, children: Snippet }
  let { selected = false, dot, onclick, children }: Props = $props()
</script>

<button class={{ selected }} aria-pressed={selected} {onclick}>
  {#if dot}<span class="dot" style:background={dot}></span>{/if}
  {@render children()}
</button>

<style>
  button {
    display: flex; align-items: center; gap: 8px; height: 34px; padding: 0 14px;
    border-radius: var(--amp-radius-pill); font: 600 13px var(--amp-font); cursor: pointer;
    border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text-muted);
  }
  .selected { border-color: var(--amp-text); background: var(--amp-text); color: var(--amp-bg); }
  .dot { width: 8px; height: 8px; border-radius: 50%; }
</style>
