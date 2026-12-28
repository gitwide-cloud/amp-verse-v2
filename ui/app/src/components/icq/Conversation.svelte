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
  let active = true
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
    const id = ++version
    const last = messages.at(-1)?.id ?? 0
    // An unanswered offer can change in place. Refresh from that row.
    const pending = messages.find(m => m.bytes !== null && m.accepted === null)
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

  async function run(op?: 'respond' | 'send' | 'offer', input: object = {}) {
    if (busy || (!op && reading)) return
    if (op) busy = true
    else reading = true
    try {
      if (op) {
        ++version
        await icq(op, input, peer)
        if (op === 'send') draft = ''
        if (op === 'offer') file = undefined
      }
      await refresh(op === 'send' || op === 'offer' || loading)
      error = ''
    } catch (e) { error = errorText(e); loading = false }
    finally { if (op) busy = false; else reading = false }
  }

  onMount(() => {
    void run()
    const timer = setInterval(() => { if (!document.hidden && !error && !busy) void run() }, 4000)
    return () => { active = false; clearInterval(timer); void audio?.close() }
  })
</script>

{#if card === 'Boards'}<p>Server board · All adult profiles can read and post.</p>
{:else if card === 'Files'}<p>File requests for this chat. Only the name and size are shared.</p>
{:else if card === 'Transfers'}<p>Accepted requests for this chat. File delivery isn’t available yet.</p>{/if}
<div class="stream" role="log" aria-label="{card} history" bind:this={stream}>
  {#each rows as m (m.id)}
    <article class={{ self: m.sender === me }}>
      <div class="meta"><strong>{m.name}</strong><small>{time.format(m.created * 1000)}</small></div>
      {#if m.bytes !== null}
        <div class="offer"><Icon name="folder" /> <b>{m.body}</b></div>
        <small>{m.bytes.toLocaleString()} bytes · {m.accepted === null ? 'Awaiting reply' : m.accepted ? 'Accepted' : 'Declined'}</small>
        {#if m.accepted === null && m.sender !== me}
          <div class="actions">
            <button class="amp-btn small primary" disabled={busy} onclick={() => run('respond', { id: m.id, accept: true })}>Accept</button>
            <button class="amp-btn small" disabled={busy} onclick={() => run('respond', { id: m.id, accept: false })}>Decline</button>
          </div>
        {/if}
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
    {#if !error}<p>{loading ? 'Loading…' : files ? 'No file requests here yet.' : 'No messages yet. Start the conversation below.'}</p>{/if}
  {/each}
</div>
{#if error}<p role="alert">{error} <button class="amp-btn small" onclick={() => run()}>Retry</button></p>{/if}
{#if file}
  <div class="compose">
    <p>Request permission to send <strong>{file.name}</strong>? Only the name and size will be sent.</p>
    <button class="amp-btn primary" disabled={busy} onclick={() => file && run('offer', { filename: file.name, bytes: file.size })}>Request</button>
    <button class="amp-btn" disabled={busy} onclick={() => file = undefined}>Cancel</button>
  </div>
{:else if card !== 'Transfers'}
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
