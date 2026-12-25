<script lang="ts">
  // The everyday Cast button (top right, like Google Cast anywhere else): send what's playing to ONE
  // Google speaker or speaker group. Only there when Cast is installed. Sending to several outputs,
  // DLNA, AMP Verse receivers, volumes and delays is the Cast screen's job (advanced routing).
  import { Dialog, Icon } from '@amp/kit'
  import type { Output } from '@amp/api/cast'
  import { call, listen } from '../lib/engine'
  import { installed } from '../lib/modules.svelte'

  let open = $state(false)
  let outs = $state<Output[]>([])
  let looking = $state(false)
  let busy = $state<string | null>(null)
  let note = $state('')
  const google = (o: Output) => o.kind === 'chromecast' || o.id.startsWith('google-')
  const speakers = $derived(outs.filter(google))
  const current = $derived(speakers.find(o => o.active) ?? null)
  // Casting set up in the Cast screen (several outputs, DLNA, receivers): don't fight it from here.
  const advanced = $derived(outs.filter(o => o.active && !google(o)).length > 0 || speakers.filter(o => o.active).length > 1)

  const hasCast = $derived(installed.has('cast'))
  async function load(discover = false) {
    looking = discover
    try { outs = await call<Output[]>('cast', 'outputs', discover ? { discover: true } : {}) } catch { /* Cast not running yet */ }
    looking = false
  }
  $effect(() => {
    if (!hasCast) return
    void load()
    return listen(['cast.state', 'cast.outputs'], a => (outs = a.data as Output[]))
  })
  async function choose(o: Output | null) {
    note = ''; busy = o?.id ?? 'off'
    try {
      for (const s of speakers) if (s.active && s.id !== o?.id) outs = await call<Output[]>('cast', 'stop', { output: s.id })
      if (o && !o.active) outs = await call<Output[]>('cast', 'start', { outputs: [o.id] })
      if (o) open = false
    } catch (e) { note = (e as Error).message || `Couldn't reach ${o?.name ?? 'the speaker'}.` }
    busy = null
  }
  const title = $derived(current ? `Casting to ${current.name}` : advanced ? 'Casting (set up in Cast)' : 'Cast')
</script>

{#if hasCast}
  <button class={['cast', (current || advanced) && 'on']} onclick={() => { open = true; void load() }} aria-label={title} {title}>
    <Icon name="cast" size={20} />
  </button>

  <Dialog {open} title={advanced ? 'Casting from the Cast screen' : current ? `Casting to ${current.name}` : 'Cast to'} onclose={() => (open = false)} width={420}>
    {#if advanced}
      <p class="fine">You're sending to several places from the Cast screen. Change it there, or pick one speaker here to switch to just that.</p>
    {/if}
    {#if note}<p class="err" role="alert">{note}</p>{/if}
    <ul class="list" role="radiogroup" aria-label="Speakers and groups">
      {#each speakers as o (o.id)}
        <li><button role="radio" aria-checked={o.active} class:on={o.active} disabled={!!busy} onclick={() => choose(o)}>
          <Icon name="speaker" size={18} /><span class="t"><b>{o.name}</b>{#if o.note}<small>{o.note}</small>{/if}</span>
          <span class="state">{busy === o.id ? 'Connecting…' : o.active ? 'Playing' : ''}</span>
        </button></li>
      {:else}
        <li class="fine">{looking ? 'Looking for speakers…' : 'No Google speakers found on this network.'}</li>
      {/each}
    </ul>
    {#snippet actions()}
      <a class="amp-btn" href="#/cast" onclick={() => (open = false)}>Advanced routing</a>
      <button class="amp-btn" disabled={looking} onclick={() => load(true)}>{looking ? 'Looking…' : 'Look again'}</button>
      {#if current}<button class="amp-btn danger" disabled={!!busy} onclick={() => choose(null)}>Stop casting</button>{/if}
    {/snippet}
  </Dialog>
{/if}

<style>
  .cast { display: grid; place-items: center; width: 38px; height: 38px; padding: 0; border: 0; border-radius: var(--amp-radius); background: none; color: var(--amp-text-soft); cursor: pointer; flex: none; }
  .cast:hover { color: var(--amp-text); background: var(--amp-raised); }
  .cast.on { color: var(--amp-accent); }
  .fine { font-size: 13px; color: var(--amp-text-dim); margin: 0 0 8px; }
  .err { color: var(--amp-danger); font-size: 13px; margin: 0 0 8px; }
  .list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; }
  .list button { display: flex; align-items: center; gap: 12px; width: 100%; padding: 12px; border: 1px solid transparent; border-radius: var(--amp-radius); background: var(--amp-raised); color: var(--amp-text); font: inherit; text-align: left; cursor: pointer; }
  .list button:hover { border-color: var(--amp-border); }
  .list button.on { border-color: var(--amp-accent); color: var(--amp-accent); }
  .t { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .t small { color: var(--amp-text-dim); }
  .state { font-size: 12px; color: var(--amp-text-dim); }
</style>
