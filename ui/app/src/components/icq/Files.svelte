<script lang="ts">
  import { onDestroy } from 'svelte'
  import { Icon } from '@amp/kit'
  import { errorText, icq, type Directory, type Profile } from './api'
  import { downloadFile, receivedFolders, sendFile, type Link } from './transfer'
  import ServerShares from './ServerShares.svelte'

  let { directory, peers }: { directory: Directory, peers: Profile[] } = $props()
  type Hosted = { id:number, name:string, size:number, used:number }
  type Listing = { files: Hosted[], linked:boolean }
  const locations = ['Server shares','My shared folder','Shared with me'] as const
  type Location = typeof locations[number]
  let location = $state<Location>('Server shares')
  let listing = $state<Listing>()
  let links = $state<Link[]>([])
  let opened = $state<Link>()
  let recipient = $state('')
  let picker = $state<HTMLInputElement>()
  let busy = $state(false)
  let progress = $state('')
  let error = $state('')
  let active = true
  onDestroy(() => { active = false })
  const used = $derived(listing?.files.reduce((n,f) => n + f.size,0) ?? 0)
  const owner = (id:string) => peers.find(p => p.id === id)
  const approved = $derived(links.flatMap(link => {
    const contact = owner(link.owner)
    return contact ? [{link,contact}] : []
  }))
  const target = $derived(peers.find(p => p.id === recipient))
  async function run(job: () => Promise<void>) {
    if (busy) return
    error = ''
    busy = true
    try { await job() }
    catch (e) { error = errorText(e) }
    finally { busy = false; progress = '' }
  }
  async function load() {
    listing = undefined
    if (location === 'My shared folder') {
      listing = await icq<Listing>('folder',{action:'list'},target?.id)
    } else if (location === 'Shared with me') {
      if (opened) listing = await icq<Listing>('folder',{action:'open',link:opened.link},opened.owner)
      else {
        links = []
        links = await receivedFolders()
      }
    }
  }
  function show(page:Location, link?:Link) {
    location = page
    opened = link
    void run(load)
  }
  function upload(files: File[]) {
    void run(async () => {
      if (files.some(f => !f.size)) throw new Error('Choose non-empty files.')
      if (used + files.reduce((n,f) => n + f.size,0) > 250000000) throw new Error('These files exceed your 250 MB folder limit.')
      try {
        for (const f of files) {
          if (!active) break
          const {id} = await icq<{id:number}>('folder',{action:'create',name:f.name,size:f.size})
          await sendFile(id,f,undefined,text => progress = f.name + ' · ' + text)
        }
      } finally { if (active) await load() }
    })
  }
  function change(action:'remove'|'share'|'revoke',id?:number) {
    void run(async () => {
      await icq('folder',{action,id},action === 'remove' ? undefined : target?.id)
      await load()
    })
  }
  function download(f:Hosted) {
    void run(async () => {
      await downloadFile({id:f.id,bytes:f.size,body:f.name},opened?.owner,true,opened?.link,text => progress = text,() => active)
    })
  }
</script>

