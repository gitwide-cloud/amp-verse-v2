<script lang="ts">
  // Cast › Receive: this device as an AMP Verse receiver that stays on and listens for a sender
  // (another AMP Verse device sending to "AMP receiver"). Engine side: cast.receiver / cast.receiver_set (issue 338).
  import { onMount } from 'svelte'
  import Toggle from './Toggle.svelte'
  import { call, listen, EngineError } from '../lib/engine'

  type Accept = 'profile' | 'household' | 'paired'
  interface Receiver {
    on: boolean, name: string, accept: Accept, delay_ms: number, volume: number,
    receiving: { from: string, title?: string, artist?: string } | null
  }
  let r: Receiver | null = $state(null)
  let phase: 'loading' | 'ready' | 'missing' = $state('loading')
  let busy = $state(false)
  let note = $state('')
  let nameField = $state('')

  const ACCEPT: { id: Accept, name: string, about: string }[] = [
    { id: 'profile', name: 'My devices', about: 'Only devices linked to your profile' },
    { id: 'household', name: 'Everyone at home', about: 'Any profile on this server' },
    { id: 'paired', name: 'Any paired device', about: 'Includes guests' },
  ]

  onMount(() => {
    void load()
    return listen(['cast.receiver'], a => { r = a.data as Receiver })
  })
  async function load() {
    try { r = await call<Receiver>('cast', 'receiver'); nameField = r.name; phase = 'ready' }
    catch (e) { phase = e instanceof EngineError && ['not_implemented', 'not_found', 'bad_params'].includes(e.code) ? 'missing' : 'ready'; if (phase === 'ready') note = 'Couldn\'t load the receiver.' }
  }
  async function set(patch: Partial<Receiver>) {
    if (!r) return
    busy = true; note = ''
    try { r = await call<Receiver>('cast', 'receiver_set', patch) }
    catch (e) { note = (e as Error).message || 'Couldn\'t change that.' }
    busy = false
  }
  let nameTimer: ReturnType<typeof setTimeout> | undefined
  const rename = () => { clearTimeout(nameTimer); nameTimer = setTimeout(() => { const n = nameField.trim(); if (n && n !== r?.name) void set({ name: n }) }, 500) }
</script>

<section class="panel recv" aria-labelledby="recv-h">
  <div class="rh">
    <div>
      <h2 id="recv-h">Receive</h2>
      <p class="meta">Let other AMP Verse devices send music here. It stays on and listens for a sender.</p>
    </div>
    {#if phase === 'ready' && r}
      <Toggle on={r.on} disabled={busy} label="Receive on this device" onchange={(v: boolean) => set({ on: v })} />
    {/if}
  </div>

  {#if phase === 'loading'}<p class="meta">Loading…</p>
  {:else if phase === 'missing'}<p class="meta">Receiving arrives with the next update.</p>
  {:else if r}
    <div class="status" class:live={!!r.receiving} class:on={r.on}>
      <span class="dot" aria-hidden="true"></span>
      {#if !r.on}Off. Senders won't see this device.
      {:else if r.receiving}Playing from <b>{r.receiving.from}</b>{#if r.receiving.title}: {r.receiving.title}{#if r.receiving.artist} · {r.receiving.artist}{/if}{/if}
      {:else}Listening for a sender as <b>{r.name}</b>{/if}
    </div>
    <div class="fields">
      <label class="f"><span>Name senders see</span>
        <input class="amp-field" bind:value={nameField} maxlength="32" oninput={rename} /></label>
      <fieldset class="f"><legend>Who can send here</legend>
        <div class="seg" role="radiogroup" aria-label="Who can send here">
          {#each ACCEPT as a (a.id)}
            <button role="radio" aria-checked={r.accept === a.id} class:on={r.accept === a.id} title={a.about} disabled={busy} onclick={() => set({ accept: a.id })}>{a.name}</button>
          {/each}
        </div>
      </fieldset>
      <label class="f"><span>Delay {r.delay_ms > 0 ? '+' : ''}{r.delay_ms} ms</span>
        <input type="range" min="-500" max="2000" step="10" value={r.delay_ms} onchange={e => set({ delay_ms: Number(e.currentTarget.value) })} /></label>
      <label class="f"><span>Volume {r.volume}%</span>
        <input type="range" min="0" max="100" value={r.volume} onchange={e => set({ volume: Number(e.currentTarget.value) })} /></label>
    </div>
  {/if}
  {#if note}<p class="amp-error" role="alert">{note}</p>{/if}
</section>

<style>
  .recv { display: flex; flex-direction: column; gap: 12px; padding: 16px; }
  .rh { display: flex; align-items: flex-start; gap: 12px; justify-content: space-between; }
  h2 { margin: 0; font-size: 18px; }
  .meta { color: var(--amp-text-dim); font-size: 13px; margin: 2px 0 0; }
  .status { display: flex; align-items: center; gap: 8px; font-size: 14px; color: var(--amp-text-muted); }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: var(--amp-text-dim); flex: none; }
  .status.on .dot { background: var(--amp-ok); }
  .status.live .dot { background: var(--amp-accent); }
  .fields { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 12px; }
  .f { display: flex; flex-direction: column; gap: 6px; border: 0; margin: 0; padding: 0; font-size: 13px; font-weight: 600; }
  .f legend { margin-bottom: 6px; }
  .f input[type='range'] { accent-color: var(--amp-accent); }
  .seg { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 4px; padding: 4px; border-radius: var(--amp-radius); background: var(--amp-field); border: 1px solid var(--amp-border); }
  .seg button { min-height: 36px; border: 0; border-radius: 8px; background: transparent; color: var(--amp-text-muted); font: inherit; font-size: 12.5px; font-weight: 600; cursor: pointer; }
  .seg button.on { background: var(--amp-raised); color: var(--amp-text); }
</style>
