<script lang="ts">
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
  let importing = $state(false)
  let importPath = $state('')
  let importReport: { file: string, line?: number, level: string, message: string }[] = $state([])
  let removing: SkinInfo | null = $state(null)
  let outputs: string[] = $state([])
  let device = $state('default')
  let crossfade = $state(0)
  let loudOn = $state(false)
  let lufs = $state(-14)
  let note = $state('')

  async function safe<T>(p: Promise<T>, fallback: T): Promise<T> { try { return await p } catch { return fallback } }
  async function load() {
    outputs = await safe(call<string[]>('player', 'outputs'), [])
    const s = await safe(call<{ device_id: string, crossfade: number, on: boolean, target_lufs: number }>('player', 'settings'), null)
    if (s) { device = s.device_id; crossfade = s.crossfade; loudOn = s.on; lufs = s.target_lufs }
  }
  onMount(() => { void load() })
  async function importSkin() {
    importReport = []
    try {
      const r = await call<{ skin: SkinInfo, report: typeof importReport }>('skins', 'import', { path: importPath.trim() })
      importReport = r.report; await skin.load(); await skin.choose(r.skin.id); note = `${r.skin.name} is on.`
      if (!r.report.some(l => l.level !== 'note')) importing = false
    } catch (e) {
      const err = e as Error & { details?: { report?: typeof importReport } }
      importReport = err.details?.report ?? [{ file: '', level: 'error', message: err.message }]
    }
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
      <button class="amp-btn small" disabled={!skin.engine} onclick={() => { importPath = ''; importReport = []; importing = true }}>Import skin (.ampskin or .wsz)…</button>
      <a class="amp-btn small" href="#/addons">Get more skins</a>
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
    <p class="amp-help">{skin.engine ? 'Skins only change how AMP Verse looks. They can\'t run code, so any skin is safe to try. Winamp 2 classic skins (.wsz) work too.' : 'Importing skins arrives with the next update. The built-in looks work now.'}</p>
  </section>

  <section aria-labelledby="s-music">
    <h2 id="s-music">Music folders</h2>
    <p class="amp-help">Folders, scanning and song analysis are in <a href="#/library/folders">Library → Folders</a> and <a href="#/library/analysis">Analysis</a>.</p>
  </section>

  <PartnersPanel />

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
    {#if desktopApp()}
      <label class="check"><input type="checkbox" bind:checked={toast} onchange={() => setToastOn(toast)} />
        Show a pop-up when the song changes</label>
    {/if}
  </section>
</main>


<Dialog open={importing} title="Import a skin" onclose={() => (importing = false)}>
  <label class="amp-help" for="skin-path">Path to an .ampskin or a Winamp classic .wsz file</label>
  <input id="skin-path" class="amp-field" placeholder="C:\\Users\\you\\Downloads\\cool-skin.wsz" bind:value={importPath} onkeydown={e => e.key === 'Enter' && importSkin()} />
  {#if importReport.length}
    <ul class="report">{#each importReport as l}<li class={l.level}><b>{l.level === 'error' ? 'Problem' : l.level === 'removed' ? 'Removed' : 'Note'}</b> {l.file}{l.line ? `:${l.line}` : ''} {l.message}</li>{/each}</ul>
  {/if}
  {#snippet actions()}<button class="amp-btn" onclick={() => (importing = false)}>Close</button>
    <button class="amp-btn primary" disabled={!importPath.trim()} onclick={importSkin}>Import and use</button>{/snippet}
</Dialog>
<Dialog open={!!removing} title="Remove skin" onclose={() => (removing = null)}>
  <p>Remove <b>{removing?.name}</b>? AMP Verse switches back to Modern black.</p>
  {#snippet actions()}<button class="amp-btn" onclick={() => (removing = null)}>Cancel</button>
    <HoldButton label="Hold to remove" done="Removed" onconfirm={() => act(async () => { await call('skins', 'remove', { id: removing!.id }); removing = null; await skin.load() })} />{/snippet}
</Dialog>

<style>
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
