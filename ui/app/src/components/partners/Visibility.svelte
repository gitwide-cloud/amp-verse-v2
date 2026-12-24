<script lang="ts">
  // Who can see a song, folder or playlist (spec #57 §2):
  // Public = home, partners and circles · Unlisted = home; partners can ask · Private = only this device.
  import { Icon } from '@amp/kit'
  import { LEVELS, type Visibility } from '../../lib/partners'
  interface Props { value: Visibility | null, label: string, onchange: (v: Visibility) => void, compact?: boolean, inherited?: Visibility | null }
  let { value, label, onchange, compact = false, inherited = null }: Props = $props()
  const shown = $derived(value ?? inherited)
</script>

<div class="vis" class:compact role="radiogroup" aria-label={label}>
  {#each LEVELS as l}
    <button role="radio" aria-checked={value === l.id} class={['opt', l.id, { on: shown === l.id, inherited: !value && inherited === l.id }]} title={l.about} onclick={() => onchange(l.id)}>
      <b>{#if l.id === 'private'}<Icon name="incognito" size={14} stroke={2} />{:else}<span class="tag">{l.name[0]}</span>{/if} {l.name}</b>{#if !compact}<small>{l.about}</small>{/if}
    </button>
  {/each}
</div>
{#if !value && inherited && !compact}<p class="from">Following the library default ({LEVELS.find(l => l.id === inherited)?.name}).</p>{/if}

<style>
  .vis { display: grid; grid-template-columns: repeat(3, 1fr); gap: 6px; }
  .opt { display: flex; flex-direction: column; align-items: flex-start; gap: 2px; padding: 8px 10px; text-align: left; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: inherit; font-size: 13px; cursor: pointer; }
  .compact .opt { align-items: center; padding: 5px 8px; font-size: 12px; }
  .opt small { font-size: 11px; color: var(--amp-text-dim); line-height: 1.3; }
  /* Same colours as the song list's P / U / incognito buttons. */
  .public { --tone: var(--amp-ok); }
  .unlisted { --tone: var(--amp-info); }
  .private { --tone: var(--amp-accent-violet); }
  .opt.on { border-color: var(--tone); background: var(--amp-selected); }
  .opt.on b { color: var(--tone); }
  .opt.inherited { border-style: dashed; }
  .opt b { display: inline-flex; align-items: center; gap: 5px; }
  .tag { display: inline-grid; place-items: center; width: 16px; height: 16px; border-radius: 4px; font-size: 10px; background: var(--tone); color: var(--amp-on-accent); }
  .from { margin: 4px 0 0; font-size: 11px; color: var(--amp-text-dim); }
</style>
