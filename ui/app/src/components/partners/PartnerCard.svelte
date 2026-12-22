<script lang="ts">
  // One partner server: name, online, sharing, what to copy and when, speed and disk limits,
  // copy now (with an estimate first), stop syncing, pause sharing, unpair.
  import { Dialog, HoldButton, Pill } from '@amp/kit'
  import Toggle from '../Toggle.svelte'
  import { call } from '../../lib/engine'
  import { ago, bytes, when, type CopyProgress, type Estimate, type Partner, type SyncSettings } from '../../lib/partners'
  interface Summary { id: string, name: string }
  interface Props { partner: Partner, playlists: Summary[], progress?: CopyProgress, onchange: () => void, say: (t: string) => void }
  let { partner: p, playlists, progress, onchange, say }: Props = $props()

  let open = $state(false)
  let estimate: Estimate | null = $state(null)
  let estimating = $state(false)
  let unpairing = $state(false)
  let name = $state(p.name)
  $effect(() => { name = p.name })

  async function set(patch: { name?: string, sharing?: 'on' | 'paused', sync?: Partial<SyncSettings> }) {
    const params = { id: p.id, ...patch, ...(patch.sync ? { sync: { ...p.sync, ...patch.sync } } : {}) }
    try { await call('server', 'partner_set', params); onchange() } catch (e) { say((e as Error).message || 'Couldn\'t change that.') }
  }
  const scope = () => p.sync.mode === 'all' ? { all: true } : { playlists: p.sync.playlists }
  async function estimateCopy() {
    if (p.sync.mode === 'playlists' && !p.sync.playlists.length) { say('Pick at least one playlist to copy.'); return }
    estimating = true
    try { estimate = await call<Estimate>('server', 'copy_estimate', { partner: p.id, scope: scope() }) }
    catch { say(`Couldn't reach ${p.name} to work out the size.`) }
    estimating = false
  }
  async function copyNow() {
    const e = estimate; estimate = null
    if (!e?.fits) return
    try { await call('server', 'copy', { partner: p.id, scope: scope() }); say(`Copying ${e.songs.toLocaleString()} songs from ${p.name}. You can keep working.`) }
    catch (err) { say((err as Error).message || 'Couldn\'t start the copy.') }
  }
  async function job(action: 'copy_pause' | 'copy_resume' | 'copy_cancel') {
    if (!progress) return
    try { await call('server', action, { job: progress.job }) } catch { say('Couldn\'t change the copy.') }
  }
  async function unpair() {
    try { await call('server', 'partner_unpair', { id: p.id }); unpairing = false; onchange(); say(`${p.name} is unpaired. Songs already copied stay here.`) }
    catch { say('Couldn\'t unpair. Try again.') }
  }
  function togglePlaylist(id: string, on: boolean) {
    const next = on ? [...new Set([...p.sync.playlists, id])] : p.sync.playlists.filter(x => x !== id)
    set({ sync: { playlists: next } })
  }
  const running = $derived(progress && !['finished', 'canceled', 'failed'].includes(progress.state))
</script>

