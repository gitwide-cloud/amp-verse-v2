<script lang="ts">
  import { readShare, type Share } from './share'
  import { player } from '../../lib/player.svelte'
  import { call } from '../../lib/engine'
  async function playShare(item: Share, sender: string) {
    error = ''
    try {
      if (item.kind === 'book') await call('bookshelf','play',{id:item.id,from_server:true})
      if (item.kind === 'list') await player.playList({id:item.id,as_profile:sender})
    } catch(e) { error = errorText(e) }
  }
  import { onMount, tick } from 'svelte'
  import { Icon } from '@amp/kit'
  import { errorText, icq, type Message } from './api'

  let { card, me, peer, notify, draft = $bindable() }: {
    card: 'Chats' | 'Boards' | 'Files' | 'Transfers', me: string, peer?: string,
    notify: boolean, draft?: string
  } = $props()
  let messages = $state<Message[]>([])
  let picker = $state<HTMLInputElement>()
  let stream: HTMLDivElement
  let busy = $state(false)
  let loading = $state(true)
  let error = $state('')
  let file = $state<File>()
  type Hosted = { id:number, name:string, size:number, used:number }
  type Listing = { files: Hosted[], linked:boolean }
  let mine = $state<Listing>()
  let shared = $state<Record<number,Hosted[]>>({})
  let now = $state(Date.now())
  function remaining(m:Message) {
    const ms = (m.created + 259200)*1000 - now
    if (ms <= 0 || m.transfer === 'expired') return 'Expired'
    return ms > 86400000 ? Math.ceil(ms/86400000)+' days until deletion' : ms > 3600000 ? Math.ceil(ms/3600000)+' hours until deletion' : Math.ceil(ms/60000)+' min until deletion'
  }
  async function folder(action:string, id?:number, selected?:File) {
    if (busy) return
    busy = true
    try {
      if (action === 'open' && id) {
        delete shared[id]
        shared[id] = (await icq<Listing>('folder',{action,link:id},peer)).files
      } else {
        if (selected) {
          const result = await icq<{id:number}>('folder',{action:'create',name:selected.name,size:selected.size})
          await sendFile(result.id,selected,undefined)
        } else if(action !== 'list') await icq('folder',{action,id},peer)
        mine = await icq<Listing>('folder',{action:'list'},peer)
        if(action === 'share') await refresh(true)
      }
      error = ''
    } catch(e) {
      error = errorText(e)
      mine = await icq<Listing>('folder',{action:'list'},peer).catch(()=>undefined)
    } finally { busy = false; progress = '' }
  }
  let receipts = $state<Record<number,string>>({})
  let progress = $state('')
  let active = true
  async function sendFile(id: number, selected: File, target: string | undefined) {
    let at = 0
    do {
      const block = new Uint8Array(await selected.slice(at,at + 24576).arrayBuffer())
      const data = btoa(String.fromCharCode(...block))
      const result = await icq<{next:number}>(target ? 'upload' : 'folder',{ action:'write', id, at, data },target)
      if (result.next !== at + block.length) throw new Error('Upload interrupted.')
      at = result.next
      progress = 'Sending ' + Math.round(100 * at / (selected.size || 1)) + '%'
    } while (at < selected.size)
  }

  async function download(m: Pick<Message,"bytes"|"id"|"body">,link?:number) {
    if (busy || !peer || m.bytes === null) return
    busy = true
    const target = peer
    try {
      const chunks: BlobPart[] = []
      let at = 0
      let receipt = ''
      do {
        const result = await icq<{data:string,receipt?:string}>(link ? 'folder' : 'download',{action:'read', link,id:m.id,at},target)
        const bytes = Uint8Array.from(atob(result.data), c => c.charCodeAt(0))
        if (bytes.length !== Math.min(24576,m.bytes-at)) throw new Error('Incomplete file. Try downloading again.')
        chunks.push(bytes.buffer)
        at += bytes.length
        receipt = result.receipt || ''
        progress = 'Downloading ' + Math.round(100 * at / (m.bytes || 1)) + '%'
      } while (at < m.bytes)
      if ((!receipt && !link) || !active || peer !== target) return
      const anchor = document.createElement('a')
      anchor.href = URL.createObjectURL(new Blob(chunks,{ type:'application/octet-stream' }))
      anchor.download = m.body
      anchor.click()
      setTimeout(() => URL.revokeObjectURL(anchor.href),60000)
      if (!link) receipts[m.id] = receipt
      error = ''
    } catch(e) { error = errorText(e) }
    finally { busy = false; progress = '' }
  }
  let version = 0
  let reading = false
  let audio: AudioContext | undefined
  const files = $derived(card === 'Files' || card === 'Transfers')
  const rows = $derived(messages.filter(m => !files || (m.bytes !== null && (card !== 'Transfers' || m.accepted === true))))
  const time = new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'short' })

  function chime() {
    try {
      audio ??= new AudioContext()
      const note = audio.createOscillator()
      const volume = audio.createGain()
      const now = audio.currentTime
      note.frequency.value = 590
      note.frequency.setValueAtTime(830, now + .08)
      volume.gain.value = .08
      volume.gain.exponentialRampToValueAtTime(.001, now + .28)
      note.connect(volume).connect(audio.destination)
      note.start()
      note.stop(now + .3)
    } catch { /* Audio may require a user gesture. */ }
  }

  async function refresh(scroll = false) {
    if (!peer && card === 'Files') { loading = false; return }
    const id = ++version
    const last = messages.at(-1)?.id ?? 0
    // An unanswered offer can change in place. Refresh from that row.
    const pending = messages.find(m => m.bytes !== null && m.accepted !== false && m.transfer !== 'delivered' && m.transfer !== 'expired')
    let after = pending ? pending.id - 1 : last
    const next = pending ? messages.filter(m => m.id <= after) : [...messages]
    while (active) {
      const page = await icq<{ messages: Message[] }>('history', { after, board: !peer }, peer)
      if (!active || id !== version) return
      next.push(...page.messages)
      if (page.messages.length < 50) break
      after = next.at(-1)!.id
    }
    if (!active || id !== version) return
    if (!loading && notify && !files && next.some(m => m.id > last && m.sender !== me)) chime()
    const atEnd = stream.scrollTop + stream.clientHeight >= stream.scrollHeight - 48
    messages = next
    loading = false
    await tick()
    if (active && (scroll || atEnd)) stream.scrollTop = stream.scrollHeight
  }

  async function run(op?: 'respond' | 'send' | 'offer' | 'received', input: object = {}) {
    if (busy || (!op && reading)) return
    if (op) busy = true
    else reading = true
    try {
      if (op) {
        ++version
        const selected = file
        const target = peer
        const result = await icq<{id:number}>(op, input, target)
        if (op === 'offer' && selected && target) await sendFile(result.id,selected,target)
        if (op === 'send') draft = ''
        if (op === 'offer') file = undefined
      }
      await refresh(op === 'send' || op === 'offer' || loading)
      error = ''
    } catch (e) { error = errorText(e); loading = false }
    finally { progress = ''; if (op) busy = false; else reading = false }
  }

  onMount(() => {
    if (card === 'Files') void folder('list').then(()=>run())
    else void run()
    const timer = setInterval(() => { now = Date.now(); if (!document.hidden && !error && !busy) void run() }, 4000)
    return () => { active = false; clearInterval(timer); void audio?.close() }
  })
