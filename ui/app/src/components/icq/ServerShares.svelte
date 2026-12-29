<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog, Icon } from '@amp/kit'
  import { tileColor } from '../../lib/library'
  import { call, EngineError } from '../../lib/engine'
  import { size } from '../../lib/addons'
  import { icq, errorText, type Directory } from './api'

  let { directory }: { directory: Directory } = $props()
  interface Share { id: string, name: string }
  interface Managed extends Share { path: string, profiles: string[] }
  interface Entry { name: string, dir: boolean, size: number, version: string }
  interface Browser { path: string, parent: string, entries: {name:string, path:string}[], more: boolean }
  type SavePicker = (options: {suggestedName:string}) => Promise<FileSystemFileHandle>

  const people = $derived([directory.me, ...directory.profiles])
  let server = $state('')
  let password = $state('')
  let unlocking = $state(false)
  let scoped = $state(false)
  async function unlock() {
    try {
      if (scoped) await request('unlock', { password })
      else await call('server', 'admin_unlock', { password })
    }
    finally { password = '' }
    unlocking = false
    if (!draft) await manage()
    else error = ''
  }
  let admin = $state(false)
  let shares = $state<Share[]>([])
  let managed = $state<Managed[] | null>(null)
  let current = $state<Share>()
  let parts = $state<string[]>([])
  let entries = $state<Entry[]>([])
  let more = $state(false)
  let query = $state('')
  let busy = $state(false)
  let error = $state('')
  let progress = $state('')
  let cancelled = false
  let active = true
  let draft = $state<Managed>()
  let browser = $state<Browser>()
  let confirmStop = $state(false)
  const matches = (s:string) => s.toLowerCase().includes(query.trim().toLowerCase())
  function request<T>(action:string, params:object = {}) {
    return icq<T>('shares', {action, ...params}).catch(async e => {
      if (scoped && e instanceof EngineError && e.code === 'denied' && ['manage','save','remove','browse'].includes(action)) {
        const rights = await icq<{canUnlock:boolean}>('shares', {action:'permissions'})
        if (rights.canUnlock) {
          unlocking = true
          throw Error('Unlock share editing to continue.')
        }
      }
      throw e
    })
  }
  async function run(job: () => Promise<void>) {
    if (busy) return
    busy = true
    error = ''
    try { await job() }
    catch (e) { if (!(e instanceof DOMException && e.name === 'AbortError')) error = errorText(e) }
    finally { busy = false; progress = '' }
  }
  async function startManage() {
    if (directory.host) return manage()
    if (scoped || !server) {
      const rights = await request<{admin:boolean,canUnlock:boolean,server:string}>('permissions')
      scoped = true
      server = rights.server
      if (rights.admin) return manage()
      if (!rights.canUnlock) throw Error('Connect to the home LAN or use a Super Admin profile on the trusted VPN.')
    } else if (admin) return manage()
    unlocking = true
  }
  async function load() {
    const reply = await request<{admin:boolean, shareUnlock?:boolean, server:string, shares:Share[]}>('list')
    scoped = !!reply.shareUnlock
    admin = reply.admin
    server = reply.server
    shares = reply.shares
    current = undefined
    managed = null
    entries = []
    parts = []
    query = ''
    more = false
  }
  onMount(() => {
    void run(load)
    return () => { active = false }
  })
  async function manage() {
    managed = (await request<{shares:Managed[]}>('manage')).shares
  }
  async function openFolder(share:Share, path:string[], append = false) {
    const page = await request<{entries:Entry[], more:boolean}>('open', {
      id:share.id, path:path.join('/'), offset:append ? entries.length : 0
    })
    current = share
    parts = path
    entries = append ? [...entries, ...page.entries] : page.entries
    more = page.more
    if (!append) query = ''
  }
  function edit(s?:Managed) {
    draft = s ? { ...s, profiles:[...s.profiles] } : {id:'', name:'', path:'', profiles:[]}
    error = ''
    confirmStop = false
  }
  function close() {
    if (busy) return
    if (browser) browser = undefined
    else draft = undefined
    error = ''
  }
  async function browse(path = '', append = false) {
    const old = append && browser ? browser.entries : []
    const page = await request<Browser>('browse',{path, offset:old.length})
    browser = {...page, entries:[...old,...page.entries]}
  }
  async function save() {
    if (!draft) return
    const {id,name,path,profiles} = draft
    if (confirmStop) await request('remove',{id})
    else await request('save',{id:id || undefined,name:name.trim(),path:path.trim(),profiles})
    draft = undefined
    managed = []
    await manage()
  }

  async function download(file:Entry) {
    if (!current || !Number.isSafeInteger(file.size) || file.size < 0) throw new Error('Invalid file size.')
    const id = current.id
    const path = [...parts,file.name].join('/')
    const name = file.name.replace(/[\\/:*?"<>|]/g,'_')
    const picker = (window as Window & { showSaveFilePicker?: SavePicker }).showSaveFilePicker
    let writer:FileSystemWritableFileStream | undefined
    let temp:FileSystemDirectoryHandle | undefined
    let tempName = ''
    let handle:FileSystemFileHandle | undefined
    const chunks:BlobPart[] = []
    cancelled = false
    progress = 'Preparing ' + name
    try {
      if (picker) handle = await picker.call(window,{suggestedName:name})
      else if (file.size > 64 * 1024 * 1024) {
        if (!navigator.storage?.getDirectory) throw new Error('Open AMP in a browser with file storage to save this large file.')
        temp = await navigator.storage.getDirectory()
        tempName = crypto.randomUUID()
        handle = await temp.getFileHandle(tempName,{create:true})
      }
      if (handle) writer = await handle.createWritable()
      let at = 0
      do {
        if (!active || cancelled) return
        const block = await request<{data:string}>('read',{id,path,version:file.version,at})
        if (!active || cancelled) return
        const bytes = Uint8Array.from(atob(block.data), c => c.charCodeAt(0))
        if (bytes.length !== Math.min(24576, file.size - at)) throw new Error('Download interrupted. Refresh the folder and try again.')
        if (writer) await writer.write(bytes)
        else chunks.push(bytes.buffer)
        at += bytes.length
        progress = name + ' · ' + Math.floor(100 * at / (file.size || 1)) + '%'
      } while (at < file.size)
      if (!active || cancelled) return
      await writer?.close()
      writer = undefined
      if (picker) return
      const blob = handle ? await handle.getFile() : new Blob(chunks,{type:'application/octet-stream'})
      const anchor = document.createElement('a')
      anchor.href = URL.createObjectURL(blob)
      anchor.download = name
      anchor.click()
      const cleanup = temp
      temp = undefined
      setTimeout(() => {
        URL.revokeObjectURL(anchor.href)
        void cleanup?.removeEntry(tempName).catch(() => {})
      },60000)
    } finally {
      await writer?.abort().catch(() => {})
      if (temp && tempName) await temp.removeEntry(tempName).catch(() => {})
    }
  }
</script>

<div class="row">
  {#if current || managed}
    <button class="amp-btn" disabled={busy} onclick={() => run(() => current && parts.length ? openFolder(current,parts.slice(0,-1)) : load())}>‹ Back</button>
  {/if}
  <h3 class="grow">{current ? current.name : managed ? 'Manage shares' : 'Server shares'}</h3>
  {#if managed}
    <button class="amp-btn primary" disabled={busy} onclick={() => edit()}><Icon name="plus" />Add folder</button>
  {:else if !current && (admin || directory.me.admin)}
    <button class="amp-btn" disabled={busy} onclick={() => run(startManage)}><Icon name="settings" />Manage shares</button>
  {/if}
</div>
{#if error && !draft && !unlocking}
  <p role="alert">{error}</p>
  {#if !server}<small>Check that the linked server runs Alpha 63 or later and that this device has media access.</small>{/if}
  <button class="amp-btn" disabled={busy} onclick={() => run(load)}>Refresh shares</button>
{/if}
{#if progress}
  <div class="row"><span role="status" class="grow">{progress}</span><button class="amp-btn" onclick={() => cancelled = true}>Cancel</button></div>
{:else if busy && !draft && !unlocking}
  <progress aria-label="Loading server shares"></progress>
{/if}
{#if managed}
  <small>Choose folders on {server} and allow individual profiles to browse and download.</small>
  {#each managed as share (share.id)}
    <div class="row item">
      <Icon name="folder" />
      <div class="grow"><b>{share.name}</b><small>{share.path}</small>
        <small>{share.profiles.map(id => people.find(p => p.id===id)?.name ?? 'Unknown profile').join(', ') || 'No access granted'}</small>
      </div>
      <button class="amp-btn" disabled={busy} onclick={() => edit(share)}>Edit</button>
    </div>
  {/each}
{:else if server}
  <small>{server}{parts.length ? ' / ' + parts.join(' / ') : ''} · Read only</small>
  <input class="amp-field" type="search" bind:value={query} placeholder={current ? 'Search loaded files and folders' : 'Search server shares'} aria-label="Filter this folder" />
  {#if !current}
    <div class="grid">
      {#each shares.filter(s => matches(s.name)) as share (share.id)}
        <button class="tile" disabled={busy} onclick={() => run(() => openFolder(share,[]))}>
          <span style:color={tileColor(share.id)}><Icon name="folder" size={42} /></span>
          <b>{share.name}</b><small>Read only</small>
        </button>
      {:else}
        {#if !busy && !error}<small>{query ? 'No matching shares.' : 'No server folders have been shared with this profile.'}</small>{/if}
      {/each}
    </div>
  {:else}
    {#each entries.filter(e => matches(e.name)) as entry}
      {#if entry.dir}
        <button class="row item folder" disabled={busy} onclick={() => run(() => openFolder(current!,[...parts,entry.name]))}>
          <Icon name="folder"/><span class="grow">{entry.name}</span>›
        </button>
      {:else}
        <div class="row item">
          <div class="grow"><b>{entry.name}</b><small>{size(entry.size) || '0 B'}</small></div>
          <button class="amp-btn" disabled={busy} aria-label={'Download '+entry.name} onclick={() => run(() => download(entry))}><Icon name="download"/>Download</button>
        </div>
      {/if}
    {:else}
      {#if !busy}<small>{query ? 'No matches in the loaded files.' : 'This folder is empty.'}</small>{/if}
    {/each}
    {#if more}<button class="amp-btn" disabled={busy} onclick={() => run(() => openFolder(current!,parts,true))}>Show more</button>{/if}
  {/if}
{/if}

<Dialog open={unlocking} title="Unlock share editing" onclose={() => { if (!busy) { unlocking=false; password=''; error='' } }}>
  <form onsubmit={e => { e.preventDefault(); void run(unlock) }}>
    <p>Use your home network or a trusted VPN (Super Admin only). Editing unlocks for 15 minutes.</p>
    <label>Server password for {server || 'your server'}<input class="amp-field" type="password" autocomplete="current-password" bind:value={password}/></label>
    {#if error}<p role="alert">{error}</p>{/if}
    <button class="amp-btn primary" disabled={busy || !password}>Unlock</button>
  </form>
</Dialog>
<Dialog open={!!draft && !unlocking} title={browser ? 'Browse '+server : confirmStop ? 'Stop sharing?' : draft?.id ? 'Edit share' : 'Add folder'} onclose={close}>
  {#if draft}
    {#if browser}
      <div class="row">
        {#if browser.path}
          <button class="amp-btn" disabled={busy} onclick={() => run(() => browse(browser!.parent || ''))}>‹ Up</button>
        {/if}
        <b class="grow">{browser.path || 'Server locations'}</b>
      </div>
      {#each browser.entries as entry}
        <button class="row item folder" disabled={busy} onclick={() => run(() => browse(entry.path))}>
          <Icon name={browser.path ? 'folder' : 'server'} /><span class="grow">{entry.name}</span>›
        </button>
      {:else}
        <small>No subfolders available.</small>
      {/each}
      {#if browser.more}
        <button class="amp-btn" disabled={busy} onclick={() => run(() => browse(browser!.path,true))}>Show more</button>
      {/if}
    {:else if confirmStop}
      <p>Remove everyone’s access to {draft.name}? Files stay on the server.</p>
    {:else}
      <label>Display name<input class="amp-field" maxlength="80" bind:value={draft.name} /></label>
      <label for="server-path">Folder on {server} or NAS</label>
      <div class="row">
        <input id="server-path" class="amp-field grow" placeholder="Server folder path" maxlength="2048" bind:value={draft.path} />
        <button class="amp-btn" disabled={busy} onclick={() => run(() => browse())}><Icon name="folder"/>Browse</button>
      </div>
      <small>Browse drives on {server} or enter a network path. {directory.host ? '' : 'Only configured NAS shares are available remotely. Add new NAS locations on the server.'}</small>
      {#if draft.path}
        <button class="amp-btn" disabled={busy} onclick={() => run(() => browse(draft!.path.trim()))}>Browse this path</button>
      {/if}
      <h3>Who has access?</h3>
      <small>Selected profiles can browse and download all files and subfolders.</small>
      {#each people as person (person.id)}
        <label class="row profile"><input type="checkbox" bind:group={draft.profiles} value={person.id}/>{person.name}{person.child ? ' (child)' : ''}</label>
      {/each}
    {/if}
    {#if busy}<progress aria-label="Contacting server"></progress>{/if}
    {#if error}<p role="alert">{error}</p>{/if}
  {/if}
  {#snippet actions()}
    {#if draft && browser}
      <button class="amp-btn" disabled={busy} onclick={close}>Cancel</button>
      <button class="amp-btn primary" disabled={busy || !browser.path || /^([a-z]:[\\/]|\/)$/i.test(browser.path)} onclick={() => {
        if (!browser || !draft) return
        draft.path = browser.path
        if (!draft.name) draft.name = browser.path.split(/[\\/]/).filter(Boolean).at(-1) || ''
        close()
      }}>Use this folder</button>
    {:else if draft && confirmStop}
      <button class="amp-btn" disabled={busy} onclick={() => confirmStop=false}>Cancel</button>
      <button class="amp-btn danger" disabled={busy} onclick={() => run(save)}>Stop sharing</button>
    {:else if draft}
      {#if draft.id}<button class="amp-btn" disabled={busy} onclick={() => confirmStop=true}>Stop sharing…</button>{/if}
      <button class="amp-btn primary" disabled={busy || !draft.name.trim() || !draft.path.trim()} onclick={() => run(save)}>Save</button>
    {/if}
  {/snippet}
</Dialog>

<style>
  .row {display:flex;align-items:center;gap:10px}
  .grow {flex:1;min-width:0;overflow-wrap:anywhere}
  .item {padding:10px 0;border-bottom:1px solid var(--amp-line)}
  button {min-height:44px}
  .grid {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(142px,100%),1fr));gap:12px}
  .tile,.folder {text-align:left;color:inherit;font:inherit;cursor:pointer}
  .tile {padding:14px;border-radius:var(--amp-radius-md);background:var(--amp-raised);border:1px solid var(--amp-line);overflow-wrap:anywhere}
  .tile span,.tile b,small {display:block}
  .tile span {filter:brightness(1.55);margin-bottom:6px}
  .folder {width:100%;border:none;border-bottom:1px solid var(--amp-line);background:none}
  .folder :global(svg) {color:var(--amp-accent);flex:none}
  .tile:hover,.folder:hover {border-color:var(--amp-accent)}
  h3 {font-size:18px;margin:8px 0}
  small {font-size:13px;color:var(--amp-text-soft);margin:5px 0;overflow-wrap:anywhere}
  label {display:block;margin:8px 0 0}
  .profile {min-height:44px;margin:0;overflow-wrap:anywhere}
  .profile input {width:18px;height:18px;accent-color:var(--amp-accent)}
  .amp-field {width:100%;margin:6px 0 12px}
  p {overflow-wrap:anywhere}
  [role=alert] {color:var(--amp-danger)}
</style>
