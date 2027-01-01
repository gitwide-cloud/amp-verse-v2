<script lang="ts">
  import { onMount } from 'svelte'
  import ProfilePage from './ProfilePage.svelte'
  import { Dialog, Icon, type IconName } from '@amp/kit'
  import { EngineError } from '../../lib/engine'
  import { contacts, errorText, icq, type Contact, type Directory } from './api'
  import Profiles from './Profiles.svelte'
  let notice = $state('')
  import { countFor } from './unread.svelte'
  import Boards from './Boards.svelte'
  import Conversation from './Conversation.svelte'
  import Files from './Files.svelte'
  import PhotoBooks from './PhotoBooks.svelte'

  import { panels, type Panel, type Preview } from './preview'
  let { directory, disable, preview, cached, save, connectionError, retry }: {
    directory: Directory, disable: () => Promise<void>, preview: boolean, cached?: Preview,
    save: (panel?: Panel, friends?: string[]) => void, connectionError: string, retry: () => void
  } = $props()
  let alive = true
  const me = $derived(directory.me)
  const admin = $derived(me.admin && !me.child)
  const icons = { Contacts: 'contacts', Chats: 'chat', Boards: 'boards', Files: 'folder',
    Transfers: 'download', Accounts: 'contacts', PhotoBooks: 'photos', Settings: 'settings', 'Server Admin': 'server' } as const satisfies Record<string, IconName>
  type Card = keyof typeof icons
  const cards = $derived((Object.keys(icons) as Card[]).filter(c =>
    c === 'Server Admin' ? admin : c !== 'PhotoBooks' || !me.child))
  let opened = $state<Card[]>(['Contacts', 'Chats', 'Boards'])
  let focus = $state<Card>('Contacts')
  let full = $state<Card>()
  let narrow = $state(window.innerWidth <= 1000)
  const visible = $derived(narrow ? [focus] : full ? [full] : opened)
  let more = $state(false)
  let widths = $state<Partial<Record<Card, number>>>({ Chats: 1.65, Boards: 1.25 })
  let drafts = $state<Record<string, string>>({})
  let filter = $state('')
  let friends = $state<Contact[]>([])
  let approvals = $state<{ id: number, peer: string, child: string }[]>([])
  let selected = $state('')
  let error = $state('')
  let busy = $state(false)
  let loading = $state(true)
  let albumVersion = $state(0)
  let confirmOff = $state(false)
  let notify = $state(false)
  const people = $derived([me, ...directory.profiles])
  const person = (id: string) => people.find(p => p.id === id)
  let profileId = $state('')
  const viewing = $derived(person(profileId))
  const other = (c: Contact, id = me.id) => c.sender === id ? c.recipient : c.sender
  const approved = (c: Contact) => c.accepted && person(c.sender) && person(c.recipient)
    && (!person(c.sender)?.child || c.sender_approved) && (!person(c.recipient)?.child || c.recipient_approved)
  const peers = $derived(friends.filter(approved).map(c => person(other(c))!))
  const peer = $derived(peers.find(p => p.id === selected) ?? peers[0])
  let start: Touch | undefined
  let strip: HTMLDivElement
  function swipe(e: TouchEvent) {
    const end = e.changedTouches[0]
    if (!start || !end || !peer) return
    const dx = start.clientX - end.clientX
    if (Math.abs(dx) > 55 && Math.abs(dx) > 2 * Math.abs(start.clientY - end.clientY)) {
      const next = peers[peers.indexOf(peer) + Math.sign(dx)]
      if (next) {
        selected = next.id
        strip?.children[peers.indexOf(next)]?.scrollIntoView({block:'nearest',inline:'nearest'})
      }
    }
    start = undefined
  }
  const pending = $derived(friends.filter(c => !approved(c)).map(c => ({ contact: c, id: other(c) })))
  const available = $derived(directory.profiles.filter(p => !friends.some(c => other(c) === p.id)))
  const matches = (name?: string) => name?.toLowerCase().includes(filter.trim().toLowerCase())

  function open(card: Card, toggle = false) {
    more = false
    focus = card
    if (panels.includes(card as Panel)) save(card as Panel)
    full = (card === 'Accounts' || card === 'Files') && !narrow && !(toggle && opened.includes(card)) ? card : undefined
    if (narrow) return
    if (opened.includes(card)) {
      if (toggle && opened.length > 1) opened = opened.filter(c => c !== card)
    } else {
      // Keep the contact list in reach when changing the third panel.
      opened = opened.length < 3 ? [...opened, card] : [...opened.slice(0, 2), card]
    }
  }
  function resize(a: Card, b: Card, delta: number, width: number) {
    const left = widths[a] ?? 1
    const total = left + (widths[b] ?? 1)
    const min = Math.min(width / 2, 230)
    const size = Math.max(min, Math.min(width - min, width * left / total + delta))
    widths[a] = size * total / width
    widths[b] = total - widths[a]!
  }
  function adjust(el: HTMLButtonElement, a: Card, b: Card, dx: number) {
    resize(a, b, dx, el.previousElementSibling!.clientWidth + el.nextElementSibling!.clientWidth)
  }
  async function update(op?: string, id?: string, child?: string, contact?: number) {
    if (busy) return
    busy = true
    try {
      if (op) await icq(op, { id: contact }, id, child)
      const next = await contacts()
      if (!alive) return
      friends = next
      save(undefined, next.filter(approved).map(c => other(c)))
      const mine = directory.profiles.filter(p => p.mine && p.child)
      approvals = (await Promise.all(mine.map(async p =>
        (await contacts(p.id)).filter(c => !(p.id === c.sender ? c.sender_approved : c.recipient_approved))
          .map(c => ({ id: c.id, child: p.id, peer: other(c, p.id) }))))).flat()
      error = ''
    } catch (e) {
      if (!alive) return
      if (e instanceof EngineError && (e.code === 'denied' || e.missing)) {
        friends = []
        approvals = []
        save(undefined, [])
      }
      error = errorText(e)
    }
    finally { busy = false; loading = false }
  }

  onMount(() => {
    if (location.hash === '#/icq/accounts') open('Accounts')
    else if (cached && cached.panel !== 'Contacts') open(cached.panel)
    if (preview) return
    try { notify = localStorage.getItem('amp.icq.notify') === '1' } catch { /* private mode */ }
    void update()
    const timer = setInterval(() => { if (!document.hidden) void update() }, 10000)
    return () => { alive = false; clearInterval(timer) }
  })