</script>

{#if card === 'Boards'}<p>Server board · All adult profiles can read and post.</p>
{:else if card === 'Files'}<p>File requests for this chat. Only the selected file is shared.</p>
{:else if card === 'Transfers'}<p>Confirm only after the download has saved. Confirmation removes the temporary server copy.</p>{/if}
{#if card === 'Files' && mine}
  <details open>
    <summary>My shared folder · {(mine.files.reduce((n,f)=>n+f.size,0)/1000000).toFixed(2)} of 250 MB</summary>
    <p>Links include all files here, including future uploads. Files stay until you remove them.</p>
    <input aria-label="Upload to shared folder" type="file" disabled={busy} onchange={e=>{const f=e.currentTarget.files?.[0]; if(f) void folder('create',undefined,f); e.currentTarget.value=''}}/>
    {#each mine.files as f}
      <p>{f.name} {f.used < f.size ? '(incomplete)' : ''}
        <button class="amp-btn small" disabled={busy} onclick={()=>folder('remove',f.id)}>Remove</button>
      </p>
    {/each}
    {#if peer}
      <button class="amp-btn" disabled={busy} onclick={()=>folder(mine?.linked ? 'revoke':'share')}>{mine.linked ? 'Revoke this contact’s link' : 'Send folder link in this chat'}</button>
    {:else}<p>Add an approved contact to share a link.</p>{/if}
  </details>
{/if}
{#if progress}<p role="status">{progress}</p>{/if}
<div class="stream" role="log" aria-label="{card} history" bind:this={stream}>
  {#each rows as m (m.id)}
    <article class={{ self: m.sender === me }}>
      <div class="meta"><strong>{m.name}</strong><small>{time.format(m.created * 1000)}</small></div>
      {#if m.bytes !== null}
        <div class="offer"><Icon name="folder" /> <b>{m.body}</b></div>
        <small>{m.bytes.toLocaleString()} bytes · {m.accepted === null ? 'Awaiting reply' : m.accepted ? 'Accepted' : 'Declined'}</small>
        {#if m.accepted !== false && m.transfer !== 'delivered'}<small>{remaining(m)}</small>{/if}
        {#if m.transfer === 'delivered'}
          <small>Download confirmed · Server copy deleted</small>
        {:else if m.accepted === true && m.sender !== me && m.transfer === 'ready'}
          <button class="amp-btn small" disabled={busy} onclick={() => download(m)}>Download</button>
          {#if receipts[m.id]}
            <button class="amp-btn small" disabled={busy} onclick={() => run('received',{id:m.id,receipt:receipts[m.id]})}>I saved it · Delete server copy</button>
          {/if}
        {:else if m.transfer === 'uploading'}
          <small>Upload incomplete</small>
        {/if}
        {#if m.accepted === null && m.sender !== me && m.transfer !== 'expired'}
          <div class="actions">
            <button class="amp-btn small primary" disabled={busy} onclick={() => run('respond', { id: m.id, accept: true })}>Accept</button>
            <button class="amp-btn small" disabled={busy} onclick={() => run('respond', { id: m.id, accept: false })}>Decline</button>
          </div>
        {/if}
      {:else if m.folder && m.sender !== me}
        <button class="amp-btn small" disabled={busy} onclick={()=>folder('open',m.id)}>Open shared folder</button>
        {#each shared[m.id] ?? [] as f}
          <button class="amp-btn small" disabled={busy} onclick={()=>download({id:f.id,bytes:f.size,body:f.name},m.id)}>Download {f.name}</button>
        {/each}
        {#if shared[m.id]?.length === 0}<small>Folder is empty</small>{/if}
      {:else}
        {@const item = peer ? readShare(m.body) : undefined}
        {#if item}
          <strong>{item.title}</strong>
          {#if item.kind === 'note'}<div class="body">{item.text}</div>
          {:else}<button class="amp-btn small" onclick={() => playShare(item, m.sender)}>Play {item.kind}</button>{/if}
        {:else}<div class="body">{m.body}</div>{/if}
      {/if}
    </article>
  {:else}
    {#if !error && (peer || card === 'Boards')}<p>{loading ? 'Loading…' : files ? 'No file requests here yet.' : 'No messages yet. Start the conversation below.'}</p>{/if}
  {/each}
</div>
{#if error}<p role="alert">{error} <button class="amp-btn small" onclick={() => run()}>Retry</button></p>{/if}
{#if file}
  <div class="compose">
    <p>Request permission to send <strong>{file.name}</strong>? Only this file will be uploaded. It expires in three days or when the recipient confirms saving it. The recipient must accept before downloading. Maximum 256 MiB.</p>
    <button class="amp-btn primary" disabled={busy || file.size > 256 * 1024 * 1024} onclick={() => file && run('offer', { filename: file.name, bytes: file.size })}>Request</button>
    <button class="amp-btn" disabled={busy} onclick={() => file = undefined}>Cancel</button>
  </div>
{:else if card !== 'Transfers' && (peer || card === 'Boards')}
  <form class="compose" onsubmit={e => { e.preventDefault(); if (!files && draft?.trim()) void run('send', { text: draft, board: !peer }) }}>
    {#if peer}
      <input type="file" hidden bind:this={picker} onchange={e => { file = e.currentTarget.files?.[0]; e.currentTarget.value = '' }} />
      <button class="amp-btn" type="button" aria-label="Offer a file" title="Offer a file" disabled={busy} onclick={() => picker?.click()}>
        <Icon name="folder" />{files ? 'Offer a file' : ''}
      </button>
    {/if}
    {#if !files}
      <input class="amp-field" aria-label={peer ? 'Private message' : 'Board post'} placeholder={peer ? 'Write a message…' : 'Post to the board…'} bind:value={draft} disabled={busy} />
      <button class="amp-btn primary" aria-label={peer ? 'Send message' : 'Post'} disabled={!draft?.trim() || busy}>➤</button>
    {/if}
  </form>
{/if}

<style>
  .stream { overflow: auto; padding: 14px; flex: 1; min-height: 0; }
  p { margin: 12px; color: var(--amp-text-soft); font-size: 14px; line-height: 1.45; overflow-wrap: anywhere; }
  article { margin-bottom: 12px; padding: 10px 12px; max-width: 90%; width: fit-content; border-radius: var(--amp-radius-md) var(--amp-radius-md) var(--amp-radius-md) 2px; background: var(--amp-raised); overflow-wrap: anywhere; }
  article.self { margin-left: auto; background: color-mix(in srgb, var(--amp-accent) 14%, var(--amp-panel)); border-radius: var(--amp-radius-md) var(--amp-radius-md) 2px var(--amp-radius-md); }
  .body { line-height: 1.45; white-space: pre-wrap; }
  .meta, .offer, .actions, .compose { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .meta { justify-content: space-between; font-size: 14px; margin-bottom: 6px; }
  small { color: var(--amp-text-soft); }
  .actions { margin-top: 8px; }
  .compose { padding: 12px; border-top: 1px solid var(--amp-line); }
  .compose p { margin: 0; width: 100%; }
  .compose button { padding: 0 12px; }
  .compose .amp-field { min-width: 0; flex: 1; }
  @media (max-width: 720px) { button, .amp-field { min-height: 48px; min-width: 48px; } }
</style>
