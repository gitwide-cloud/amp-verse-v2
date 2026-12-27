<script lang="ts">
  import PlaybackFolder from '../components/PlaybackFolder.svelte'
  import { analyseWaiting } from '../lib/analyse'
  // First-run setup (issue 181), required before the app opens: your music, where the library
  // lives, and the password for controlling this computer or server from other devices (and the
  // server's admin password). The installer can do these steps (Codex, same issue); this screen
  // catches installs that didn't, such as updates, headless servers and Linux. Runs on the desktop
  // app and on the server's own page, never on a phone or another device on the network.
  import { onMount } from 'svelte'
  import { inApp } from '@amp/api'
  import { call, EngineError } from '../lib/engine'
  import { installed } from '../lib/modules.svelte'
  import AddFolderDialog from './AddFolderDialog.svelte'
  import { scans } from '../lib/scans.svelte'

  const KEY = 'amp.setup.done'
  const android = inApp() && /Android/i.test(navigator.userAgent)
  const local = /^(127\.0\.0\.1|localhost|\[::1\])$/.test(location.hostname) || (inApp() && !android)

  let open = $state(false)
  let step = $state(1)
  let folders: string[] = $state([])
  let home: string | null = $state(null)
  let homeMissing = $state(false)
  let adding = $state(false)
  let picking = $state(false)
  let pw1 = $state(''), pw2 = $state('')
  let isServer = $state(false)
  let adminSet = $state(false)
  let hasRemote = $state(false)
  let busy = $state(false)
  let note = $state('')

  const notYet = (e: unknown) => e instanceof EngineError && (e.code === 'not_implemented' || e.code === 'bad_params' || e.code === 'not_found')
  const pwProblem = $derived(!pw1 ? '' : pw1.length < 6 ? 'Use at least 6 characters.' : pw2 && pw1 !== pw2 ? 'The two passwords don\'t match.' : '')

  async function loadFolders() { try { folders = await call<string[]>('library', 'folders', {}) } catch { folders = [] } }
  async function loadHome() {
    try { home = (await call<{ path: string | null }>('library', 'home', {}))?.path ?? null }
    catch (e) { if (notYet(e)) homeMissing = true }
  }

  onMount(async () => {
    // Automated test browsers start every run on a fresh profile; they skip this unless ?setup=1.
    const forced = new URLSearchParams(location.search).has('setup')
    if (!local || (navigator.webdriver && !forced)) return
    let done = false
    try { done = (await call<{ done: boolean }>('core', 'setup_status', {})).done }
    catch { try { done = localStorage.getItem(KEY) === '1' } catch { /* storage off */ } }
    if (done && !forced) return
    await installed.refresh()
    hasRemote = installed.has('remote')
    try { const st = await call<{ host: boolean, admin_set?: boolean }>('server', 'remote_status'); isServer = st.host; adminSet = !!st.admin_set } catch { isServer = false }
    let controlOn = false
    if (hasRemote) { try { controlOn = (await call<{ on: boolean }>('remote', 'control_status')).on } catch { /* older */ } }
    await Promise.all([loadFolders(), loadHome()])
    // An install that already has music and its passwords needs nothing more.
    const needPassword = (isServer && !adminSet) || (hasRemote && !controlOn && !folders.length)
    if (folders.length && !needPassword && !forced) { finish(); return }
    step = folders.length ? (homeMissing || home ? 3 : 2) : 1
    open = true
  })

  function finish() {
    try { localStorage.setItem(KEY, '1') } catch { /* storage off */ }
    call('core', 'set_setup_done', {}).catch(() => { /* older core: remembered on this device */ })
    open = false
  }
  async function usePassword() {
    if (pwProblem || pw1 !== pw2 || pw1.length < 6) return
    busy = true; note = ''
    try {
      if (hasRemote) await call('remote', 'enable_control', { password: pw1 })
      if (isServer && !adminSet) await call('server', 'admin_claim', { password: pw1 })
      pw1 = pw2 = ''; step = 4
    } catch (e) {
      note = /12/.test((e as Error).message) ? 'This version still asks for 12 or more characters. Use a longer one for now; 6 works after the next update.' : (e as Error).message
    } finally { busy = false }
  }
  function keepPrivate() { pw1 = pw2 = ''; step = 4 }
  async function analyseNow() {
    try { await analyseWaiting() } catch { /* Library › Analysis can start it later */ }
    finish()
  }
  const steps = ['Your music', 'Library home', 'Control & admin', 'Done']
</script>

