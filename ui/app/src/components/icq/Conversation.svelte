<script lang="ts">
  import { saveRadio } from '../../lib/radio.svelte'
  async function copyRadio(item:Share){
    if(!item.radio)return
    try{
      const id=await saveRadio('',item.title,{...item.radio,feedback:[]})
      location.hash='/library/stations/'+encodeURIComponent(id)
    }catch(e){error=errorText(e)}
  }
  import { readShare, type Share } from './share'
  import { player } from '../../lib/player.svelte'
  import { call } from '../../lib/engine'
  async function playShare(item: Share, sender: string) {
    error = ''
    try {
      if (item.kind === 'book') await call('bookshelf','play',{id:item.id,from_server:true})
      if (item.kind === 'list') await player.playList({id:item.id,as_profile:item.owner ?? sender})
    } catch(e) { error = errorText(e) }
  }
  import { onMount, tick } from 'svelte'
  import { downloadFile, sendFile } from './transfer'
  import { Icon } from '@amp/kit'
  import { refreshCounts } from './unread.svelte'
  import { errorText, icq, type Message } from './api'

  let { card, me, peer, notify, draft = $bindable() }: {
    card: 'Chats' | 'Boards' | 'Transfers', me: string, peer?: string,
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
  let shared = $state<Record<number,Hosted[]>>({})
  let now = $state(Date.now())
  function remaining(m:Message) {
    const ms = (m.created + 259200)*1000 - now
    if (ms <= 0 || m.transfer === 'expired') return 'Expired'
    return ms > 86400000 ? Math.ceil(ms/86400000)+' days until deletion' : ms > 3600000 ? Math.ceil(ms/3600000)+' hours until deletion' : Math.ceil(ms/60000)+' min until deletion'
  }
  async function openFolder(id:number) {
    if (busy) return
    busy = true
    try {
      delete shared[id]
      shared[id] = (await icq<Listing>('folder',{action:'open',link:id},peer)).files
      error = ''
    } catch(e) { error = errorText(e) }
    finally { busy = false }
  }
  let receipts = $state<Record<number,string>>({})
  let progress = $state('')
  let active = true
  async function download(m: Pick<Message,"bytes"|"id"|"body">,link?:number) {
    if (busy || !peer || m.bytes === null) return
    busy = true
    const target = peer
    try {
      const receipt = await downloadFile({ ...m, bytes: m.bytes }, target, link !== undefined, link, text => progress = text, () => active && peer === target)
      if (!receipt) return
      if (!link) receipts[m.id] = receipt
      error = ''
    } catch(e) { error = errorText(e) }
    finally { busy = false; progress = '' }
  }
  let version = 0
  let reading = false
  let audio: HTMLAudioElement | undefined
  const files = $derived(card === 'Transfers')
  const rows = $derived(messages.filter(m => !files || m.bytes !== null))
  const time = new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'short' })

  async function refresh(scroll = false) {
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
    if (!loading && notify && !files) {
      const incoming = next.filter(m => m.id > last && m.sender !== me)
      if (incoming.length) {
        const sound = incoming.some(m => m.bytes !== null) ? 'icq-incoming-file'
          : peer ? 'oh-oh-icq-sound' : 'icq-incoming-notification'
        audio?.pause()
        audio = new Audio('./icq/' + sound + '.mp3')
        void audio.play().catch(() => { /* Playback can require a gesture. */ })
      }
    }
    const atEnd = stream.scrollTop + stream.clientHeight >= stream.scrollHeight - 48
    messages = next
    loading = false
    await tick()
    if (active && (scroll || atEnd)) stream.scrollTop = stream.scrollHeight
    if (active) markVisible()
  }

  let seen = 0
  function markVisible() {
    const last = messages.at(-1)?.id ?? 0
    if (files || document.hidden || !stream?.clientHeight || last <= seen ||
        stream.scrollTop + stream.clientHeight < stream.scrollHeight - 8) return
    seen = last
    void icq('history', { after:last, seen:last, board:!peer }, peer)
      .then(refreshCounts).catch(() => { if (seen === last) seen = 0 })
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
        if (op === 'offer' && selected && target) await sendFile(result.id,selected,target,text => progress = text)
        if (op === 'send') draft = ''
        if (op === 'offer') file = undefined
      }
      await refresh(op === 'send' || op === 'offer' || loading)
      error = ''
    } catch (e) { error = errorText(e); loading = false }
    finally { progress = ''; if (op) busy = false; else reading = false }
  }

  onMount(() => {
    void run()
    const timer = setInterval(() => { now = Date.now(); if (!document.hidden && !error && !busy) void run() }, 4000)
    return () => { active = false; clearInterval(timer); audio?.pause() }
  })
</script>

{#if card === 'Boards'}<p>Public board · All paired profiles can read and post.</p>
{:else if card === 'Transfers'}<p>Confirm only after the download has saved. Confirmation removes the temporary server copy.</p>{/if}
{#if progress}<p role="status">{progress}</p>{/if}
<div class="stream" onscroll={markVisible} role="log" aria-label="{card} history" bind:this={stream}>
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
        <button class="amp-btn small" disabled={busy} onclick={()=>openFolder(m.id)}>Open shared folder</button>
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
          {#if item.kind==='list' && item.radio}<button class="amp-btn small" onclick={()=>copyRadio(item)}>Copy station settings</button>{/if}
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
{:else if peer || card === 'Boards'}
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
  form.compose { flex:none; flex-wrap:nowrap; }
  .compose p { margin: 0; width: 100%; }
  .compose button { padding: 0 12px; }
  .compose .amp-field { min-width: 0; flex: 1; }
  @media (max-width: 720px) { button, .amp-field { min-height: 48px; min-width: 48px; } }
</style>
