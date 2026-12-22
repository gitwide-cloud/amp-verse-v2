<script lang="ts" generics="T extends string">
  // A small button showing the current view; its menu (grown from the button) picks another.
  import Menu from './Menu.svelte'
  interface Props { label: string, value: T, options: { id: T, name: string, hint?: string }[], onchange: (id: T) => void }
  let { label, value, options, onchange }: Props = $props()
  let button: HTMLButtonElement | undefined = $state()
  let open = $state(false)
  const current = $derived(options.find(o => o.id === value)?.name ?? value)
</script>

<button bind:this={button} class="switch" aria-haspopup="menu" aria-expanded={open} aria-label="{label}: {current}" onclick={() => (open = !open)}>
  <span>{current}</span>
  <svg viewBox="0 0 24 24" aria-hidden="true" class:open><path d="M6 9l6 6 6-6" /></svg>
</button>
{#if open && button}
  <Menu anchor={button} title={label} width={260} onclose={() => (open = false)}
    items={options.map(o => ({ label: (o.id === value ? '✓ ' : '') + o.name, hint: o.hint, onselect: () => onchange(o.id) }))} />
{/if}

<style>
  .switch {
    display: inline-flex; align-items: center; gap: 6px; height: 36px; padding: 0 12px 0 14px; border-radius: var(--amp-radius-pill);
    border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: 700 14px var(--amp-font); cursor: pointer;
  }
  svg { width: 14px; height: 14px; fill: none; stroke: var(--amp-text-muted); stroke-width: 2.6; stroke-linecap: round; transition: transform var(--amp-dur) var(--amp-ease-in-out); }
  svg.open { transform: rotate(180deg); }
</style>
