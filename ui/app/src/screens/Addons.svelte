<script lang="ts" module>
  export const managerTabs = [
    { id: 'settings', name: 'Settings' }, { id: 'engines', name: 'Engines' },
    { id: 'installed', name: 'Add-ons' }, { id: 'browse', name: 'Browse' },
    { id: 'updates', name: 'Updates' },
  ] as const
  export type ManagerTab = typeof managerTabs[number]['id']
</script>

<script lang="ts">
  // Manage add-ons, laid out like the "Add-ons" mockup: Installed (list + the chosen add-on's panel),
  // Browse (the official list as cards) and Updates (AMP Verse itself and add-on updates).
  // Every install and new permission is shown before it happens.
  import { onMount } from 'svelte'
  import { hostCommand, inApp, onConnection } from '@amp/api'
  import { AddonMark, Chip, Dialog, HoldButton, SearchField, addonLetters } from '@amp/kit'
  import type { AddonCall, AddonInfo, Catalog, Entry, InstallResult } from '@amp/api/addons'
  import Toggle from '../components/Toggle.svelte'
  import Permissions from '../components/addons/Permissions.svelte'
  import UpdateButton from '../components/addons/UpdateButton.svelte'
  import type { UpdateProgress as Transfer, AppUpdateStatus as AppStatus } from '@amp/api/updater'
  import { call, listen, EngineError } from '../lib/engine'
  import { installed, addonHref } from '../lib/modules.svelte'
  import { NOT_SANDBOXED, size, stateText, warnText } from '../lib/addons'

  import Settings from './Settings.svelte'
  let { tab = 'installed' }: { tab?: ManagerTab } = $props()
  function selectTab(id: ManagerTab) { location.hash = '#/addons/' + id }
  let list: AddonInfo[] = $state([])
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let catalog = $state<Catalog | null>(null)
  let catalogPhase: 'idle' | 'loading' | 'ready' | 'error' = $state('idle')
  let busy: Record<string, string> = $state({})
  let failures: Record<string, string> = $state({})
  let note = $state('')
  let sel: string | null = $state(null)
  // Review before something changes: install from the list, import a file, or approve an update's new permissions.
  let review: { kind: 'install' | 'import' | 'update', info: AddonInfo, turnOn: boolean } | null = $state(null)
  let deleteData = $state(false)
  let importing = $state(false)
  let path = $state('')
  let inspecting = $state(false)
  const android = inApp() && /Android/i.test(navigator.userAgent)
  let selected = $state<File | undefined>()
  let uploadPct = $state(0)
  let showLog = $state(false)
  let calls: AddonCall[] = $state([])
  let query = $state('')
  let kind = $state('All')

  const GUIDE = 'https://github.com/gitwide-cloud/amp-verse-v2/blob/main/ADDON_BUILDER.md'
  // An installed add-on's info also has a `needs` list, so only a reply without an id means "install these first".
  const missing = (r: InstallResult): string[] | null => ('id' in r || !('needs' in r)) ? null : r.needs
  const title = (s: string) => s && s[0] === s[0].toLowerCase() ? s[0].toUpperCase() + s.slice(1) : s

  let loadId = 0
  async function load() {
    const id = ++loadId
    try {
      const rows = await call<AddonInfo[]>('addons', 'list')
      if (id === loadId) { list = rows; phase = 'ready' }
      return rows
    } catch {
      if (id === loadId) phase = 'error'
    }
  }
  async function loadCatalog() {
    catalogPhase = 'loading'
    try { catalog = await call<Catalog>('addons', 'catalog'); catalogPhase = 'ready' } catch { catalogPhase = 'error' }
  }
  onMount(() => {
    load()
    const stop = listen(['addons.changed', 'addons.unavailable'], a => {
      load()
      if (a.topic === 'addons.unavailable') {
        const id = (a.data as { id?: string })?.id
        say(`${list.find(x => x.id === id)?.name ?? 'An add-on'} stopped working. Open it to see what happened, or try again.`)
      }
    })
    const stopProgress = listen(['updater.progress', 'addons.progress'], event => {
      const progress = event.data as Transfer & { tag?: string, id?: string }
      if (event.engine === 'updater' && app.status?.available && progress.tag === app.status.available.tag) {
        app.status.progress = progress
      }
      if (event.engine === 'addons' && progress.id && busy[progress.id]) {
        addonProgress[progress.id] = progress
      }
    })
    const reconnect = onConnection(up => {
      if (up && tab === 'updates' && app.phase !== 'loading') { load(); loadApp() }
    })
    return () => { stop(); stopProgress(); reconnect() }
  })
  $effect(() => { if (tab === 'browse' && catalogPhase === 'idle') loadCatalog() })
  $effect(() => { if (tab === 'updates' && app.phase === 'idle') loadApp() })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(text: string) { note = text; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }
  async function run(id: string, what: string, job: () => Promise<unknown>) {
    if (busy[id]) return false
    busy[id] = what
    delete failures[id]
    try { await job(); return true } catch (e) {
      const message = (e as Error)?.message || (typeof e === 'string' && e) || "That didn't work."
      failures[id] = message
      say(message)
      return false
    }
    finally { delete busy[id]; delete addonProgress[id]; load(); installed.refresh() }
  }

  const listedIds = $derived(new Set(list.map(a => a.id)))
  // Lite's server client is present even when desktop hosting isn't installed.
  const builtIn = (id: string) => id !== 'server' && installed.engines.has(id) && !listedIds.has(id)
  // Add-ons that came with this build (Podcasts, Lab, Downloader on Full): shown, not removable here.
  const bundled = $derived(installed.list.filter(m => m.kind === 'addon' && !listedIds.has(m.id)))
  const count = $derived(list.length + bundled.length)
  const updates = $derived(list.filter(a => a.state === 'update_ready'))
  // Each add-on's icon letters: first letter, or its first two if another add-on has the first.
  const letters = $derived(addonLetters(
    [...list, ...bundled, ...(catalog?.addons ?? [])].filter((a, i, all) => all.findIndex(b => b.id === a.id) === i),
    Object.fromEntries(list.map(a => [a.id, (a as AddonInfo & { icon_letter?: string }).icon_letter])),
  ))
  const letter = (id: string, name: string) => letters.get(id) ?? name.charAt(0).toUpperCase()

  // The chosen add-on: the one tapped, else the first.
  const chosen = $derived(list.find(a => a.id === sel) ?? (bundled.some(m => m.id === sel) ? null : list[0] ?? null))
  const chosenBundled = $derived(chosen ? null : bundled.find(m => m.id === sel) ?? bundled[0] ?? null)
  // What the add-on itself prints (issue 187): shown here instead of a console window on Windows.
  let output: { t: number, text: string }[] = $state([])
  let outputMissing = $state(false)
  $effect(() => {
    const a = chosen; calls = []; output = []; outputMissing = false
    if (a && showLog) {
      call<AddonCall[]>('addons', 'log', { id: a.id }).then(c => (calls = c.slice(-30).reverse())).catch(() => {})
      call<{ lines: { t: number, text: string }[] }>('addons', 'output', { id: a.id, lines: 200 }).then(o => (output = o.lines)).catch(() => (outputMissing = true))
    }
  })
  onMount(() => listen(['addons.output'], ev => {
    const d = ev.data as { id: string, line: { t: number, text: string } }
    if (showLog && d.id === chosen?.id) output = [...output.slice(-199), d.line]
  }))

  type Tag = { text: string, kind: 'official' | 'community' | 'builtin' | 'update' }
  const tagOf = (a: AddonInfo): Tag => a.state === 'update_ready' ? { text: 'Update', kind: 'update' }
    : a.official ? { text: 'Official', kind: 'official' } : { text: 'Community', kind: 'community' }
  const byLine = (a: AddonInfo) => a.official ? 'AMP Verse' : `by ${a.publisher?.name || 'an unknown publisher'}`

  function toggle(a: AddonInfo, on: boolean) {
    run(a.id, on ? 'Turning on…' : 'Turning off…', () => call('addons', on ? 'enable' : 'disable', { id: a.id }))
  }
  function retry(a: AddonInfo) { run(a.id, 'Trying again…', () => call('addons', 'retry', { id: a.id })) }
  let grantBusy: string | null = $state(null)
  // Bookshelf's transcript sharing needs an explicit yes (the engine asks for confirm_transcript_sharing),
  // and only on this device, not from the server's web page or a phone.
  let confirmShare: AddonInfo | null = $state(null)
  async function grant(a: AddonInfo, permission: string, on: boolean, confirmed = false) {
    grantBusy = permission
    try {
      const r = await call<{ granted?: boolean, confirmation_required?: boolean } | null>('addons', 'grant',
        { id: a.id, permission, on, ...(confirmed ? { confirm_transcript_sharing: true } : {}) })
      if (on && r?.confirmation_required && !confirmed) {
        confirmShare = a
      } else {
        const rows = await load()
        const saved = rows?.find(item => item.id === a.id)?.permissions.find(p => p.name === permission)
        if (!saved) say('Could not verify this permission. Reopen Add-ons to check it.')
        else if (saved.granted !== on) say('The permission did not change. Please try again.')
        else if (confirmed) say('Bookshelf will send episode transcripts to Podcasts.')
      }
    } catch (e) {
      say(e instanceof EngineError && e.code === 'denied' && permission === 'podcasts.transcript'
        ? 'Turn this on in AMP Verse on the computer Bookshelf runs on. It can\'t be changed from another device.'
        : (e as Error).message)
    }
    grantBusy = null
  }

  async function startUpdate(a: AddonInfo) {
    await run(a.id, 'Updating…', async () => {
      const r = await call<InstallResult>('addons', 'update', { id: a.id })
      if ('approval_required' in r) review = { kind: 'update', info: r.approval_required, turnOn: a.enabled }
      else if (missing(r)) say(`${a.name} now needs ${missing(r)!.join(', ')}. Install that first.`)
      else say(`${a.name} is updated to ${(r as AddonInfo).version}.`)
    })
  }
  async function startInstall(e: Entry) {
    await run(e.id, 'Checking…', async () => {
      const info = await call<AddonInfo>('addons', 'inspect', { id: e.id })
      review = { kind: 'install', info, turnOn: e.id !== 'server' }
    })
  }
  async function pickApk() {
    inspecting = true
    try {
      if (await hostCommand<boolean>('pick_addon', {})) {
        importing = false
        await load()
        installed.refresh()
        say('Installed. You can manage the add-on here.')
      }
    } catch (e) {
      say(typeof e === 'string' ? e : 'Choose a newer add-on APK signed by AMP Verse.')
    } finally { inspecting = false }
  }
  async function stage(file: File): Promise<string> {
    if (!file.name.toLowerCase().endsWith('.ampaddon') || !file.size || file.size > 512 * 1024 * 1024)
      throw new Error('Choose a non-empty .ampaddon package up to 512 MiB.')
    const chunk = 256 * 1024
    let upload: string | null = null
    for (let offset = 0; offset < file.size; offset += chunk) {
      const bytes = new Uint8Array(await file.slice(offset, offset + chunk).arrayBuffer())
      let binary = ''
      for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
      const part: { upload: string, path?: string } = await call('addons', 'upload_package',
        { upload, size: file.size, offset, data: btoa(binary) })
      upload = part.upload
      uploadPct = Math.round(100 * (offset + bytes.length) / file.size)
      if (offset + bytes.length === file.size && part.path) return part.path
    }
    throw new Error('The upload stopped. Choose the package again.')
  }
  async function inspectFile() {
    if (inspecting || (!selected && !path.trim())) return
    inspecting = true
    try {
      if (selected) path = await stage(selected)
      review = { kind: 'import', info: await call<AddonInfo>('addons', 'inspect', { path: path.trim() }), turnOn: false }
      importing = false
    } catch (e) { say((e as Error).message || 'That file isn\'t an AMP Verse add-on package.') }
    finally { inspecting = false; uploadPct = 0 }
  }
  async function confirm() {
    if (!review) return
    const { kind: k, info, turnOn } = review
    review = null
    await run(info.id, k === 'update' ? 'Updating…' : 'Installing…', async () => {
      if (k === 'update') {
        const added = info.permissions.filter(p => p.new).map(p => p.name)
        await call('addons', 'update', { id: info.id, approve: { version: info.version, permissions: added } })
        say(`${info.name} is updated to ${info.version}.`)
        return
      }
      const r = k === 'install'
        ? await call<InstallResult>('addons', 'install', { id: info.id })
        : await call<AddonInfo>('addons', 'import', { path: path.trim() })
      const needs = missing(r)
      if (needs?.length) throw new Error(`${info.name} needs ${needs.join(', ')}. Install that first.`)
      if (turnOn) {
        for (const p of info.permissions) await call('addons', 'grant', { id: info.id, permission: p.name, on: true })
        await call('addons', 'enable', { id: info.id })
      }
      if (k === 'import') path = ''
      say(`${info.name} is installed${turnOn ? ' and on' : '. Turn it on when you\'re ready'}.`)
      // Stay where you are (Pedro): the card's Installed button or the Installed tab opens it.
      sel = info.id
    })
  }
  async function remove(a: AddonInfo) {
    const keep = !deleteData
    await run(a.id, 'Removing…', () => call('addons', 'remove', { id: a.id, keep_data: keep }))
    say(`${a.name} is removed${keep ? '. Its settings are kept in case you install it again' : ' with its data'}.`)
    sel = null; deleteData = false
  }

  // Browse: the official list, searched and filtered by what each adds.
  const kinds: string[] = $derived(['All', ...new Set<string>((catalog?.addons ?? []).flatMap(e => e.provides.map(title)))].slice(0, 6))
  const shop = $derived((catalog?.addons ?? []).filter(e =>
    (kind === 'All' || e.provides.map(title).includes(kind))
    && (!query.trim() || `${e.name} ${e.provides.join(' ')}`.toLowerCase().includes(query.trim().toLowerCase()))))
  const catalogNote = (w: string | null, cached: boolean) =>
    w && /signing key/i.test(w) ? 'The official add-on list isn\'t available in this build yet. You can still import one from a file.'
      : w ?? (cached ? 'Showing the list saved last time; the add-on index couldn\'t be reached.' : '')
  const ASKS: Record<string, string> = { library: 'library', network: 'network', internet: 'internet', playback: 'playback', files: 'files', microphone: 'mic', lan: 'network' }
  const asks = (e: Entry) => e.permissions.length ? `Asks: ${e.permissions.map(p => ASKS[p.split(/[._:]/)[0]] ?? p.replace(/[._]/g, ' ')).join(', ')}` : 'Asks for nothing special'

  // Updates: AMP Verse itself (the desktop and phone apps' updater) and add-on updates.
  let addonProgress = $state<Record<string, Transfer>>({})
  let app: { phase: 'idle' | 'loading' | 'ready' | 'none' | 'error', status: AppStatus | null, checking: boolean, checked: number | null } =
    $state({ phase: 'idle', status: null, checking: false, checked: null })
  const installing = $derived(!!app.status?.progress && !['failed', 'handoff'].includes(app.status.progress.stage))
  // Recover a missed final announcement when a WebView resumes.
  $effect(() => {
    if (tab !== 'updates' || !installing) return
    const timer = setInterval(async () => {
      const status = await call<AppStatus>('addons', 'app_status').catch(() => null)
      if (status && installing && status.available?.tag === app.status?.available?.tag) app.status = status
    }, 2500)
    return () => clearInterval(timer)
  })
  async function loadApp() {
    app.phase = 'loading'
    try { app.status = await call<AppStatus>('addons', 'app_status'); app.phase = 'ready' }
    catch (e) { app.phase = e instanceof EngineError && ['not_installed', 'not_found', 'not_implemented', 'denied'].includes(e.code) ? 'none' : 'error' }
  }
  async function checkApp() {
    app.checking = true
    try { await call('addons', 'app_check'); app.checked = Date.now(); await loadApp() } catch (e) { say((e as Error).message) }
    app.checking = false
  }
  async function setChannel(channel: 'stable' | 'alpha') {
    try { await call('addons', 'app_set_channel', { channel }); await loadApp() } catch (e) { say((e as Error).message) }
  }
  async function installApp(tag: string) {
    if (installing || !app.status) return
    app.status.progress = { stage: 'download', received: 0 }
    try {
      const result = await call<{ started: boolean } | null>('addons', 'app_install', { tag, background: true })
      if (!result?.started) app.status.progress = { stage: 'handoff' }
    } catch (e) {
      if (e instanceof EngineError && e.code === 'busy') await loadApp()
      else app.status.progress = { stage: 'failed', error: (e as Error).message || 'Check your connection and retry.' }
    }
  }
  const mb = (n: number) => n ? `${(n / 1024 / 1024).toFixed(1)} MB` : ''
