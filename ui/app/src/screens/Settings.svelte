<script lang="ts">
  import PlaybackFolder from '../components/PlaybackFolder.svelte'
  import { onMount } from 'svelte'
  import { Dialog, HoldButton } from '@amp/kit'
  import { BUILT_IN } from '@amp/kit/skin-contract'
  import { call } from '../lib/engine'
  import PartnersPanel from '../components/partners/PartnersPanel.svelte'
  import { isAndroidApp, navMode, setNavMode, type NavMode } from '../lib/safe-area'
  const android = isAndroidApp()
  let nav: NavMode = $state(navMode())
  function pickNav(m: NavMode) { nav = m; setNavMode(m) }
  import { skin, SYSTEM, type SkinInfo } from '../lib/skin.svelte'
  import { desktopApp, setToastOn, toastOn } from '../lib/desktop-player.svelte'
  let toast = $state(toastOn())

  const looks = [{ id: SYSTEM, name: 'Follow the system', about: 'Modern black at night, Light by day.' }, ...BUILT_IN]
  let skinPicker: HTMLInputElement | undefined
  let importing = $state(false)
  import { gallery, getPackage, installSkin, type Entry } from '../lib/skinGallery'
  let picked = $state<File | null>(null)
  let browsing = $state(false)
  let packages = $state<Entry[]>([])
  let working = $state(false)

  async function openSkins(browse: boolean) {
    if (working) return
    importReport = []
    picked = null
    browsing = browse
    importing = true
    if (!browse) return
    working = true
    packages = []
    try { packages = await gallery() }
    catch (e) { importReport = [{ file: '', level: 'error', message: (e as Error).message }] }
    finally { working = false }
  }
  let importReport: { file: string, line?: number, level: string, message: string }[] = $state([])
  let removing: SkinInfo | null = $state(null)
  let outputs: string[] = $state([])
  let device = $state('default')
  let crossfade = $state(0)
  let loudOn = $state(false)
  let streamQuality = $state('speed')
  let savingQuality = $state(false)
  let qualityMessage = $state('')
  async function changeQuality(mode: string) {
    if (savingQuality) return
    const previous = streamQuality
    streamQuality = mode
    savingQuality = true
    qualityMessage = ''
    try {
      await call('player', 'set_stream_quality', { low_bandwidth: mode === 'speed' })
      qualityMessage = 'Saved for the next stream.'
    } catch {
      streamQuality = previous
      qualityMessage = 'Could not save stream quality. Try again.'
    } finally {
      savingQuality = false
    }
  }
  let lufs = $state(-14)
  let note = $state('')

  interface Jellyfin {
    host: boolean, paired: boolean, connected: boolean, url: string, amp_root: string, jellyfin_root: string
  }
  type Schedule = { enabled: boolean, analyze_new: boolean, time: string, last_day?: string | null }
  let schedule = $state<Schedule | null>(null)
  let scanMessage = $state('')
  let savingScan = $state(false)
  async function saveSchedule() {
    if (!schedule || savingScan) return
    savingScan = true
    scanMessage = ''
    try {
      schedule = await call<Schedule>('library', 'set_scan_schedule', { enabled: schedule.enabled, time: schedule.time, analyze_new: schedule.analyze_new })
      scanMessage = schedule.enabled ? 'Daily scan saved.' : 'Daily scans off.'
    } catch { scanMessage = 'The schedule could not be saved. Check the time and try again.' }
    finally { savingScan = false }
  }

  let jellyfin = $state<Jellyfin | null>(null)
  let ampRoot = $state('')
  let jellyfinRoot = $state('')
  let jellyfinUrl = $state('')
  let username = $state('')
  let password = $state('')
  let busy = $state(false)
  let message = $state('')

  async function configure(method: 'status' | 'mapping' | 'login' | 'logout', disable = false) {
    if (busy) return
    busy = true
    message = ''
    try {
      const params = method === 'mapping'
        ? { amp_root: disable ? '' : ampRoot.trim(), jellyfin_root: disable ? '' : jellyfinRoot.trim() }
        : method === 'login' ? { url: jellyfinUrl.trim(), username: username.trim(), password } : {}
      const result = await call<Jellyfin>('server', 'jellyfin_' + method, params)
      jellyfin = result
      ampRoot = result.amp_root || ''
      jellyfinRoot = result.jellyfin_root || ''
      jellyfinUrl = result.url || ''
      if (method === 'mapping') message = disable ? 'Folder mapping removed.' : 'Folder mapping saved.'
    } catch {
      if (method === 'login') message = 'Could not sign in. Check the HTTPS address and Jellyfin account.'
      if (method === 'mapping') message = 'Could not save these folders. Check both paths and try again.'
      if (method === 'logout') message = 'Could not disconnect. Try again.'
    } finally {
      password = ''
      busy = false
    }
  }

  async function safe<T>(p: Promise<T>, fallback: T): Promise<T> { try { return await p } catch { return fallback } }
  async function load() {
    outputs = await safe(call<string[]>('player', 'outputs'), [])
    const s = await safe(call<{ device_id: string, crossfade: number, on: boolean, target_lufs: number, low_bandwidth?: boolean }>('player', 'settings'), null)
    if (s) { device = s.device_id; crossfade = s.crossfade; loudOn = s.on; lufs = s.target_lufs; if (!savingQuality && !qualityMessage) streamQuality = s.low_bandwidth === false ? 'original' : 'speed' }
  }
  onMount(() => {
    void load()
    void configure('status')
    void call<Schedule>('library', 'scan_schedule').then(value => { schedule = value }).catch(() => {})
  })
  async function importSkin(entry?: Entry) {
    if (working || (!entry && !picked)) return
    working = true
    importReport = []
    try {
      const r = await installSkin(entry ? await getPackage(entry) : picked!)
      importReport = r.report; await skin.load(); await skin.choose(r.skin.id); note = `${r.skin.name} is on.`
      if (!r.report.some(l => l.level !== 'note')) importing = false
    } catch (e) {
      const err = e as Error & { details?: { report?: typeof importReport } }
      importReport = err.details?.report ?? [{ file: '', level: 'error', message: err.message }]
    } finally { working = false }
  }

  async function act(fn: () => Promise<unknown>, done = '') {
    note = ''
    try { await fn(); note = done } catch (e) { note = (e as Error).message }
  }
  const outputName = (id: string) => (id === 'default' ? 'System default' : id === 'null' ? 'Silent (testing)' : id)