<div class="layout"><div class="files">
  <div class="locations" role="group" aria-label="File locations">
    {#each locations as page}
      <button disabled={busy} aria-pressed={location === page} onclick={() => show(page)}>
        <Icon name={page === 'Server shares' ? 'server' : page === 'Shared with me' ? 'contacts' : 'folder'} />{page}
      </button>
    {/each}
  </div>
  <div class="browser">
    {#if location === 'Server shares'}
      <ServerShares {directory} />
    {:else}
      <div class="row">
        {#if opened}<button class="amp-btn" disabled={busy} onclick={() => show('Shared with me')}>‹ Back</button>{/if}
        <h3>{opened ? (owner(opened.owner)?.name ?? 'Contact') + '’s folder' : location}</h3>
        {#if location === 'My shared folder'}
          <input type="file" multiple hidden bind:this={picker} onchange={e => {
            const files = Array.from(e.currentTarget.files ?? [])
            e.currentTarget.value = ''
            if (files.length) upload(files)
          }} />
          <button class="amp-btn primary" disabled={busy || !listing} onclick={() => picker?.click()}>
            <span class="up"><Icon name="download" /></span> Upload
          </button>
        {/if}
      </div>
      {#if error}<p role="alert">{error} <button class="amp-btn" disabled={busy} onclick={() => run(load)}>Refresh</button></p>{/if}
      {#if busy}<p role="status">{progress || 'Working…'} <progress aria-label="File operation"></progress></p>{/if}
      {#if location === 'Shared with me' && !opened}
        {#if approved.length}
          <p>Choose a person to open their shared folder.</p>
          <div class="people">
            {#each approved as {link,contact} (link.owner)}
              <button class="person" disabled={busy} onclick={() => show(location,link)}>
                <Icon name="folder" size={44} />
                <strong>{contact.name}</strong>
                {#if contact.uin}<small>#{contact.uin}</small>{/if}
              </button>
            {/each}
          </div>
        {:else if !busy && !error}<p>No contacts have shared folders with you yet.</p>{/if}
      {:else if opened && !owner(opened.owner)}
        <p>Access is no longer available.</p>
      {:else if listing}
        {#if location === 'My shared folder'}
          <p>{(used/1000000).toFixed(2)} of 250 MB used · Hosted on your server</p>
        {/if}
        {#each listing.files as f (f.id)}
          <div class="row item">
            <div><strong>{f.name}</strong><small>{f.size.toLocaleString()} bytes{f.used < f.size ? ' · Upload incomplete' : ''}</small></div>
            {#if f.used === f.size}<button class="amp-btn" disabled={busy} onclick={() => download(f)}><Icon name="download" /> Download</button>{/if}
            {#if !opened}<button class="amp-btn" disabled={busy} onclick={() => change('remove',f.id)}>Remove</button>{/if}
          </div>
        {:else}<p>Folder is empty.</p>{/each}
        {#if !opened}
          {#if peers.length}
            <p>Folder links include future uploads. Files stay until you remove them.</p>
            <div class="row">
              <select class="amp-field" aria-label="Share with contact" disabled={busy} value={target?.id ?? ''} onchange={e => {recipient = e.currentTarget.value; void run(load)}}>
                <option value="">Choose a contact</option>
                {#each peers as p}<option value={p.id}>{p.name}</option>{/each}
              </select>
              <button class="amp-btn" disabled={busy || !target} onclick={() => change(listing?.linked ? 'revoke' : 'share')}>{listing.linked ? 'Revoke link' : 'Send folder link in chat'}</button>
            </div>
          {:else}<p>Add an approved contact to share a link.</p>{/if}
        {/if}
      {/if}
    {/if}
  </div>
</div></div>
<style>
  .layout { display:flex; min-height:0; flex:1; container-type:inline-size; overflow-wrap:anywhere }
  .files { display:flex; min-width:0; min-height:0; flex:1 }
  .browser { flex:1; overflow:auto; min-width:0; min-height:0; padding:14px }
  .locations { display:flex; flex-direction:column; padding:10px; gap:4px; border-right:1px solid var(--amp-line) }
  .locations button,.person { display:flex; gap:9px; align-items:center; color:inherit; font:inherit; font-weight:600; background:none; border:none; cursor:pointer; padding:10px; border-radius:var(--amp-radius-md) }
  .locations button:hover,.locations button[aria-pressed=true],.person:hover { color:var(--amp-accent); background:color-mix(in srgb,var(--amp-accent) 12%,transparent) }
  .people { display:grid; gap:12px; grid-template-columns:repeat(auto-fill,minmax(min(145px,100%),1fr)) }
  .person { flex-direction:column; align-items:flex-start; min-width:0; background:var(--amp-raised); border:1px solid var(--amp-line); padding:16px; text-align:left }
  .person :global(svg) { color:var(--amp-accent) }
  .row { display:flex; flex-wrap:wrap; gap:8px; align-items:center }
  h3,.item div { flex:1; margin:0; min-width:min(120px,100%) }
  .item { border-bottom:1px solid var(--amp-line); padding:12px 0 }
  .up { transform:rotate(180deg); display:inline-flex }
  button,select { min-height:44px; max-width:100% }
  p,small { color:var(--amp-text-soft); display:block; line-height:1.45 }
  small { margin-top:4px }
  @container (max-width: 760px) {
    .files { flex-direction:column }
    .locations { flex-direction:row; border:none; border-bottom:1px solid var(--amp-line); padding:6px; gap:0 }
    .locations button { font-size:14px; flex:1; justify-content:center; padding:4px }
    .locations :global(svg) { display:none }
  }

</style>
