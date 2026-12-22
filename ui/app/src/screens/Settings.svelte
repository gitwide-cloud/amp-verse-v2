<script lang="ts">
  import { onMount } from 'svelte'
  import { HoldButton } from '@amp/kit'
  import { call, listen } from '../lib/engine'
  import AddFolderDialog from '../components/AddFolderDialog.svelte'

  const themes = [
    { name: 'system', label: 'Follow the system', ready: true },
    { name: 'modern-black', label: 'Modern black', ready: true },
    { name: 'light', label: 'Light', ready: false },
    { name: 'classic', label: 'Classic', ready: false },
    { name: 'material-dark', label: 'Material dark', ready: false },
    { name: 'material-light', label: 'Material light', ready: false },
  ]
  let theme = $state('system')
  let folders: string[] = $state([])
  let adding = $state(false)
  let outputs: string[] = $state([])
  let device = $state('default')
  let crossfade = $state(0)
  let loudOn = $state(false)
  let lufs = $state(-14)
  let note = $state('')
  let scanning = $state(false)

  async function safe<T>(p: Promise<T>, fallback: T): Promise<T> { try { return await p } catch { return fallback } }
  async function load() {
    theme = (await safe(call<{ name: string }>('ui', 'theme'), { name: 'system' })).name
    folders = await safe(call<string[]>('library', 'folders'), [])
    outputs = await safe(call<string[]>('player', 'outputs'), [])
    const s = await safe(call<{ device_id: string, crossfade: number, on: boolean, target_lufs: number }>('player', 'settings'), null)
    if (s) { device = s.device_id; crossfade = s.crossfade; loudOn = s.on; lufs = s.target_lufs }
  }
  onMount(() => { void load(); return listen(['ui.theme'], a => (theme = (a.data as { name: string }).name)) })

  async function act(fn: () => Promise<unknown>, done = '') {
    note = ''
    try { await fn(); note = done } catch (e) { note = (e as Error).message }
  }
  const outputName = (id: string) => (id === 'default' ? 'System default' : id === 'null' ? 'Silent (testing)' : id)
</script>

<main class="screen">
  <h1 class="amp-display">Settings</h1>
  {#if note}<p class="amp-help" role="status">{note}</p>{/if}

  <section aria-labelledby="s-look">
    <h2 id="s-look">Look</h2>
    <div class="themes" role="radiogroup" aria-label="Theme">
      {#each themes as t}
        <button role="radio" aria-checked={theme === t.name} class:on={theme === t.name}
          onclick={() => act(() => call('ui', 'set_theme', { name: t.name }), t.ready ? '' : `${t.label} is saved. Its colours arrive in the next design update.`)}>
          <span class="swatch {t.name}" aria-hidden="true"></span>{t.label}{#if !t.ready}<small>soon</small>{/if}
        </button>
      {/each}
    </div>
  </section>

  <section aria-labelledby="s-music">
    <h2 id="s-music">Music folders</h2>
    {#if !folders.length}<p class="amp-help">No folders yet. Add the folder where your music lives.</p>{/if}
    <ul>
      {#each folders as f (f)}
        <li><span class="path">{f}</span>
          <HoldButton label="Hold to remove" done="Removed" onconfirm={() => act(async () => { await call('library', 'remove_folder', { path: f }); folders = folders.filter(x => x !== f) }, 'Folder removed. Your files are untouched.')} />
        </li>
      {/each}
    </ul>
    <div class="row">
      <button class="amp-btn primary" onclick={() => (adding = true)}>+ Add folder</button>
      <button class="amp-btn" disabled={scanning || !folders.length} onclick={() => { scanning = true; act(() => call('library', 'rescan'), 'Scan finished.').finally(() => (scanning = false)) }}>{scanning ? 'Scanning…' : 'Scan all now'}</button>
    </div>
  </section>

  <section aria-labelledby="s-play">
    <h2 id="s-play">Playback</h2>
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
  </section>
</main>

<AddFolderDialog open={adding} onclose={() => (adding = false)} onadded={() => void load()} />

<style>
  .screen { flex: 1 1 600px; min-width: 0; max-width: 760px; padding: 20px; display: flex; flex-direction: column; gap: 16px; }
  h1 { margin: 0; font-size: 28px; }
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
  .swatch.system { background: linear-gradient(135deg, #0b0e13 50%, #f4f5f7 50%); }
  .swatch.modern-black { background: #0b0e13; }
  .swatch.light { background: #f4f5f7; }
  .swatch.classic { background: linear-gradient(#b8bcc2, #7d828a); }
  .swatch.material-dark { background: #1d1b20; }
  .swatch.material-light { background: #fef7ff; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { display: flex; align-items: center; gap: 12px; padding: 8px 0; border-top: 1px solid var(--amp-line); }
  .path { flex: 1; min-width: 0; font-family: ui-monospace, Menlo, monospace; font-size: 13px; overflow-wrap: anywhere; }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .field { display: flex; flex-direction: column; gap: 6px; font-size: 14px; }
  .field b { color: var(--amp-accent); font-weight: 700; }
  .check { display: flex; align-items: center; gap: 10px; font-size: 14px; }
  input[type=range] { accent-color: var(--amp-accent); }
</style>