</script>

<main class="screen">
  <h1 class="amp-display">Settings</h1>
  {#if note}<p class="amp-help" role="status">{note}</p>{/if}

  <section aria-labelledby="s-look" data-part="card">
    <h2 id="s-look">Look</h2>
    <div class="themes" role="radiogroup" aria-label="Skin">
      {#each looks as t}
        <button role="radio" aria-checked={skin.chosen === t.id} class:on={skin.chosen === t.id} title={t.about}
          onclick={() => act(() => skin.choose(t.id))}>
          <span class="swatch {t.id}" aria-hidden="true"></span>{t.name}
        </button>
      {/each}
      {#each skin.installed as s (s.id)}
        <button role="radio" aria-checked={skin.chosen === s.id} class:on={skin.chosen === s.id} title={s.description}
          onclick={() => act(() => skin.choose(s.id))}>
          {#if s.preview_url}<img class="swatch" src={s.preview_url} alt="" />{:else}<span class="swatch {s.kind === 'classic' ? 'classic' : 'custom'}" aria-hidden="true"></span>{/if}
          <span class="sk">{s.name}<small>{s.kind === 'classic' ? 'Winamp classic' : s.author}</small></span>
        </button>
      {/each}
    </div>
    <div class="row">
      <button class="amp-btn small" onclick={() => openSkins(false)}>Import skin (.ampskin or .wsz)…</button>
      <button class="amp-btn small" onclick={() => openSkins(true)}>Get more skins</button>
      <a class="amp-btn small ghost" href="https://github.com/gitwide-cloud/amp-verse-v2/blob/main/docs/SKIN_BUILDER.md" target="_blank" rel="noopener noreferrer">Make your own (guide) ↗</a>
      {#if skin.installed.some(s => s.id === skin.chosen)}
        <button class="amp-btn small ghost" onclick={() => (removing = skin.installed.find(s => s.id === skin.chosen) ?? null)}>Remove this skin…</button>
      {/if}
    </div>
    {#if android}
      <div class="navpick">
        <span class="navl">Phone navigation</span>
        <div class="themes" role="radiogroup" aria-label="Phone navigation">
          <button role="radio" aria-checked={nav === 'classic'} class:on={nav === 'classic'} onclick={() => pickNav('classic')}>Classic buttons</button>
          <button role="radio" aria-checked={nav === 'gestures'} class:on={nav === 'gestures'} onclick={() => pickNav('gestures')}>Swipe gestures</button>
        </div>
        <p class="amp-help">Match how you move around your phone, so the player bar sits just above the back, home and recents buttons, or the swipe bar.</p>
      </div>
    {/if}
    <p class="amp-help">Choose a skin from GitHub or browse your files. You can switch back to a built-in look at any time.</p>
  </section>

  <section aria-labelledby="s-music">
    <h2 id="s-music">Music folders</h2>
    {#if schedule}
      <label class="check"><input type="checkbox" bind:checked={schedule.enabled} disabled={savingScan} /> Scan server folders once a day</label>
      <label class="field">Server local time
        <input class="amp-field" type="time" bind:value={schedule.time} disabled={savingScan || !schedule.enabled} />
      </label>
      <label class="check"><input type="checkbox" bind:checked={schedule.analyze_new} disabled={savingScan} /> Analyse new songs and downloads in watched folders</label>
      {#if schedule.last_day}<span class="amp-help">Last scheduled scan started {schedule.last_day}</span>{/if}
      <button class="amp-btn" disabled={savingScan || !schedule.time} onclick={saveSchedule}>Save schedule</button>
      {#if scanMessage}<p class="amp-help" role="status">{scanMessage}</p>{/if}
    {/if}
    <p class="amp-help">Folders, scanning and song analysis are in <a href="#/library/folders">Library → Folders</a> and <a href="#/library/analysis">Analysis</a>.</p>
  </section>

  {#if jellyfin && (jellyfin.host || jellyfin.paired)}
    <section aria-labelledby="s-jellyfin">
      <h2 id="s-jellyfin">Jellyfin playback</h2>
      {#if jellyfin.host}
        <p class="amp-help">Map the same music folder on both servers. Enter each path as that server sees it. Use the same network path twice if both read the same NAS share.</p>
        <label class="field">AMP Verse music folder
          <input class="amp-field" bind:value={ampRoot} placeholder="\\NAS\Public\Plex\Music" disabled={busy} />
        </label>
        <label class="field">Corresponding Jellyfin folder
          <input class="amp-field" bind:value={jellyfinRoot} placeholder="/media/music" disabled={busy} />
        </label>
        <div class="row">
          <button class="amp-btn primary" disabled={busy || !ampRoot.trim() || !jellyfinRoot.trim()} onclick={() => configure('mapping')}>Save mapping</button>
          {#if jellyfin.amp_root}
            <button class="amp-btn" disabled={busy} onclick={() => configure('mapping', true)}>Remove mapping</button>
          {/if}
        </div>
      {:else if jellyfin.connected}
        <p class="amp-help">Connected to {jellyfin.url} for this session. AMP Verse can stream when Jellyfin is unavailable.</p>
        <button class="amp-btn" disabled={busy} onclick={() => configure('logout')}>Disconnect Jellyfin</button>
      {:else}
        <p class="amp-help">Sign in to your own Jellyfin server for this session. AMP Verse can stream when Jellyfin is unavailable.</p>
        <label class="field">Jellyfin HTTPS address
          <input class="amp-field" type="url" bind:value={jellyfinUrl} placeholder="https://music.example.org" disabled={busy} />
        </label>
        <label class="field">Jellyfin username
          <input class="amp-field" bind:value={username} autocomplete="username" disabled={busy} />
        </label>
        <label class="field">Jellyfin password
          <input class="amp-field" type="password" bind:value={password} autocomplete="current-password" disabled={busy} />
        </label>
        <button class="amp-btn primary" disabled={busy || !jellyfinUrl.trim() || !username.trim()} onclick={() => configure('login')}>Connect Jellyfin</button>
      {/if}
      {#if message}<p class="amp-help" role="status">{message}</p>{/if}
    </section>
  {/if}

  <PartnersPanel />

  <section aria-labelledby="s-play">
    <h2 id="s-play">Playback</h2>
    <label class="field"><span>Music streaming</span>
      <select class="amp-field" value={streamQuality} disabled={savingQuality} onchange={(e) => changeQuality(e.currentTarget.value)}>
        <option value="speed">Prefer speed (default)</option>
        <option value="original">Original quality</option>
      </select>
    </label>
    <p class="amp-help">Speed uses compressed audio when available. Original quality uses more data. This applies to the next streamed song.</p>
    {#if qualityMessage}<p role="status" class="amp-help">{qualityMessage}</p>{/if}
    <PlaybackFolder />
    <label class="field"><span>Output</span>
      <select class="amp-field" bind:value={device} onchange={() => act(() => call('player', 'set_output', { device_id: device }))}>
        {#each outputs.length ? outputs : [device] as o}<option value={o}>{outputName(o)}</option>{/each}
      </select>
    </label>
    <label class="field"><span>Crossfade <b>{crossfade ? `${crossfade} s` : 'Off (gapless)'}</b></span>
      <input type="range" min="0" max="12" step="0.5" bind:value={crossfade}
        onchange={() => act(() => call('player', 'set_crossfade', { seconds: crossfade < 0.5 ? 0 : crossfade }))} />
    </label>
    <label class="check"><input type="checkbox" bind:checked={loudOn} onchange={() => act(() => call('player', 'set_loudness', { on: loudOn, target_lufs: lufs }))} />
      Even out loudness between songs</label>
    {#if loudOn}
      <label class="field"><span>Target <b>{lufs} LUFS</b></span>
        <input type="range" min="-24" max="-9" step="1" bind:value={lufs} onchange={() => act(() => call('player', 'set_loudness', { on: true, target_lufs: lufs }))} />
      </label>
    {/if}
    {#if desktopApp()}
      <label class="check"><input type="checkbox" bind:checked={toast} onchange={() => setToastOn(toast)} />
        Show a pop-up when the song changes</label>
    {/if}
  </section>
</main>


<Dialog open={importing} title={browsing ? 'Skin library' : 'Import a skin'} onclose={() => (importing = false)}>
  {#if browsing}
    <p class="amp-help">From the AMP Verse library on GitHub</p>
    {#each packages as entry}
      <div class="skin-entry">
        <b>{entry.name}</b> · {entry.author} · v{entry.version}
        <p>{entry.description}</p>
        <button class="amp-btn small" disabled={working} onclick={() => importSkin(entry)}>Import and use {entry.name}</button>
      </div>
    {:else}
      {#if !working && !importReport.length}<p>No skins published yet.</p>{/if}
    {/each}
    {#if importReport.length}<button class="amp-btn" disabled={working} onclick={() => openSkins(true)}>Try again</button>{/if}
  {:else}
    <input type="file" hidden bind:this={skinPicker} accept={android ? undefined : '.ampskin,.wsz'} onchange={e => { picked = e.currentTarget.files?.[0] ?? null; importReport = [] }} />
    <button class="amp-btn" disabled={working} onclick={() => skinPicker?.click()}>Browse for a skin…</button>
    <p>{picked?.name ?? 'Choose an .ampskin or Winamp classic .wsz file.'}</p>
  {/if}
  {#if working}<p role="status">{browsing && !packages.length ? 'Loading skins…' : 'Checking and applying skin…'}</p>{/if}
  {#if importReport.length}
    <ul class="report">{#each importReport as l}<li class={l.level}><b>{l.level === 'error' ? 'Problem' : l.level === 'removed' ? 'Removed' : 'Note'}</b> {l.file}{l.line ? `:${l.line}` : ''} {l.message}</li>{/each}</ul>
  {/if}
  {#snippet actions()}<button class="amp-btn" onclick={() => (importing = false)}>Close</button>
    {#if !browsing}<button class="amp-btn primary" disabled={working || !picked} onclick={() => importSkin()}>Import and use</button>{/if}{/snippet}
</Dialog>
<Dialog open={!!removing} title="Remove skin" onclose={() => (removing = null)}>
  <p>Remove <b>{removing?.name}</b>? AMP Verse switches back to Modern black.</p>
  {#snippet actions()}<button class="amp-btn" onclick={() => (removing = null)}>Cancel</button>
    <HoldButton label="Hold to remove" done="Removed" onconfirm={() => act(async () => { await call('skins', 'remove', { id: removing!.id }); removing = null; await skin.load() })} />{/snippet}
</Dialog>

<style>
  .skin-entry { border-top: 1px solid var(--amp-line); padding: 12px 0; }
  .navpick { display: flex; flex-direction: column; gap: 8px; margin-top: 14px; padding-top: 14px; border-top: 1px solid var(--amp-line); }
  .navl { font-weight: 700; font-size: 14px; }
  .screen { flex: 1 1 600px; min-width: 0; max-width: 760px; padding: 20px; display: flex; flex-direction: column; gap: 16px; }
  h1 { margin: 0; font: 800 40px/1.1 var(--amp-font); }
  section { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 18px; display: flex; flex-direction: column; gap: 12px; }
  h2 { margin: 0; font-size: 13px; letter-spacing: var(--amp-label-spacing); text-transform: uppercase; color: var(--amp-text-muted); }
  .themes { display: grid; grid-template-columns: repeat(auto-fill, minmax(190px, 1fr)); gap: 8px; }
  .themes button {
    display: flex; align-items: center; gap: 10px; padding: 12px; border-radius: var(--amp-radius); border: 1px solid var(--amp-border);
    background: none; color: var(--amp-text); font: 600 14px var(--amp-font); cursor: pointer; text-align: left;
  }
  .themes button.on { border-color: var(--amp-accent); background: var(--amp-selected); }
  .themes small { margin-left: auto; font-size: 11px; color: var(--amp-text-dim); }
  .swatch { width: 22px; height: 22px; border-radius: 6px; flex: none; border: 1px solid var(--amp-border); }
  /* Swatches preview each skin's own colours, so they're fixed on purpose. */
  .swatch.system { background: linear-gradient(135deg, #0b0e13 50%, #f4f5f7 50%); }
  .swatch.modern-black { background: linear-gradient(135deg, #0b0c10 60%, #ff8a1f 60%); }
  .swatch.light { background: linear-gradient(135deg, #f4f5f7 60%, #0784a3 60%); }
  .swatch.classic { background: linear-gradient(#3a3a52, #1b1b25); box-shadow: inset 0 -6px 0 #000, inset 0 -7px 0 #00e000; }
  .swatch.material-dark { background: linear-gradient(135deg, #141218 60%, #d0bcff 60%); }
  .swatch.material-light { background: linear-gradient(135deg, #fef7ff 60%, #6750a4 60%); }
  .swatch.custom { background: conic-gradient(var(--amp-accent), var(--amp-accent-violet), var(--amp-gold), var(--amp-accent)); }
  img.swatch { object-fit: cover; }
  .sk { display: flex; flex-direction: column; min-width: 0; }
  .sk small { margin: 0; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; margin-top: 10px; }
  .report { list-style: none; margin: 0; padding: 8px 10px; max-height: 220px; overflow: auto; background: var(--amp-field); border-radius: var(--amp-radius); font-size: 12px; }
  .report li { padding: 3px 0; border: 0; display: block; }
  .report .error b { color: var(--amp-danger); }
  .report .removed b { color: var(--amp-warn); }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; gap: 12px; padding: 8px 0; border-top: 1px solid var(--amp-line); }
  .path { flex: 1; min-width: 0; font-family: ui-monospace, Menlo, monospace; font-size: 13px; overflow-wrap: anywhere; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .field { display: flex; flex-direction: column; gap: 6px; font-size: 14px; }
  .field b { color: var(--amp-accent); font-weight: 700; }
  .check { display: flex; align-items: center; gap: 10px; font-size: 14px; }
  input[type=range] { accent-color: var(--amp-accent); }
  .amp-help a { color: var(--amp-accent); }
</style>