<li class="card" data-partner={p.id}>
  <div class="top">
    <span class="dot" class:on={p.online} aria-hidden="true"></span>
    <div class="who">
      <input class="name" bind:value={name} aria-label="Partner name" onchange={() => name.trim() && name !== p.name && set({ name: name.trim() })} />
      <span>{p.online ? `Online · ${p.mode === 'direct' ? 'direct' : 'through Tailscale'}` : `Offline · last seen ${ago(p.last_seen)}`}</span>
    </div>
    {#if p.sharing === 'paused'}<Pill tone="warn">Sharing paused</Pill>
    {:else if p.sync.mode === 'off'}<Pill>Not syncing</Pill>
    {:else}<Pill tone="ok">{p.sync.mode === 'all' ? 'Copies everything' : `Copies ${p.sync.playlists.length} ${p.sync.playlists.length === 1 ? 'playlist' : 'playlists'}`}</Pill>{/if}
    <button class="amp-btn small" aria-expanded={open} onclick={() => (open = !open)}>{open ? 'Done' : 'Settings'}</button>
  </div>

  {#if running && progress}
    <div class="progress" role="status">
      <span>{progress.state === 'paused' ? 'Paused' : 'Copying'} from {p.name} · {progress.done.toLocaleString()} of {progress.total.toLocaleString()} songs · {bytes(progress.bytes)}</span>
      <progress max={progress.total || 1} value={progress.done}></progress>
      <div class="row">
        {#if progress.state === 'paused'}<button class="amp-btn small" onclick={() => job('copy_resume')}>Resume</button>
        {:else}<button class="amp-btn small" onclick={() => job('copy_pause')}>Pause</button>{/if}
        <button class="amp-btn small ghost" onclick={() => job('copy_cancel')}>Cancel</button>
      </div>
      {#if progress.message}<small>{progress.message}</small>{/if}
    </div>
  {/if}

  <p class="stats">{p.stats.songs_copied ? `${p.stats.songs_copied.toLocaleString()} songs copied (${bytes(p.stats.bytes_copied)})` : 'Nothing copied yet'} · last run {ago(p.stats.last_run)}{p.sync.mode !== 'off' ? ` · next ${when(p.stats.next_run)}` : ''}</p>

  {#if open}
    <div class="settings">
      <fieldset>
        <legend>Copy music from {p.name}</legend>
        <div class="modes" role="radiogroup" aria-label="What to copy from {p.name}">
          {#each [['off', 'Nothing', 'Stream songs when you play them'], ['playlists', 'Chosen playlists', 'Keep copies of the playlists you pick'], ['all', 'Everything', 'A full copy of what they share']] as [id, label, about]}
            <button role="radio" aria-checked={p.sync.mode === id} class:on={p.sync.mode === id} onclick={() => set({ sync: { mode: id as SyncSettings['mode'] } })}>
              <b>{label}</b><small>{about}</small>
            </button>
          {/each}
        </div>
        {#if p.sync.mode === 'playlists'}
          <ul class="lists">
            {#each playlists as l (l.id)}
              <li><label><input type="checkbox" checked={p.sync.playlists.includes(l.id)} onchange={e => togglePlaylist(l.id, e.currentTarget.checked)} /> {l.name}</label></li>
            {:else}<li class="dim">{p.online ? `${p.name} has no playlists it shares.` : `Connect to ${p.name} to see its playlists.`}</li>{/each}
          </ul>
        {/if}
        {#if p.sync.mode !== 'off'}
          <div class="grid">
            <label>Check for new music every
              <select value={p.sync.every_days} onchange={e => set({ sync: { every_days: Number(e.currentTarget.value) } })}>
                {#each [1, 2, 3, 7, 14, 30, 60] as d}<option value={d}>{d === 1 ? 'day' : `${d} days`}</option>{/each}
              </select></label>
            <label>Between
              <input type="time" value={p.sync.window.start} onchange={e => set({ sync: { window: { ...p.sync.window, start: e.currentTarget.value } } })} />
              and <input type="time" value={p.sync.window.end} onchange={e => set({ sync: { window: { ...p.sync.window, end: e.currentTarget.value } } })} /></label>
            <label>Speed limit
              <select value={p.sync.max_mbps ?? 0} onchange={e => { const v = Number(e.currentTarget.value); set({ sync: { max_mbps: v || null } }) }}>
                {#each [[0, 'No limit'], [10, '10 Mbps'], [25, '25 Mbps'], [50, '50 Mbps'], [100, '100 Mbps']] as [v, l]}<option value={v}>{l}</option>{/each}
              </select></label>
            <label>Stop when copies reach
              <input type="number" min="1" max="100000" value={p.sync.disk_limit_gb} onchange={e => set({ sync: { disk_limit_gb: Math.max(1, Number(e.currentTarget.value)) } })} /> GB</label>
          </div>
          <div class="row">
            <button class="amp-btn primary" disabled={estimating || !!running || !p.online} onclick={estimateCopy}>{estimating ? 'Working out the size…' : 'Copy now'}</button>
            {#if !p.online}<span class="dim">{p.name} is offline.</span>{/if}
          </div>
        {/if}
        <p class="fine">Copies go into your library home under “From {p.name}”. Nothing is ever deleted here, even if {p.name} removes a song. Only songs {p.name} marks Public are copied.</p>
      </fieldset>

      <div class="switchrow">
        <div><b>Share with {p.name}</b><span>{p.sharing === 'on' ? `${p.name} can see your Public music and ask for Unlisted songs.` : `Paused: ${p.name} can't see or copy anything from here, and this server stops copying from it. You stay paired.`}</span></div>
        <Toggle on={p.sharing === 'on'} label="Share with {p.name}" onchange={on => set({ sharing: on ? 'on' : 'paused' })} />
      </div>

      <div class="row end">
        <button class="amp-btn ghost danger" onclick={() => (unpairing = true)}>Unpair {p.name}…</button>
      </div>
    </div>
  {/if}
</li>

<Dialog open={!!estimate} title="Copy from {p.name}?" onclose={() => (estimate = null)}>
  {#if estimate}
    <p class="big">{estimate.songs.toLocaleString()} songs · {bytes(estimate.bytes)}</p>
    <p>You have {bytes(estimate.free_bytes)} free here.{estimate.songs ? '' : ' Everything is already copied.'}</p>
    {#if !estimate.fits}<p class="warn">That doesn't fit. Lower the copy limit, pick fewer playlists, or free up space first.</p>{/if}
    <p class="fine">It runs in the background{p.sync.max_mbps ? `, at up to ${p.sync.max_mbps} Mbps` : ''}. Songs you already have are skipped.</p>
  {/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (estimate = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={!estimate?.fits || !estimate?.songs} onclick={copyNow}>Start copying</button>
  {/snippet}
</Dialog>

<Dialog open={unpairing} title="Unpair {p.name}?" onclose={() => (unpairing = false)}>
  <p>Both servers forget each other. Songs already copied stay here. To pair again you'll need a new invite.</p>
  <p class="fine">To stop copying but stay paired, set "Copy music" to Nothing instead.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (unpairing = false)}>Cancel</button>
    <HoldButton label="Hold to unpair" done="Unpaired" onconfirm={unpair} />
  {/snippet}
</Dialog>

<style>
  .card { display: flex; flex-direction: column; gap: 10px; padding: 14px; border-radius: var(--amp-radius); background: var(--amp-bg); border: 1px solid var(--amp-line); }
  .top { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .dot { width: 10px; height: 10px; border-radius: 50%; background: var(--amp-text-dim); flex: none; }
  .dot.on { background: var(--amp-ok, var(--amp-accent)); box-shadow: 0 0 0 4px color-mix(in srgb, var(--amp-ok, var(--amp-accent)) 25%, transparent); }
  .who { flex: 1 1 160px; min-width: 0; display: flex; flex-direction: column; }
  .who span, .stats, .fine, .dim { font-size: 12px; color: var(--amp-text-dim); margin: 0; }
  .name { font: inherit; font-size: 16px; font-weight: 700; color: var(--amp-text); background: transparent; border: 1px solid transparent; border-radius: 4px; padding: 1px 4px; margin-left: -5px; width: 100%; }
  .name:hover, .name:focus { border-color: var(--amp-border); outline: none; }
  .progress { display: flex; flex-direction: column; gap: 6px; padding: 10px; border-radius: var(--amp-radius-sm); background: var(--amp-panel); font-size: 13px; }
  progress { width: 100%; height: 6px; accent-color: var(--amp-accent); }
  .settings { display: flex; flex-direction: column; gap: 14px; padding-top: 6px; border-top: 1px solid var(--amp-line); }
  fieldset { border: 0; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 10px; }
  legend { font-weight: 700; font-size: 14px; margin-bottom: 8px; }
  .modes { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 6px; }
  .modes button { display: flex; flex-direction: column; align-items: flex-start; gap: 2px; padding: 10px; text-align: left; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-panel); color: var(--amp-text); font: inherit; cursor: pointer; }
  .modes button.on { border-color: var(--amp-accent); background: var(--amp-selected); }
  .modes small { font-size: 11px; color: var(--amp-text-dim); }
  .lists { list-style: none; margin: 0; padding: 8px 10px; max-height: 180px; overflow: auto; border-radius: var(--amp-radius-sm); background: var(--amp-panel); display: flex; flex-direction: column; gap: 4px; font-size: 13px; }
  .lists label { display: flex; gap: 8px; align-items: center; }
  .grid { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 10px; }
  .grid label { display: flex; align-items: center; gap: 6px; flex-wrap: wrap; font-size: 13px; color: var(--amp-text-soft); }
  select, input[type=time], input[type=number] { font: inherit; font-size: 13px; padding: 5px 8px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  input[type=number] { width: 90px; }
  .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .end { justify-content: flex-end; }
  .switchrow { display: flex; align-items: center; gap: 12px; padding: 10px; border-radius: var(--amp-radius-sm); background: var(--amp-panel); }
  .switchrow div { flex: 1; display: flex; flex-direction: column; gap: 2px; font-size: 13px; }
  .switchrow span { font-size: 12px; color: var(--amp-text-dim); }
  .ghost { background: transparent; }
  .danger { color: var(--amp-danger-soft); }
  .big { font-size: 20px; font-weight: 700; margin: 0; }
  .warn { color: var(--amp-warn-soft); }
</style>