</script>

<svelte:window onhashchange={() => { if (location.hash === '#/icq/accounts') open('Accounts') }} onresize={() => narrow = window.innerWidth <= 1000} />
{#if viewing}
  <Dialog open={true} title={viewing.name + (viewing.uin ? ' · #' + viewing.uin : '')} onclose={() => profileId = ''}>
    {#if peers.some(p => p.id === profileId)}
      <button class="amp-btn small" onclick={() => { selected = profileId; profileId = ''; open('Chats') }}>
        <Icon name="chat" /> Chat with {viewing.name}
      </button>
    {/if}
    {#key viewing.id}<ProfilePage owner={viewing.id} mine={viewing.id === me.id} />{/key}
  </Dialog>
{/if}
<div class="icq">
  {#snippet profileButton(id: string)}
    {#if !preview && person(id)}
      <button class="profile-link" title="View profile" aria-label="View profile for {person(id)?.name}" onclick={() => profileId = id}>
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true">
          <circle cx="12" cy="12" r="10"/><circle cx="12" cy="9" r="3"/><path d="M6.5 18a5.6 5.6 0 0 1 11 0Z"/>
        </svg>
      </button>
    {/if}
  {/snippet}
  <header>
    <Icon name="icq" size={32} stroke={1.6} /><h1>ICQ</h1>
    <a href="#/remote" class="server"><Icon name="server" />{directory.host ? 'This server' : 'Linked server'}</a>
    <button class="name" title="Accounts and linked devices" onclick={() => open('Accounts')}>{me.name}{#if me.uin} #{me.uin}{/if}</button>
    {@render profileButton(me.id)}
    <button class="tool" aria-label="More" aria-expanded={more} onclick={() => more = !more}>•••</button>
    {#if more}
      <div class="more">
        {#each cards.slice(5) as c}
          <button onclick={() => open(c)}><Icon name={icons[c]} />{c}</button>
        {/each}
      </div>
    {/if}
  </header>
  {#if preview}
    <div role="status">{connectionError || 'Refreshing ICQ…'} · Saved view
      {#if connectionError}<button class="amp-btn small" onclick={retry}>Retry</button>{/if}
    </div>
  {/if}
  {#if error}<div role="alert">{error} <button class="amp-btn small" onclick={() => update()}>Try again</button></div>{/if}
  <div class="panes">
    {#each visible as card, i (card)}
      {#if i > 0}
        <button class="grip" aria-label="Resize {visible[i - 1]} and {card}" title="Drag or use left and right arrows"
          onpointerdown={e => e.currentTarget.setPointerCapture(e.pointerId)}
          onpointermove={e => { if (e.currentTarget.hasPointerCapture(e.pointerId)) adjust(e.currentTarget, visible[i - 1], card, e.movementX) }}
          onkeydown={e => { if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') { e.preventDefault(); adjust(e.currentTarget, visible[i - 1], card, e.key === 'ArrowLeft' ? -24 : 24) } }}></button>
      {/if}
      <section ontouchstart={e => { start = card === 'Chats' && e.touches.length === 1 && (e.target as Element).closest('.stream') ? e.touches[0] : undefined }}
        ontouchend={swipe} style:flex-grow={widths[card] ?? 1} aria-label={card}>
        <h2><Icon name={icons[card]} />{card}
          {#if !narrow}
            <button class="tool" aria-label={full ? 'Restore panels' : 'Expand ' + card} onclick={() => full = full ? undefined : card}>{full ? '↙' : '↗'}</button>
            {#if opened.length > 1}<button class="tool" aria-label="Close {card}" onclick={() => open(card, true)}><Icon name="close" /></button>{/if}
          {/if}
        </h2>
        {#if preview || (card === 'Contacts' && loading && cached)}
          <div class="content">
            {#if card === 'Contacts' || card === 'Chats'}
              <input class="amp-field" type="search" aria-label="Search contacts" placeholder="Search contacts" bind:value={filter} />
              <h3>My contacts</h3>
              {#each directory.profiles.filter(p => cached?.friends.includes(p.id) && matches(p.name)) as p}
                <div class="buddy"><span class="avatar">{p.name[0]}</span>{p.name}</div>
              {:else}<p>No saved contacts found.</p>{/each}
            {/if}
            {#if card === 'Accounts' || card === 'Contacts'}
              <h3>On this server</h3>
              {#each people.filter(p => matches(p.name) && (card === 'Accounts' || !cached?.friends.includes(p.id))) as p}
                <div class="buddy"><span class="avatar">{p.name[0]}</span>{p.name}{#if p.uin} #{p.uin}{/if}</div>
              {/each}
            {:else}
              <p>Reconnect to open {card}.</p>
            {/if}
          </div>
        {:else if card === 'Accounts'}
          <div class="content">
            {#if notice}<p role="status">{notice}</p>{/if}
            <Profiles say={text => notice = text} />
          </div>
        {:else if card === 'Contacts'}
          <div class="content">
            <input class="amp-field" type="search" aria-label="Search contacts" placeholder="Search contacts" bind:value={filter} />
            {#if loading}<p role="status">Loading contacts…</p>{/if}
            {#if approvals.length}
              <h3>Parent approval</h3>
              {#each approvals as a}
                <div class="request"><strong>{person(a.child)?.name} and {person(a.peer)?.name}</strong>
                  <button class="amp-btn small" disabled={busy} onclick={() => update('approve', a.peer, a.child, a.id)}>Approve contact</button>
                </div>
              {/each}
            {/if}
            <h3>My contacts · {peers.length}</h3>
            {#each peers.filter(p => matches(p.name) || (p.uin && matches(String(p.uin)))) as p}
              <div class="contact-row">
              <button aria-label="Chat with {p.name}" class={['buddy', { active: peer?.id === p.id }]} onclick={() => { selected = p.id; open('Chats') }}>
                <span class="avatar">{p.name[0]}</span>{p.name}{#if p.uin} #{p.uin}{/if}<Icon name="chat" />
              </button>
              {@render profileButton(p.id)}
              </div>
            {:else}
              {#if !loading}<p>{peers.length ? 'No contacts match.' : 'Invite a profile below to start chatting.'}</p>{/if}
            {/each}
            {#if pending.length}
              <h3>Awaiting authorization</h3>
              {#each pending as { contact: c, id }}
                <div class="request"><strong>{person(id)?.name ?? 'Unavailable profile'}</strong>
                  {#if c.accepted}<small>Waiting for parent approval</small>
                  {:else if c.sender === me.id}<small>Request sent</small>
                  {:else}<button class="amp-btn small primary" disabled={busy} onclick={() => update('accept', id)}>Accept</button>{/if}
                  <button class="amp-btn small" disabled={busy} onclick={() => update('decline', id)}>{c.sender === me.id ? 'Cancel' : 'Decline'}</button>
                  {@render profileButton(id)}
                </div>
              {/each}
            {/if}
            <h3>On this server</h3>
            {#each available.filter(p => matches(p.name) || (p.uin && matches(String(p.uin)))) as p}
              <div class="buddy"><span class="avatar">{p.name[0]}</span>{p.name}{#if p.uin} #{p.uin}{/if}
                <button class="amp-btn small" aria-label="Invite {p.name}" disabled={busy} onclick={() => update('request', p.id)}>Invite</button>
                {@render profileButton(p.id)}
              </div>
            {:else}<p>No other profiles found.</p>{/each}
          </div>
        {:else if card === 'Settings'}
          <div class="content">
            <h3>Chat notifications</h3>
            <label><input type="checkbox" checked={notify} onchange={e => {
              notify = e.currentTarget.checked
              try { localStorage.setItem('amp.icq.notify', notify ? '1' : '0') } catch { /* private mode */ }
            }} /> Play a sound for new messages in open chats</label>
            <h3>Account</h3><button class="amp-btn" onclick={() => open('Accounts')}>Manage accounts</button>
          </div>
        {:else if card === 'PhotoBooks' || card === 'Server Admin'}
          <div class="content">
            {#key card === 'PhotoBooks' ? albumVersion : 0}
              <PhotoBooks {directory} configure={card === 'Server Admin'} changed={() => albumVersion++} />
            {/key}
            {#if card === 'Server Admin' && directory.host}
              <h3>Server access</h3>
              {#if confirmOff}
                <p>Stop ICQ for everyone on this server? Saved messages will stay here.</p>
                <button class="amp-btn danger" onclick={disable}>Turn off for everyone</button>
                <button class="amp-btn" onclick={() => confirmOff = false}>Cancel</button>
              {:else}<button class="amp-btn" onclick={() => confirmOff = true}>Disable ICQ…</button>{/if}
            {/if}
          </div>
        {:else if card === 'Files'}
          <Files {directory} {peers} />
        {:else if card === 'Boards'}
          <Boards {directory} bind:drafts />
        {:else if !peer}
          <div class="content"><p>Choose an approved contact to {card === 'Chats' ? 'chat' : 'view file requests'}.</p>
            <button class="amp-btn" onclick={() => open('Contacts')}>Open contacts</button>
          </div>
        {:else}
          {#if card === 'Chats'}
            <div class="chat-strip" bind:this={strip} role="group" aria-label="Conversations">
              {#each peers as p (p.id)}
                {@const count = countFor(p.id)}
                <button title={p.name} aria-label="{p.name}, {count} unread" aria-pressed={peer.id === p.id} onclick={() => selected = p.id}>
                  <span class="avatar">{Array.from(p.name)[0]?.toUpperCase()}
                    {#if count}<b>{count > 99 ? '99+' : count}</b>{/if}
                  </span>
                  <small>{p.name}</small>
                </button>
              {/each}
            </div>
          {:else}
            <select class="amp-field" aria-label="{card} contact" value={peer.id} onchange={e => selected = e.currentTarget.value}>
              {#each peers as p}<option value={p.id}>{p.name}</option>{/each}
            </select>
          {/if}
          {#key peer.id}
            <Conversation bind:draft={drafts['dm:' + peer.id]} {card} {notify} me={me.id} peer={peer.id} />
          {/key}
        {/if}
      </section>
    {/each}
  </div>
  <nav aria-label="ICQ panels">
    {#each cards.slice(0, narrow ? 5 : cards.length) as card}
      <button aria-pressed={visible.includes(card)} onclick={() => open(card, true)}>
        <Icon name={icons[card]} size={20} />{card}
      </button>
    {/each}
  </nav>
</div>

<style>
  .chat-strip { display:flex; flex:none; gap:4px; overflow-x:auto; padding:6px 8px; scrollbar-width:thin; touch-action:pan-x }
  .chat-strip button { flex:0 0 62px; min-width:0; padding:3px; background:transparent; border:0; color:inherit; cursor:pointer }
  .chat-strip .avatar { position:relative; margin:auto }
  .chat-strip [aria-pressed=true] .avatar { outline:2px solid var(--amp-accent); outline-offset:2px }
  .chat-strip small { display:block; margin-top:5px; overflow:hidden; white-space:nowrap; text-overflow:ellipsis }
  .chat-strip b { position:absolute; right:-8px; top:-6px; background:var(--amp-accent); color:var(--amp-on-accent); min-width:17px; border-radius:12px; font:700 11px/17px system-ui }

  /* The stage wraps scenes. Bound long histories to one screen so the history scrolls inside it. */
  .icq { width: 100%; height: 100%; box-sizing: border-box; min-width: 0; min-height: 0; display: flex; flex-direction: column; padding: 10px 20px 12px; gap: 12px; overflow: hidden; }
  header, h2, .buddy, nav, .server, button { display: flex; align-items: center; gap: 8px; }
  header { position: relative; }
  button { color: inherit; background: none; border: 0; font: inherit; cursor: pointer; justify-content: center; }
  a, header > :global(svg), h2 > :global(svg), .active, button[aria-pressed=true], button:hover:not(.primary) { color: var(--amp-accent); }
  h1, h2, h3, p { margin: 0; }
  h1 { font-size: 27px; letter-spacing: -.03em; }
  h2 { font-size: 17px; padding: 10px 12px; min-height: 54px; border-bottom: 1px solid var(--amp-line); }
  h3 { color: var(--amp-text-muted); text-transform: uppercase; letter-spacing: .08em; font-size: 12px; margin: 20px 0 8px; }
  .name, h2 button:first-of-type, .buddy > :last-child { margin-left: auto; }
  .name { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .tool { width: 32px; height: 32px; border-radius: var(--amp-radius-sm); }
  .tool:hover, .buddy:hover, .active, button[aria-pressed=true] { background: color-mix(in srgb, var(--amp-accent) 12%, transparent); }
  .server { border: 1px solid var(--amp-line); color: var(--amp-text-soft); font-size: 13px; text-decoration: none; border-radius: var(--amp-radius-sm); padding: 8px 10px; }
  .more { position: absolute; top: 100%; right: 0; background: var(--amp-raised); border-radius: var(--amp-radius-md); box-shadow: var(--amp-shadow-menu); padding: 8px; z-index: 2; }
  .more button { width: 100%; justify-content: flex-start; padding: 12px; }
  .panes { display: flex; min-height: 0; flex: 1; }
  section { flex: 1 1 0; display: flex; flex-direction: column; min-width: 0; overflow: hidden; background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-md); }
  section > select { width: calc(100% - 24px); margin: 12px 12px 0; flex: none; }
  .grip { width: 14px; padding: 0; cursor: col-resize; touch-action: none; }
  .grip::before { content: ''; height: 36px; width: 3px; border-radius: 4px; background: var(--amp-border); }
  .grip:is(:hover,:focus-visible)::before { background: var(--amp-accent); }
  .content { padding: 14px; min-height: 0; overflow: auto; overflow-wrap: anywhere; }
  .content > input { width: 100%; }
  .contact-row { display:flex; align-items:center }
  .contact-row .buddy { min-width:0; overflow-wrap:anywhere }
  button.profile-link { flex:none; width:40px; height:40px; padding:0; color:var(--amp-accent); border-radius:50% }
  .profile-link:hover, .profile-link:focus-visible { background:color-mix(in srgb,var(--amp-accent) 14%,transparent) }
  .buddy { width: 100%; padding: 8px; border-radius: var(--amp-radius-sm); font-weight: 600; text-align: left; }
  .buddy > :global(svg) { flex: none; margin-left: auto; }
  button.buddy { justify-content: flex-start; }
  .avatar { display: grid; place-items: center; width: 34px; height: 34px; flex: none; background: var(--amp-raised); color: var(--amp-accent); border: 1px solid var(--amp-line); border-radius: 50%; }
  p, small { color: var(--amp-text-soft); line-height: 1.45; }
  p { margin-bottom: 12px; }
  .request { padding: 12px; display: flex; gap: 8px; align-items: center; flex-wrap: wrap; background: var(--amp-raised); border-radius: var(--amp-radius-sm); margin: 6px 0; }
  .request strong { width: 100%; }
  nav { justify-content: center; gap: 4px; color: var(--amp-text-soft); background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-md); }
  nav button { padding: 8px; min-height: 48px; font-size: 13px; font-weight: 600; border-radius: var(--amp-radius-sm); }
  @media (max-width: 1350px) { nav button { flex-direction: column; gap: 4px; } }
  @media (max-width: 720px) {
    .icq { padding: 4px 8px 8px; gap: 4px; }
    .icq button { min-height: 48px; }
    .tool { width: 48px; }
    h1 { font-size: 21px; }
    h2 { min-height: 44px; padding: 8px 12px; }
    .server { font-size: 12px; min-height: 44px; padding: 6px; }
    nav { position: fixed; bottom: 0; left: 0; right: 0; height: calc(60px + var(--amp-safe-bottom)); padding-bottom: var(--amp-safe-bottom); border-radius: 0; gap: 0; }
    nav button { flex: 1 1 0; padding: 4px 0; font-size: clamp(10px, 3vw, 13px); }
  }
  @media (max-height: 500px) { .icq { overflow-y: auto; } .panes { min-height: 240px; } }
</style>