</script>

<div class="addons">
  <header class="head">
    <div class="titles">
      <h1>Manager</h1>
      <p class="sub">{installed.edition === 'server' ? 'Server settings and services' : 'Settings and services on this device'}</p>
    </div>
    {#if tab === 'installed' || tab === 'browse'}
    <div class="head-acts">
      <button class="amp-btn" onclick={() => { path = ''; selected = undefined; note = ''; importing = true }}>Import add-on ({android ? '.apk' : '.ampaddon'})…</button>
      <a class="amp-btn" href={GUIDE} target="_blank" rel="noreferrer noopener">Build your own (guide)</a>
    </div>
    {/if}
  </header>

  <div class="tabs" role="tablist" aria-label="Manager">
    {#each managerTabs as item}
      {@const badge = item.id === 'installed' ? count : item.id === 'updates' ? updates.length : 0}
      <button role="tab" aria-selected={tab === item.id} class:on={tab === item.id} onclick={() => selectTab(item.id)}>{item.name}{badge ? ` · ${badge}` : ''}</button>
    {/each}
  </div>

  {#if note && !importing}<p class="note" role="status">{note}</p>{/if}

  {#if tab === 'settings'}
    <Settings />
  {:else if tab === 'engines'}
    <section class="panel">
      <h2>Engines</h2>
      <button class="amp-btn small" onclick={() => installed.refresh()}>Refresh</button>
      {#each installed.list as entry (entry.id)}
        <div class="row">
          <div class="txt"><b>{entry.name}</b><span class="desc">{entry.engines.join(', ')}</span></div>
          <span class="tag">{entry.state}</span>
          {#if list.some(a => a.id === entry.id)}
            <button class="amp-btn small" onclick={() => { sel = entry.id; selectTab('installed') }}>Manage</button>
          {/if}
        </div>
      {/each}
    </section>
  {:else if tab === 'installed'}
    {#if phase === 'loading'}<p class="dim">Loading add-ons…</p>
    {:else if phase === 'error'}<p class="dim">Couldn't reach the add-on manager. <button class="link" onclick={load}>Try again</button></p>
    {:else if !count}
      <div class="panel empty">
        <b>No add-ons yet</b>
        <span>Add Cast, Remote, Lab, Downloader, skins and more.</span>
        <button class="amp-btn primary" onclick={() => selectTab('browse')}>Browse add-ons</button>
      </div>
      <p class="fine">{NOT_SANDBOXED}</p>
    {:else}
      <div class="split">
        <section class="mine" aria-label="Installed add-ons">
          <ul class="rows">
            {#each list as a (a.id)}
              {@const t = tagOf(a)}
              <li class="row" class:cur={chosen?.id === a.id} data-addon={a.id}>
                <button class="pick" onclick={() => { sel = a.id; showLog = false }} aria-label="{a.name}: show details">
                  <AddonMark letter={letter(a.id, a.name)} size={44} />
                  <span class="txt">
                    <b>{a.name}</b>
                    <span class="desc">{busy[a.id] ?? (a.state === 'unavailable' ? 'Couldn\'t start. Open it to try again.' : `${a.enabled ? '' : 'Off · '}${a.description}`)}</span>
                  </span>
                </button>
                <span class="tag {t.kind}">{t.text}</span>
                <Toggle on={a.enabled} label="{a.name} on" disabled={!!busy[a.id]} onchange={on => toggle(a, on)} />
              </li>
            {/each}
            {#each bundled as m (m.id)}
              <li class="row" class:cur={!chosen && chosenBundled?.id === m.id} data-addon={m.id}>
                <button class="pick" onclick={() => (sel = m.id)} aria-label="{title(m.name)}: show details">
                  <AddonMark letter={letter(m.id, m.name)} size={44} />
                  <span class="txt"><b>{title(m.name)}</b><span class="desc">Comes with AMP Verse {installed.edition ?? ''}</span></span>
                </button>
                <span class="tag builtin">Built in</span>
              </li>
            {/each}
          </ul>
          <p class="fine">Turning one off stops it right away. Its settings stay until you remove it.</p>
          <p class="fine">{NOT_SANDBOXED}</p>
        </section>

        {#if chosen}
          {@const a = chosen}
          {@const t = tagOf(a)}
          {@const st = stateText(a)}
          <section class="panel detail" aria-label="{a.name} details">
            <div class="dhead">
              <AddonMark letter={letter(a.id, a.name)} size={64} />
              <div class="titles">
                <h2>{a.name}</h2>
                <span class="meta">{byLine(a)} · version {a.version}{a.size_bytes ? ` · ${size(a.size_bytes)}` : ''}{a.state === 'running' || a.state === 'update_ready' ? '' : ` · ${st.text}`}</span>
              </div>
              <span class="tag {a.official ? 'official' : 'community'}">{a.official ? 'Official' : 'Community'}</span>
            </div>
            {#if a.description}<p class="about">{a.description}</p>{/if}
            {#if !a.official}<p class="warn">{warnText(a)}</p>{/if}
            {#each a.warnings as w}<p class="warn">{w}</p>{/each}
            {#if a.state === 'update_ready'}
              <div class="banner">
                <div><b>Update ready</b><span>You'll see anything new it asks for before it installs.</span></div>
                <button class="amp-btn primary" disabled={!!busy[a.id]} onclick={() => startUpdate(a)}>Update</button>
              </div>
            {/if}
            {#if a.state === 'unavailable'}
              <div class="banner bad">
                <div><b>It couldn't start</b><span>Try again, or turn it off.</span></div>
                <button class="amp-btn" disabled={!!busy[a.id]} onclick={() => retry(a)}>Try again</button>
              </div>
            {/if}

            <h3 class="amp-label">What it can do</h3>
            <Permissions permissions={a.permissions} ongrant={(p, on) => grant(a, p, on)} busy={grantBusy} />
            {#if a.id === 'lab' && installed.edition === 'server' && installed.has('lab')}
              <div class="dhead">
                <div class="titles">
                  <b>Show Lab editor on server</b>
                  <span class="meta">Lab can still process audio in the background when the editor is hidden.</span>
                </div>
                <Toggle label="Show Lab editor on server" on={installed.serverEditor} disabled={!!busy[a.id]} onchange={on => installed.setEditor(on)} />
              </div>
              {#if installed.editorError}<p role="alert">{installed.editorError}</p>{/if}
            {/if}
            {#if Object.keys(a.uses).length || a.needs.length}
              <p class="fine">Works with {[...Object.keys(a.uses), ...a.needs.map(n => `${n} (install it first)`)].join(', ')}.</p>
            {/if}

            {#if showLog}
              <h3 class="amp-label">Activity log</h3>
              {#if calls.length}
                <ol class="log">
                  {#each calls as c}<li><span>{new Date(c.unix_ms).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit', second: '2-digit' })}</span><b>{c.method}</b><span class:badtxt={c.outcome !== 'ok'}>{c.outcome}</span><span>{c.elapsed_ms} ms</span></li>{/each}
                </ol>
              {:else}<p class="dim">Nothing yet.</p>{/if}
              <h3 class="amp-label">What it printed</h3>
              {#if output.length}
                <pre class="out" aria-label="{a.name} output">{output.map(l => `${new Date(l.t).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit', second: '2-digit' })}  ${l.text}`).join('\n')}</pre>
              {:else}<p class="dim">{outputMissing ? 'Its output shows here after the next update (instead of a separate window).' : 'Nothing printed.'}</p>{/if}
            {/if}

            <div class="dacts">
              {#if installed.has(a.id) && (a.id !== "lab" || installed.editorVisible)}<a class="amp-btn" href={addonHref(a.id)}>Open {a.name}</a>{/if}
              <button class="amp-btn" aria-pressed={showLog} onclick={() => (showLog = !showLog)}>Activity log</button>
              <span class="grow"></span>
              <label class="check"><input type="checkbox" bind:checked={deleteData} /> Delete its data too</label>
              <HoldButton label="Hold to remove" done="Removed" onconfirm={() => remove(a)} />
            </div>
          </section>
        {:else if chosenBundled}
          {@const m = chosenBundled}
          <section class="panel detail" aria-label="{title(m.name)} details">
            <div class="dhead">
              <AddonMark letter={letter(m.id, m.name)} size={64} />
              <div class="titles"><h2>{title(m.name)}</h2><span class="meta">AMP Verse · comes with AMP Verse {installed.edition ?? ''}</span></div>
              <span class="tag builtin">Built in</span>
            </div>
            <p class="about">Part of this edition of AMP Verse, so it can't be removed here. It updates with AMP Verse.</p>
            {#if installed.has(m.id) && (m.id !== 'lab' || installed.editorVisible)}
              <div class="dacts"><a class="amp-btn" href={addonHref(m.id)}>Open {title(m.name)}</a></div>
            {/if}
          </section>
        {/if}
      </div>
    {/if}

  {:else if tab === 'browse'}
    <div class="filters">
      <SearchField bind:value={query} placeholder="Search add-ons" label="Search add-ons" />
      {#each kinds as k}<Chip selected={kind === k} onclick={() => (kind = k)}>{k}</Chip>{/each}
    </div>
    {#if catalogPhase === 'loading'}<p class="dim">Getting the list of add-ons…</p>
    {:else if catalogPhase === 'error'}<p class="dim">Couldn't get the list of add-ons. Check the internet connection. <button class="link" onclick={loadCatalog}>Try again</button></p>
    {:else if catalog}
      {#if catalogNote(catalog.warning, catalog.cached)}<p class="note">{catalogNote(catalog.warning, catalog.cached)}</p>{/if}
      <ul class="grid">
        {#each shop as e (e.id)}
          <li class="panel shopcard">
            <div class="shead">
              <AddonMark letter={letter(e.id, e.name)} size={44} />
              <div class="titles"><b>{e.name}</b><span class="meta">AMP Verse</span></div>
              <span class="tag official">Official</span>
            </div>
            <p class="about">{e.provides.length ? `Adds ${e.provides.join(', ')}.` : 'An official add-on.'} Version {e.version}{e.size ? ` · ${size(e.size)}` : ''}.</p>
            {#if failures[e.id]}<p class="note" role="alert">{failures[e.id]}</p>{/if}
            <div class="sfoot">
              <span class="meta">{asks(e)}</span>
              {#if listedIds.has(e.id)}<button class="amp-btn small" onclick={() => { selectTab('installed'); sel = e.id }}>Installed</button>
              {:else if builtIn(e.id)}<span class="meta">Included</span>
              {:else}<button class="amp-btn small primary" disabled={!!busy[e.id]} onclick={() => startInstall(e)}>{busy[e.id] ?? 'Get'}</button>{/if}
            </div>
          </li>
        {:else}<li class="dim">{catalog.addons.length ? 'No add-ons match.' : 'No add-ons in the list yet.'}</li>{/each}
      </ul>
    {/if}

  {:else}
    <div class="split">
      <section class="panel upd" aria-label="AMP Verse updates">
        {#if app.phase === 'loading' || app.phase === 'idle'}<p class="dim">Checking this version…</p>
        {:else if app.phase === 'none'}
          <h2>AMP Verse</h2>
          <p class="dim">This server updates with its own installer. The desktop and phone apps check for updates here.</p>
        {:else if app.phase === 'error'}<p class="dim">Couldn't read this version. <button class="link" onclick={loadApp}>Try again</button></p>
        {:else if app.status}
          {@const s = app.status}
          <div class="uhead">
            <div class="titles">
              <h2>{s.available ? `AMP Verse ${s.edition === 'server' ? 'Server ' : ''}${s.available.tag} is out` : `AMP Verse ${s.edition === 'server' ? 'Server ' : ''}is up to date`}</h2>
              <span class="meta">{s.edition === 'server' ? 'This server' : 'This app'}: {s.installed} · {s.edition === 'lite' ? 'Lite' : s.edition === 'server' ? 'Server' : 'Full'}{app.checked ? ` · checked ${new Date(app.checked).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })}` : ''}</span>
            </div>
            <button class="amp-btn" disabled={app.checking || installing} onclick={checkApp}>{app.checking ? 'Checking…' : 'Check again'}</button>
          </div>
          {#if s.available}
            {@const u = s.available}
            <div class="urow">
              <div class="txt"><b>{u.name || u.tag}</b><span class="meta">{s.installed} → {u.tag}{u.size ? ` · ${mb(u.size)}` : ''}</span></div>
              <UpdateButton label="Download and install" progress={s.progress} disabled={app.checking} onclick={() => installApp(u.tag)} />
            </div>
            {#if s.progress?.error}<p class="warn" role="alert">{s.progress.error}</p>{/if}
            {#if u.notes}<p class="notes">{u.notes}</p>{/if}
            <p class="fine">{s.edition === 'server'
              ? 'The server asks on its own screen before it installs (Windows; Linux updates are manual). Paired devices reconnect after the restart.'
              : 'AMP Verse asks before it closes to install. Playback stops for the restart.'}</p>
          {/if}
          <div class="chan" role="radiogroup" aria-label="Update channel" inert={installing || app.checking}>
            <span class="meta">Get</span>
            <Chip selected={s.channel === 'stable'} onclick={() => setChannel('stable')}>Stable releases</Chip>
            <Chip selected={s.channel === 'alpha'} onclick={() => setChannel('alpha')}>Test releases too</Chip>
          </div>
        {/if}
      </section>

      <section class="panel upd" aria-label="Add-on updates">
        <h2>Add-ons</h2>
        {#each updates as a (a.id)}
          <div class="urow">
            <AddonMark letter={letter(a.id, a.name)} size={40} />
            <div class="txt"><b>{a.name} {a.version}</b><span class="meta">You'll see anything new it asks for before it installs.</span></div>
            <UpdateButton label={failures[a.id] ? 'Retry' : 'Update'} disabled={!!busy[a.id]}
              progress={addonProgress[a.id] ?? (busy[a.id] ? { stage: 'download' } : null)} onclick={() => startUpdate(a)} />
          </div>
          {#if failures[a.id]}<p class="warn" role="alert">{failures[a.id]}</p>{/if}
        {:else}<p class="dim">All add-ons are up to date.</p>{/each}
      </section>
    </div>
  {/if}
</div>

<Dialog open={!!confirmShare} title="Share transcripts with Podcasts?" onclose={() => (confirmShare = null)} width={480}>
  <p>When Bookshelf transcribes a downloaded podcast episode, it will send the timed text to Podcasts. Podcasts uses it to find ad breaks and skip them.</p>
  <p class="amp-help">You can turn this off at any time.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (confirmShare = null)}>Not now</button>
    <button class="amp-btn primary" onclick={() => { const a = confirmShare!; confirmShare = null; void grant(a, 'podcasts.transcript', true, true) }}>Share transcripts</button>
  {/snippet}
</Dialog>

<Dialog open={importing} title="Import an add-on" onclose={() => { if (!inspecting) importing = false }} width={520}>
  {#if android}
    <p>Choose an Android add-on APK signed by AMP Verse. Android will ask before installing. Desktop .ampaddon files only work on a computer or server.</p>
    <button class="amp-btn primary" disabled={inspecting} onclick={pickApk}>Browse for APK…</button>
  {:else}
    <p>Choose an .ampaddon file to review its permissions before installing.</p>
    <label class="amp-btn browse-file">Browse for package…
      <input type="file" accept=".ampaddon,application/zip" disabled={inspecting} onchange={e => {
        selected = e.currentTarget.files?.[0]; e.currentTarget.value = ''; path = ''; note = ''
      }} />
    </label>
    {#if selected}<p>{selected.name}</p>{/if}
    <input class="field" disabled={inspecting} bind:value={path} placeholder={installed.edition === 'server' ? 'Or enter a path on this server' : 'Or enter a path on this computer'} aria-label="Path to the add-on package"
      oninput={() => { selected = undefined }} onkeydown={e => e.key === 'Enter' && inspectFile()} />
    <p class="fine">{NOT_SANDBOXED}</p>
  {/if}
  {#if note}<p class="note" role="status">{note}</p>{/if}
  {#snippet actions()}
    <button class="amp-btn" disabled={inspecting} onclick={() => (importing = false)}>Cancel</button>
    {#if !android}
      <button class="amp-btn primary" disabled={(!selected && !path.trim()) || inspecting} onclick={inspectFile}>{inspecting ? selected && uploadPct < 100 ? `Uploading… ${uploadPct}%` : 'Checking…' : 'Check package'}</button>
    {/if}
  {/snippet}
</Dialog>

<Dialog open={!!review} title={review ? (review.kind === 'update' ? `Update ${review.info.name} to ${review.info.version}?` : `Install ${review.info.name}?`) : ''} onclose={() => (review = null)} width={520}>
  {#if review}
    {@const r = review}
    <div class="dhead">
      <AddonMark letter={letter(r.info.id, r.info.name)} size={48} />
      <div class="titles"><b>{r.info.name}</b><span class="meta">{byLine(r.info)} · version {r.info.version}{r.info.size_bytes ? ` · ${size(r.info.size_bytes)}` : ''}</span></div>
      <span class="tag {r.info.official ? 'official' : 'community'}">{r.info.official ? 'Official' : 'Community'}</span>
    </div>
    {#if r.info.description}<p>{r.info.description}</p>{/if}
    {#if !r.info.official}<p class="warn">{warnText(r.info)}</p>{/if}
    {#each r.info.warnings as w}<p class="warn">{w}</p>{/each}
    <h3 class="amp-label">{r.kind === 'update' ? 'This version also asks to' : 'It asks to'}</h3>
    <Permissions permissions={r.kind === 'update' ? r.info.permissions.filter(p => p.new) : r.info.permissions} />
    {#if r.kind !== 'update'}
      <label class="check"><input type="checkbox" bind:checked={r.turnOn} /> Allow these and turn it on now</label>
    {/if}
  {/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (review = null)}>Cancel</button>
    <button class="amp-btn primary" onclick={confirm}>{review?.kind === 'update' ? 'Allow and update' : 'Install'}</button>
  {/snippet}
</Dialog>

<style>
  .browse-file { position: relative; overflow: hidden; }
  .browse-file input { position: absolute; inset: 0; width: 100%; opacity: 0; cursor: pointer; }
  .browse-file:focus-within { outline: 2px solid var(--amp-accent); }
  .addons { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 16px; padding: 24px 24px 32px; min-width: 0; }
  @media (max-width: 720px) { .addons { padding: 12px 12px 24px; } }
  .head { display: flex; align-items: flex-start; gap: 12px; flex-wrap: wrap; }
  .head .titles { flex: 1 1 360px; }
  h1 { margin: 0; font: 800 40px/1.1 var(--amp-font); }
  .sub { margin: 6px 0 0; color: var(--amp-text-muted); font-size: 14px; }
  .head-acts { display: flex; gap: 8px; flex-wrap: wrap; }
  .head-acts a { text-decoration: none; }
  .tabs { display: flex; gap: 8px; flex-wrap: wrap; }
  .tabs button { font: 700 14px var(--amp-font); height: 38px; padding: 0 16px; border-radius: var(--amp-radius-pill); border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text-soft); cursor: pointer; }
  .tabs button.on { background: var(--amp-text); border-color: var(--amp-text); color: var(--amp-bg); }

  .panel { background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-lg); }
  .split { display: grid; grid-template-columns: minmax(300px, 520px) minmax(0, 1fr); gap: 16px; align-items: start; }
  @media (max-width: 980px) { .split { grid-template-columns: minmax(0, 1fr); } }
  .mine { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
  .rows { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
  .row { display: flex; align-items: center; gap: 10px; padding: 10px 12px; background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-md); transition: background var(--amp-dur-fast) var(--amp-ease-out), border-color var(--amp-dur-fast) var(--amp-ease-out); }
  .out { margin: 0; max-height: 240px; overflow: auto; padding: 10px; border-radius: var(--amp-radius); background: var(--amp-field); font: 12px/1.5 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; color: var(--amp-text-soft); white-space: pre-wrap; overflow-wrap: anywhere; }
  .row.cur { background: var(--amp-selected); border-color: color-mix(in srgb, var(--amp-accent) 45%, transparent); }
  .pick { flex: 1; min-width: 0; display: flex; align-items: center; gap: 12px; padding: 0; border: 0; background: none; color: inherit; font: inherit; text-align: left; cursor: pointer; }
  .txt { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .txt b { font-size: 15px; }
  .desc { font-size: 12px; color: var(--amp-text-muted); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .tag { flex: none; font: 700 11px var(--amp-font); padding: 3px 8px; border-radius: var(--amp-radius-pill); white-space: nowrap; }
  .tag.official { background: color-mix(in srgb, var(--amp-accent) 16%, transparent); color: var(--amp-accent); }
  .tag.update { background: var(--amp-accent); color: var(--amp-on-accent); }
  .tag.community { background: color-mix(in srgb, var(--amp-warn) 16%, transparent); color: var(--amp-warn-soft); }
  .tag.builtin { background: var(--amp-raised); color: var(--amp-text-soft); }

  .detail { padding: 18px; display: flex; flex-direction: column; gap: 12px; min-width: 0; }
  .dhead, .shead { display: flex; align-items: center; gap: 14px; }
  .dhead .titles, .shead .titles { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  h2 { margin: 0; font: 700 22px var(--amp-font-display); }
  .meta { font-size: 12px; color: var(--amp-text-muted); }
  .about { margin: 0; font-size: 14px; color: var(--amp-text-soft); }
  .banner { display: flex; align-items: center; gap: 12px; padding: 12px 14px; border-radius: var(--amp-radius-md); background: color-mix(in srgb, var(--amp-accent) 12%, transparent); border: 1px solid color-mix(in srgb, var(--amp-accent) 40%, transparent); }
  .banner.bad { background: color-mix(in srgb, var(--amp-danger) 12%, transparent); border-color: color-mix(in srgb, var(--amp-danger) 40%, transparent); }
  .banner div { flex: 1; display: flex; flex-direction: column; gap: 2px; }
  .banner span { font-size: 12px; color: var(--amp-text-muted); }
  h3 { margin: 6px 0 0; }
  .dacts { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; padding-top: 6px; }
  .dacts a { text-decoration: none; }
  .grow { flex: 1; }
  .log { list-style: none; margin: 0; padding: 0; max-height: 180px; overflow: auto; font-size: 12px; font-variant-numeric: tabular-nums; }
  .log li { display: grid; grid-template-columns: 90px 1fr auto 60px; gap: 8px; padding: 3px 0; border-bottom: 1px solid var(--amp-line); color: var(--amp-text-dim); }
  .log b { color: var(--amp-text); font-weight: 500; }
  .badtxt { color: var(--amp-danger-soft); }

  .filters { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
  .grid { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(250px, 1fr)); gap: 12px; }
  .shopcard { padding: 16px; display: flex; flex-direction: column; gap: 12px; }
  .shead b { font-size: 15px; }
  .shopcard .about { flex: 1; font-size: 13px; }
  .sfoot { display: flex; align-items: center; justify-content: space-between; gap: 8px; }

  .upd { padding: 18px; display: flex; flex-direction: column; gap: 12px; min-width: 0; }
  .uhead { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; }
  .uhead .titles { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .uhead h2 { font-size: 18px; }
  .upd > h2 { font-size: 18px; }
  .urow { display: flex; align-items: center; flex-wrap: wrap; gap: 12px; padding: 10px 0; border-top: 1px solid var(--amp-line); }
  .urow .txt { flex-basis: 150px; overflow-wrap: anywhere; }
  .notes { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: var(--amp-raised-low); font-size: 13px; color: var(--amp-text-soft); white-space: pre-line; max-height: 200px; overflow: auto; }
  .chan { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; padding-top: 4px; }

  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-info) 14%, transparent); font-size: 13px; }
  .warn { margin: 0; padding: 8px 10px; border-radius: var(--amp-radius-sm); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .dim { color: var(--amp-text-dim); font-size: 13px; margin: 0; }
  .empty { display: flex; flex-direction: column; align-items: flex-start; gap: 8px; padding: 24px; }
  .empty span { color: var(--amp-text-dim); font-size: 13px; }
  .field { width: 100%; box-sizing: border-box; margin-top: 12px; font: inherit; font-size: 14px; padding: 9px 11px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  p { margin: 8px 0 0; }
  .check { display: flex; align-items: center; gap: 8px; font-size: 13px; color: var(--amp-text-muted); }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  @media (max-width: 560px) {
    .row { flex-wrap: wrap; }
    .dacts .grow { flex-basis: 100%; height: 0; }
  }
</style>
