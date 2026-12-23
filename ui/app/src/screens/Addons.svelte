<script lang="ts">
  // Manage add-ons: what's installed (on/off, details, update, remove), the official list to get
  // more, and importing a package file. Every install and new permission is shown before it happens.
  import { onMount } from 'svelte'
  import { AddonMark, Dialog, Pill, addonLetters } from '@amp/kit'
  import type { AddonInfo, Catalog, Entry, InstallResult } from '@amp/api/addons'
  import Toggle from '../components/Toggle.svelte'
  import Permissions from '../components/addons/Permissions.svelte'
  import AddonDetails from '../components/addons/AddonDetails.svelte'
  import { call, listen } from '../lib/engine'
  import { installed } from '../lib/modules.svelte'
  import { NOT_SANDBOXED, size, stateText, trustText, warnText } from '../lib/addons'

  type Tab = 'installed' | 'get' | 'file'
  let tab: Tab = $state('installed')
  let list: AddonInfo[] = $state([])
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let catalog: Catalog | null = $state(null)
  let catalogPhase: 'idle' | 'loading' | 'ready' | 'error' = $state('idle')
  let busy: Record<string, string> = $state({})
  let note = $state('')
  let details: string | null = $state(null)
  // Review before something changes: install from the list, import a file, or approve an update's new permissions.
  let review: { kind: 'install' | 'import' | 'update', info: AddonInfo, turnOn: boolean } | null = $state(null)
  let removing: AddonInfo | null = $state(null)
  let keepData = $state(true)
  let path = $state('')
  let inspecting = $state(false)

  // An installed add-on's info also has a `needs` list, so only a reply without an id means "install these first".
  const missing = (r: InstallResult): string[] | null => ('id' in r || !('needs' in r)) ? null : r.needs

  async function load() {
    try { list = await call<AddonInfo[]>('addons', 'list'); phase = 'ready' } catch { phase = 'error' }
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
    return stop
  })
  $effect(() => { if (tab === 'get' && catalogPhase === 'idle') loadCatalog() })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(text: string) { note = text; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }
  async function run(id: string, what: string, job: () => Promise<unknown>) {
    busy[id] = what
    try { await job(); return true } catch (e) { say((e as Error).message || 'That didn\'t work.'); return false }
    finally { delete busy[id]; load(); installed.refresh() }
  }

  const shown = $derived(details ? list.find(a => a.id === details) ?? null : null)
  const listedIds = $derived(new Set(list.map(a => a.id)))
  const builtIn = (id: string) => installed.engines.has(id) && !listedIds.has(id)
  // Add-ons that came with this build (Podcasts, Lab, Downloader on Full): shown, not removable here.
  const bundled = $derived(installed.list.filter(m => m.kind === 'addon' && !listedIds.has(m.id)))
  // Each add-on's icon letter (first letter, or its second if another add-on has the first).
  const letters = $derived(addonLetters(
    [...list, ...bundled, ...((catalog as Catalog | null)?.addons ?? [])].filter((a, i, all) => all.findIndex(b => b.id === a.id) === i),
    Object.fromEntries(list.map(a => [a.id, (a as AddonInfo & { icon_letter?: string }).icon_letter])),
  ))
  const letter = (id: string, name: string) => letters.get(id) ?? name.charAt(0).toUpperCase()
  const catalogNote = (w: string | null, cached: boolean) =>
    w && /signing key/i.test(w) ? 'The official add-on list isn\'t available in this build yet. You can still add one from a file.'
      : w ?? (cached ? 'Showing the list saved last time; the add-on index couldn\'t be reached.' : '')

  function toggle(a: AddonInfo, on: boolean) {
    run(a.id, on ? 'Turning on…' : 'Turning off…', () => call('addons', on ? 'enable' : 'disable', { id: a.id }))
  }
  function retry(a: AddonInfo) { run(a.id, 'Trying again…', () => call('addons', 'retry', { id: a.id })) }

  async function startUpdate(a: AddonInfo) {
    details = null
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
      review = { kind: 'install', info, turnOn: true }
    })
  }

  async function inspectFile() {
    if (!path.trim()) return
    inspecting = true
    try { review = { kind: 'import', info: await call<AddonInfo>('addons', 'inspect', { path: path.trim() }), turnOn: false } }
    catch (e) { say((e as Error).message || 'That file isn\'t an AMP Verse add-on package.') }
    inspecting = false
  }

  async function confirm() {
    if (!review) return
    const { kind, info, turnOn } = review
    review = null
    await run(info.id, kind === 'update' ? 'Updating…' : 'Installing…', async () => {
      if (kind === 'update') {
        const added = info.permissions.filter(p => p.new).map(p => p.name)
        await call('addons', 'update', { id: info.id, approve: { version: info.version, permissions: added } })
        say(`${info.name} is updated to ${info.version}.`)
        return
      }
      const r = kind === 'install'
        ? await call<InstallResult>('addons', 'install', { id: info.id })
        : await call<AddonInfo>('addons', 'import', { path: path.trim() })
      const needs = missing(r)
      if (needs) { say(`${info.name} needs ${needs.join(', ')}. Install that first.`); return }
      if (turnOn) {
        for (const p of info.permissions) await call('addons', 'grant', { id: info.id, permission: p.name, on: true })
        await call('addons', 'enable', { id: info.id })
      }
      if (kind === 'import') path = ''
      say(`${info.name} is installed${turnOn ? ' and on' : '. Turn it on when you\'re ready'}.`)
      tab = 'installed'
    })
  }

  async function remove() {
    const a = removing
    if (!a) return
    removing = null; details = null
    await run(a.id, 'Removing…', () => call('addons', 'remove', { id: a.id, keep_data: keepData }))
    say(`${a.name} is removed${keepData ? '. Its data is kept in case you install it again' : ' with its data'}.`)
  }