{#if open}
  <div class="fr" role="dialog" aria-modal="true" aria-labelledby="fr-title">
    <div class="card">
      <div class="top">
        <img src="/icon-192.png" alt="" width="44" height="44" />
        <div><div class="amp-label">Set up AMP Verse</div><h1 id="fr-title" class="amp-display">{steps[step - 1]}</h1></div>
      </div>
      <ol class="dots" aria-label="Steps">
        {#each steps as s, i}<li class:on={i + 1 === step} class:done={i + 1 < step}>{i + 1 < step ? '✓' : i + 1}<span>{s}</span></li>{/each}
      </ol>

      {#if step === 1}
        <p>Point AMP Verse at the folders where your music already is. It lists what's there; nothing is moved, renamed or analysed.</p>
        {#if folders.length}<ul class="list">{#each folders as f (f)}<li>✓ {f}</li>{/each}</ul>{/if}
        <div class="acts">
          <button class="amp-btn" onclick={() => (adding = true)}>{folders.length ? '+ Add another folder' : '+ Add a music folder'}</button>
          <span class="grow"></span>
          <button class="amp-btn primary" disabled={!folders.length} onclick={() => (step = homeMissing || home ? 3 : 2)}>Next</button>
        </div>
      {:else if step === 2}
        <p>Pick the folder where AMP Verse keeps its own library files (analysis, playlists, covers). The music stays where it is.</p>
        <div class="acts">
          {#if folders[0]}<button class="amp-btn" disabled={busy} onclick={async () => { try { await call('library', 'set_home', { path: folders[0] }); home = folders[0]; step = 3 } catch (e) { note = (e as Error).message } }}>Use {folders[0]}</button>{/if}
          <button class="amp-btn" onclick={() => (picking = true)}>Choose another…</button>
        </div>
        <div class="acts"><button class="amp-btn ghost" onclick={() => (step = 1)}>Back</button></div>
      {:else if step === 3}
        <p>{isServer
          ? 'This password lets you manage this server from your phone or another computer, and lets them control the music. The server has no screen of its own, so it\'s needed now.'
          : 'This password lets your phone or another computer on your Wi-Fi control the music here.'}</p>
        <label class="amp-help" for="fr-pw1">Password (6 or more characters)</label>
        <input id="fr-pw1" class="amp-field" type="password" autocomplete="new-password" bind:value={pw1} />
        <label class="amp-help" for="fr-pw2">Type it again</label>
        <input id="fr-pw2" class="amp-field" type="password" autocomplete="new-password" bind:value={pw2} onkeydown={e => e.key === 'Enter' && usePassword()} />
        {#if pwProblem}<p class="amp-error">{pwProblem}</p>{/if}
        <div class="acts">
          <button class="amp-btn ghost" onclick={() => (step = homeMissing ? 1 : 2)}>Back</button>
          <span class="grow"></span>
          {#if !isServer}<button class="amp-btn" onclick={keepPrivate}>Keep this computer private</button>{/if}
          <button class="amp-btn primary" disabled={busy || !!pwProblem || pw1.length < 6 || pw1 !== pw2} onclick={usePassword}>{busy ? 'Saving…' : 'Save password'}</button>
        </div>
        <p class="amp-help">Keep it somewhere safe. Pairing your own phone on the same Wi-Fi doesn't need it; it's for control and admin.</p>
      {:else}
        <PlaybackFolder />
        <p>All set. Your music is being listed in the background. Analysing measures tempo, key and energy for DJ⚡Ai and stations; it runs in the background too.</p>
        <div class="acts">
          <button class="amp-btn" onclick={finish}>Later</button>
          <button class="amp-btn primary" onclick={analyseNow}>Analyse my music now</button>
        </div>
      {/if}
      {#if note}<p class="amp-error" role="status">{note}</p>{/if}
    </div>
  </div>
  <AddFolderDialog open={adding} onclose={() => (adding = false)} onadded={() => setTimeout(loadFolders, 400)} />
  <AddFolderDialog open={picking} title="Where the library lives" label="Library folder" confirm="Use this folder"
    note="AMP Verse keeps its library files here. Your music stays where it is."
    onclose={() => (picking = false)} onpick={async p => { await call('library', 'set_home', { path: p }); home = p; step = 3 }} />
{/if}

<style>
  .fr { position: fixed; inset: 0; z-index: 48; display: grid; place-items: center; padding: 16px; background: var(--amp-bg); overflow: auto; }
  .card { width: min(560px, 100%); display: flex; flex-direction: column; gap: 14px; padding: 24px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-border); box-sizing: border-box; }
  .top { display: flex; gap: 12px; align-items: center; }
  .top img { border-radius: 12px; }
  h1 { margin: 2px 0 0; font-size: 24px; }
  p { margin: 0; color: var(--amp-text-soft); line-height: 1.5; }
  .dots { list-style: none; margin: 0; padding: 0; display: flex; gap: 8px; flex-wrap: wrap; }
  .dots li { display: flex; align-items: center; gap: 6px; font-size: 13px; color: var(--amp-text-dim); }
  .dots li { font-weight: 700; }
  .dots li span { font-weight: 500; }
  .dots li.on { color: var(--amp-accent); }
  .dots li.done { color: var(--amp-ok); }
  .list { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 4px; font-size: 14px; overflow-wrap: anywhere; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .grow { flex: 1; }
</style>
