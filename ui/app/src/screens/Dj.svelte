<script lang="ts">
  // DJ: Deck A · Mixer · Deck B, with DJ⚡Ai underneath. On phones the three swipe as pages.
  import { onMount } from 'svelte'
  import { Pager } from '@amp/kit'
  import Deck from '../components/dj/Deck.svelte'
  import Mixer from '../components/dj/Mixer.svelte'
  import AutoMix from '../components/dj/AutoMix.svelte'
  import SongPicker from '../components/dj/SongPicker.svelte'
  import { dj } from '../lib/dj.svelte'
  import { call } from '../lib/engine'

  let picking = $state(false)
  let target: 'a' | 'b' = $state('a')
  let width = $state(1200)
  let page = $state(0)
  let outputs: string[] = $state([])
  let main = $state('default')
  let phones = $state('default')
  const narrow = $derived(width < 960)
  const pages = ['a', 'mixer', 'b'] as const

  onMount(() => {
    const stop = dj.start()
    call<string[]>('dj', 'outputs').then(o => (outputs = o)).catch(() => {})
    return stop
  })
  function pick(deck: 'a' | 'b') { target = deck; picking = true }
  const outputName = (o: string) => o === 'default' ? 'System default' : o === 'null' ? 'No sound' : o
  async function setOutput(kind: 'set_output' | 'set_preview_output', device_id: string) {
    await dj.act('dj', kind, { device_id }, `Couldn't switch to “${outputName(device_id)}”.`)
  }
</script>

<div class="dj" bind:clientWidth={width}>
  {#if dj.status === 'loading'}
    <p class="state">Starting the DJ…</p>
  {:else if dj.status === 'missing'}
    <p class="state">The DJ isn't installed in this edition. Add it from Manage add-ons.</p>
  {:else if dj.status === 'error'}
    <div class="state"><b>Couldn't reach the DJ.</b><span>{dj.problem}</span><button onclick={() => dj.load()}>Try again</button></div>
  {:else}
    <div class="bar">
      <label>Output
        <select bind:value={main} onchange={() => setOutput('set_output', main)}>
          {#each outputs.length ? outputs : ['default'] as o}<option value={o}>{outputName(o)}</option>{/each}
        </select>
      </label>
      <label>Headphones
        <select bind:value={phones} onchange={() => setOutput('set_preview_output', phones)}>
          {#each outputs.length ? outputs : ['default'] as o}<option value={o}>{outputName(o)}</option>{/each}
        </select>
      </label>
      <span class="grow"></span>
      {#if dj.state?.transitioning}<span class="live">Mixing…</span>{/if}
      <button onclick={() => pick(dj.state?.a.song && !dj.state?.b.song ? 'b' : 'a')}>Load a song</button>
    </div>

    {#if narrow}
      <div class="tabs" role="tablist" aria-label="DJ pages">
        {#each ['Deck A', 'Mixer', 'Deck B'] as name, i}
          <button role="tab" aria-selected={page === i} class:on={page === i} onclick={() => (page = i)}>{name}</button>
        {/each}
      </div>
      <Pager pages={[...pages]} bind:page label="Decks and mixer">
        {#snippet children(item)}
          {#if item === 'mixer'}<Mixer />{:else}<Deck deck={item} onload={() => pick(item)} />{/if}
        {/snippet}
      </Pager>
    {:else}
      <div class="decks">
        <Deck deck="a" onload={() => pick('a')} />
        <Mixer />
        <Deck deck="b" onload={() => pick('b')} />
      </div>
    {/if}

    {#if dj.note}<p class="note" role="status">{dj.note}</p>{/if}
    {#if dj.aiInstalled}<AutoMix />{/if}
  {/if}
</div>

<SongPicker open={picking} bind:deck={target} onclose={() => (picking = false)} />

<style>
  .dj { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 14px; padding: 20px 24px 32px; min-width: 0; }
  @media (max-width: 720px) { .dj { padding: 12px 12px 24px; } }
  .bar { display: flex; align-items: flex-end; gap: 12px; flex-wrap: wrap; }
  .bar label { display: flex; flex-direction: column; gap: 3px; font-size: 11px; color: var(--amp-text-dim); text-transform: uppercase; letter-spacing: .05em; }
  select { font: inherit; font-size: 13px; text-transform: none; letter-spacing: 0; padding: 7px 9px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); max-width: 220px; }
  .grow { flex: 1; }
  @media (max-width: 720px) { .bar label { flex: 1 1 140px; } select { max-width: none; width: 100%; } .grow { display: none; } .bar > button { flex: 1 1 100%; } }
  button { font: inherit; font-size: 13px; font-weight: 600; padding: 8px 14px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); cursor: pointer; }
  .live { font-size: 12px; font-weight: 700; color: var(--amp-accent); }
  .decks { display: grid; grid-template-columns: minmax(0, 1fr) minmax(260px, .8fr) minmax(0, 1fr); gap: 12px; align-items: start; }
  .tabs { display: flex; gap: 4px; }
  .tabs button { flex: 1; }
  .tabs button.on { background: var(--amp-selected); border-color: var(--amp-accent); color: var(--amp-accent); }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .state { display: flex; flex-direction: column; gap: 8px; align-items: flex-start; padding: 40px 8px; color: var(--amp-text-soft); }
</style>