</script>

<div class="addons">
  <div class="tabs" role="tablist" aria-label="Add-ons">
    {#each [['installed', 'Installed'], ['get', 'Get add-ons'], ['file', 'From a file']] as [id, name]}
      <button role="tab" aria-selected={tab === id} class:on={tab === id} onclick={() => (tab = id as Tab)}>{name}</button>
    {/each}
  </div>

  {#if note}<p class="note" role="status">{note}</p>{/if}

  {#if tab === 'installed'}
    {#if phase === 'loading'}<p class="dim">Loading add-ons…</p>
    {:else if phase === 'error'}<p class="dim">Couldn't reach the add-on manager. <button class="link" onclick={load}>Try again</button></p>
    {:else if !list.length && !bundled.length}
      <div class="empty">
        <b>No add-ons yet</b>
        <span>Add Podcasts, Lab, Downloader, skins and more.</span>
        <button class="amp-btn primary" onclick={() => (tab = 'get')}>Get add-ons</button>
      </div>
    {:else}
      <ul class="cards">
        {#each list as a (a.id)}
          {@const st = stateText(a)}
          <li class="card" data-addon={a.id}>
            <AddonMark letter={letter(a.id, a.name)} />
            <div class="info">
              <div class="name"><b>{a.name}</b><Pill tone={st.tone}>{st.text}</Pill></div>
              <span class="desc">{a.description}</span>
              <span class="trust" class:official={a.official}>{trustText(a)} · {a.version}{a.size_bytes ? ` · ${size(a.size_bytes)}` : ''}</span>
              {#if busy[a.id]}<span class="busy">{busy[a.id]}</span>{/if}
            </div>
            <div class="acts">
              {#if a.state === 'unavailable'}<button class="amp-btn small" disabled={!!busy[a.id]} onclick={() => retry(a)}>Try again</button>{/if}
              {#if a.state === 'update_ready'}<button class="amp-btn small primary" disabled={!!busy[a.id]} onclick={() => startUpdate(a)}>Update</button>{/if}
              <button class="amp-btn small" onclick={() => (details = a.id)}>Details</button>
              <Toggle on={a.enabled} label="{a.name} on" disabled={!!busy[a.id]} onchange={on => toggle(a, on)} />
            </div>
          </li>
        {/each}
        {#each bundled as m (m.id)}
          <li class="card" data-addon={m.id}>
            <AddonMark letter={letter(m.id, m.name)} />
            <div class="info">
              <div class="name"><b>{m.name}</b><Pill tone={m.state === 'running' ? 'ok' : 'muted'}>{m.state === 'running' ? 'On' : m.state}</Pill></div>
              <span class="trust official">Official · comes with AMP Verse {installed.edition ?? ''}</span>
            </div>
            <div class="acts"><a class="amp-btn small" href="#/{m.id}">Open</a></div>
          </li>
        {/each}
      </ul>
    {/if}
    <p class="fine">{NOT_SANDBOXED}</p>

  {:else if tab === 'get'}
    {#if catalogPhase === 'loading'}<p class="dim">Getting the list of add-ons…</p>
    {:else if catalogPhase === 'error'}<p class="dim">Couldn't get the list of add-ons. Check the internet connection. <button class="link" onclick={loadCatalog}>Try again</button></p>
    {:else if catalog}
      {#if catalogNote(catalog.warning, catalog.cached)}<p class="note">{catalogNote(catalog.warning, catalog.cached)}</p>{/if}
      <ul class="cards">
        {#each catalog.addons as e (e.id)}
          <li class="card">
            <AddonMark letter={letter(e.id, e.name)} />
            <div class="info">
              <div class="name"><b>{e.name}</b>{#if listedIds.has(e.id)}<Pill tone="ok">Installed</Pill>{:else if builtIn(e.id)}<Pill>Included</Pill>{/if}</div>
              <span class="trust official">Official · version {e.version}{e.size ? ` · ${size(e.size)}` : ''}</span>
              {#if e.provides.length}<span class="desc">Adds {e.provides.join(', ')}</span>{/if}
              {#if busy[e.id]}<span class="busy">{busy[e.id]}</span>{/if}
            </div>
            <div class="acts">
              {#if listedIds.has(e.id)}<button class="amp-btn small" onclick={() => { tab = 'installed'; details = e.id }}>Open</button>
              {:else if builtIn(e.id)}<span class="dim small">Part of AMP Verse {installed.edition ?? ''}</span>
              {:else}<button class="amp-btn small primary" disabled={!!busy[e.id]} onclick={() => startInstall(e)}>Install…</button>{/if}
            </div>
          </li>
        {:else}<li class="dim">No add-ons in the list yet.</li>{/each}
      </ul>
    {/if}

  {:else}
    <div class="file">
      <p>Have an add-on package from someone? Type where the file is on {installed.edition === 'server' ? 'the server' : 'this computer'}. You'll see what it is and what it asks for before anything is installed.</p>
      <div class="row">
        <input class="field" bind:value={path} placeholder="For example D:\Downloads\visualizer.ampaddon" aria-label="Path to the add-on package"
          onkeydown={e => e.key === 'Enter' && inspectFile()} />
        <button class="amp-btn primary" disabled={!path.trim() || inspecting} onclick={inspectFile}>{inspecting ? 'Checking…' : 'Check package'}</button>
      </div>
      <p class="fine">{NOT_SANDBOXED}</p>
    </div>
  {/if}
</div>

<AddonDetails letter={details ? letter(details, list.find(x => x.id === details)?.name ?? '') : ''} addon={shown} onclose={() => (details = null)} onupdate={startUpdate} onremove={a => { keepData = true; removing = a }} onchanged={load} />

<Dialog open={!!review} title={review ? (review.kind === 'update' ? `Update ${review.info.name} to ${review.info.version}?` : `Install ${review.info.name}?`) : ''} onclose={() => (review = null)} width={520}>
  {#if review}
    {@const r = review}
    <p class="trust" class:official={r.info.official}>{trustText(r.info)} · version {r.info.version}{r.info.size_bytes ? ` · ${size(r.info.size_bytes)}` : ''}</p>
    {#if r.info.description}<p>{r.info.description}</p>{/if}
    {#if !r.info.official}<p class="warn">{warnText(r.info)}</p>{/if}
    {#each r.info.warnings as w}<p class="warn">{w}</p>{/each}
    <h3>{r.kind === 'update' ? 'This version also asks to' : 'It asks to'}</h3>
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

<Dialog open={!!removing} title={removing ? `Remove ${removing.name}?` : ''} onclose={() => (removing = null)}>
  <p>It stops now and its files are deleted.</p>
  <label class="check"><input type="checkbox" bind:checked={keepData} /> Keep its data and settings, in case I install it again</label>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (removing = null)}>Cancel</button>
    <button class="amp-btn primary danger-fill" onclick={remove}>Remove</button>
  {/snippet}
</Dialog>

<style>
  .addons { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 14px; padding: 20px 24px 32px; max-width: 900px; }
  @media (max-width: 720px) { .addons { padding: 12px 12px 24px; } }
  .tabs { display: flex; gap: 4px; flex-wrap: wrap; }
  .tabs button { font: inherit; font-size: 13px; font-weight: 600; padding: 8px 14px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); cursor: pointer; }
  .tabs button.on { background: var(--amp-selected); border-color: var(--amp-accent); color: var(--amp-accent); }
  .cards { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
  .card { display: flex; align-items: center; gap: 14px; padding: 14px; border-radius: var(--amp-radius); background: var(--amp-panel); border: 1px solid var(--amp-line); }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  .name { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .name b { font-size: 15px; }
  .desc { font-size: 13px; color: var(--amp-text-soft); }
  .trust { font-size: 12px; color: var(--amp-text-dim); }
  .trust.official { color: var(--amp-accent); }
  .busy { font-size: 12px; color: var(--amp-accent); }
  .acts { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; justify-content: flex-end; }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-info) 14%, transparent); font-size: 13px; }
  .warn { padding: 8px 10px; border-radius: var(--amp-radius-sm); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .dim { color: var(--amp-text-dim); font-size: 13px; }
  .small { font-size: 12px; }
  .empty { display: flex; flex-direction: column; align-items: flex-start; gap: 8px; padding: 24px; border-radius: var(--amp-radius); background: var(--amp-panel); }
  .empty span { color: var(--amp-text-dim); font-size: 13px; }
  .file { display: flex; flex-direction: column; gap: 12px; }
  .file p { margin: 0; font-size: 14px; color: var(--amp-text-soft); }
  .row { display: flex; gap: 8px; flex-wrap: wrap; }
  .field { flex: 1 1 280px; font: inherit; font-size: 14px; padding: 9px 11px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  h3 { margin: 14px 0 6px; font-size: 13px; color: var(--amp-text-soft); }
  p { margin: 8px 0 0; }
  .check { display: flex; align-items: center; gap: 8px; margin-top: 14px; font-size: 13px; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  .danger-fill { background: var(--amp-danger); color: var(--amp-text); }
  @media (max-width: 560px) { .card { flex-direction: column; align-items: stretch; } .acts { justify-content: flex-start; } }
</style>
