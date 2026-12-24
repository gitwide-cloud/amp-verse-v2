<script lang="ts">
  // Who can see a song, at a glance and one tap to change: (P) Public, (U) Unlisted, incognito Private.
  // Filled = set on this song; dashed = what it gets from the library default.
  import { Icon } from '@amp/kit'
  import { LEVELS, type Visibility } from '../lib/partners'
  let { value, inherited, title, onchange }: {
    value: Visibility | null, inherited: Visibility, title: string, onchange: (v: Visibility | null) => void
  } = $props()
  const shown = $derived(value ?? inherited)
</script>

<div class="dots" role="radiogroup" aria-label="Visibility of {title}">
  {#each LEVELS as l (l.id)}
    <button type="button" role="radio" class={['dot', l.id, shown === l.id && (value ? 'on' : 'inherit')]} aria-checked={value === l.id}
      title="{l.name}: {l.about}{shown === l.id && !value ? ' (library default)' : ''}{value === l.id ? '. Tap again to follow the default' : ''}"
      onclick={e => { e.stopPropagation(); onchange(value === l.id ? null : l.id) }} onpointerdown={e => e.stopPropagation()}>
      {#if l.id === 'private'}<Icon name="incognito" size={15} stroke={2} />{:else}{l.name[0]}{/if}
    </button>
  {/each}
</div>

<style>
  .dots { display: flex; gap: 4px; }
  .dot {
    --tone: var(--amp-text-dim);
    width: 28px; height: 28px; flex: none; display: grid; place-items: center; padding: 0; cursor: pointer;
    border-radius: var(--amp-radius); border: 1px solid transparent; background: var(--amp-raised);
    color: var(--amp-text-dim); font: 800 12px var(--amp-font);
  }
  .dot:hover { background: var(--amp-raised-low); color: var(--amp-text); }
  .public { --tone: var(--amp-ok); }
  .unlisted { --tone: var(--amp-info); }
  .private { --tone: var(--amp-accent-violet); }
  .dot.on { background: var(--tone); border-color: var(--tone); color: var(--amp-on-accent); }
  .dot.inherit { border: 1px dashed var(--tone); color: var(--tone); }
  .dot:focus-visible { outline: 2px solid var(--amp-accent); outline-offset: 2px; }
</style>
