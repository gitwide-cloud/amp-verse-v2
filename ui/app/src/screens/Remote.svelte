<script lang="ts">
  // Remote: a party session guests join from their phones (QR code), what they're allowed to do,
  // their requests, and a password for controlling AMP Verse from other devices on your network.
  import { onMount } from 'svelte'
  import { Pill } from '@amp/kit'
  import type { Link, Switches, Waiting } from '@amp/api/remote'
  import type { Song } from '@amp/api/library'
  import Toggle from '../components/Toggle.svelte'
  import { call } from '../lib/engine'
  import qrcode from 'qrcode-generator'

  interface Action { guest: string, command: string, item: string | null }
  interface Guests { guests: string[], waiting: Waiting[], pending: Record<string, Action>, blocked: string[] }

  const SWITCHES: { id: keyof Switches, name: string, about: string }[] = [
    { id: 'request', name: 'Request songs', about: 'Guests search your library and ask for a song.' },
    { id: 'see_playlists', name: 'See playlists', about: 'Guests can browse your playlists.' },
    { id: 'switch_playlist', name: 'Switch the playlist', about: 'Guests can change which playlist is playing.' },
    { id: 'play_next', name: 'Put a song next', about: 'A guest\'s pick plays after the current song.' },
    { id: 'play_now', name: 'Play a song now', about: 'A guest\'s pick starts right away.' },
    { id: 'skip', name: 'Skip songs', about: 'Guests can skip what\'s playing.' },
    { id: 'approve_first', name: 'Ask me first', about: 'Nothing guests ask for happens until you approve it here.' },
  ]
  const DEFAULTS: Switches = { request: true, see_playlists: true, switch_playlist: false, play_next: false, play_now: false, skip: false, approve_first: true }
  const KEY = 'amp.remote.switches'
  function stored(): Switches { try { return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(KEY) ?? '{}') } } catch { return { ...DEFAULTS } } }

  let switches: Switches = $state(stored())
  let link: Link | null = $state(null)
  let phase: 'loading' | 'ready' = $state('loading')
  let view: Guests = $state({ guests: [], waiting: [], pending: {}, blocked: [] })
  let titles: Record<string, string> = $state({})
  let note = $state('')
  let busy = $state(false)
  let copied = $state(false)
  let pw1 = $state('')
  let pw2 = $state('')
  let controlNote = $state('')

  // Drawn here from the join address: the engine's qr.svg lives on the guest server's port,
  // which this page's content security policy doesn't load images from.
  const qr = $derived.by(() => {
    if (!link) return ''
    const q = qrcode(0, 'M'); q.addData(link.url); q.make()
    return q.createDataURL(6, 2)
  })

  async function refresh() {
    try { link = await call<Link>('remote', 'session_link') } catch { link = null }
    phase = 'ready'
    if (link) await poll()
  }
  async function poll() {
    try {
      view = await call<Guests>('remote', 'guests')
      for (const w of view.waiting) if (!titles[w.song]) lookup(w.song)
      for (const a of Object.values(view.pending)) if (a.item && !titles[a.item]) lookup(a.item)
    } catch { /* session ended elsewhere */ link = null }
  }
  function lookup(id: string) {
    titles[id] = '…'
    call<Song>('library', 'song', { id }).then(s => (titles[id] = `${s.tags.title || s.title}${s.tags.artist ? ` – ${s.tags.artist}` : ''}`)).catch(() => (titles[id] = id))
  }
  onMount(() => {
    refresh()
    // Remote has no announcements yet, so ask every 2 seconds while a session runs.
    const t = setInterval(() => { if (link) poll() }, 2000)
    return () => clearInterval(t)
  })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }
  async function act(job: () => Promise<unknown>, fail: string) {
    try { await job(); return true } catch { say(fail); return false } finally { poll() }
  }

  async function startSession() {
    busy = true
    try { link = await call<Link>('remote', 'session_start', { switches }); await poll() }
    catch { say('Couldn\'t start the party session. Check that this computer is on your network.') }
    busy = false
  }
  async function stopSession() {
    if (await act(() => call('remote', 'session_stop'), 'Couldn\'t end the session.')) { link = null; view = { guests: [], waiting: [], pending: {}, blocked: [] } }
  }
  async function setSwitch(id: keyof Switches, on: boolean) {
    switches = { ...switches, [id]: on }
    try { localStorage.setItem(KEY, JSON.stringify(switches)) } catch { /* private mode */ }
    if (link) await act(() => call('remote', 'session_set', { switches }), 'Couldn\'t change that for this session.')
  }
  async function copy() {
    if (!link) return
    try { await navigator.clipboard.writeText(link.url); copied = true; setTimeout(() => (copied = false), 1500) }
    catch { say('Couldn\'t copy. Select the address and copy it yourself.') }
  }
  const what = (a: Action) => {
    const song = a.item ? `“${titles[a.item] ?? a.item}”` : ''
    switch (a.command) {
      case 'request': return `requests ${song}`
      case 'play_next': return `wants ${song} next`
      case 'play_now': return `wants ${song} now`
      case 'skip': return 'wants to skip this song'
      case 'switch_playlist': return 'wants to switch the playlist'
      default: return `asks: ${a.command}${song ? ` ${song}` : ''}`
    }
  }

  const pwProblem = $derived(!pw1 ? '' : pw1.length < 12 ? 'Use at least 12 characters.' : pw2 && pw1 !== pw2 ? 'The two passwords don\'t match.' : '')
  async function setControl() {
    if (pwProblem || pw1 !== pw2) return
    try { await call('remote', 'enable_control', { password: pw1 }); controlNote = 'Control from other devices is on. They\'ll ask for this password.'; pw1 = ''; pw2 = '' }
    catch { controlNote = 'Couldn\'t save the password.' }
  }
  async function offControl() {
    try { await call('remote', 'disable_control'); controlNote = 'Control from other devices is off.' } catch { controlNote = 'Couldn\'t turn it off.' }
  }
</script>

<div class="remote">
  {#if note}<p class="note" role="status">{note}</p>{/if}

  <section class="panel" aria-labelledby="party">
    <header>
      <h2 id="party">Party session</h2>
      {#if link}<Pill tone="ok">On · {view.guests.length} {view.guests.length === 1 ? 'guest' : 'guests'}</Pill>{:else if phase === 'ready'}<Pill>Off</Pill>{/if}
      <span class="grow"></span>
      {#if link}<button class="amp-btn" onclick={stopSession}>End session</button>
      {:else}<button class="amp-btn primary" disabled={busy || phase === 'loading'} onclick={startSession}>{busy ? 'Starting…' : 'Start party session'}</button>{/if}
    </header>
    {#if link}
      <div class="join">
        <img src={qr} alt="QR code to join the party session" width="168" height="168" />
        <div class="how">
          <b>Guests scan this with their phone camera</b>
          <span>or open this address on the same network:</span>
          <div class="url"><code>{link.url}</code><button class="amp-btn small" onclick={copy}>{copied ? 'Copied' : 'Copy'}</button></div>
          <span class="fine">Guests don't need an account. The link stops working when you end the session.</span>
          {#if (link as Link & { local_only?: boolean }).local_only}<span class="warn">Phones can't reach this address yet: this computer isn't on a home or office network. Connect it to your Wi-Fi or network and start the session again.</span>{/if}
        </div>
      </div>
    {:else}
      <p class="hint">Guests join from their phones with a QR code, no app needed. Choose what they can do:</p>
    {/if}
    <ul class="switches">
      {#each SWITCHES as s}
        <li><div><b>{s.name}</b><span>{s.about}</span></div><Toggle on={switches[s.id]} label={s.name} onchange={on => setSwitch(s.id, on)} /></li>
      {/each}
    </ul>
  </section>

  {#if link}
    {#if Object.keys(view.pending).length}
      <section class="panel" aria-labelledby="ask">
        <h2 id="ask">Waiting for you</h2>
        <ul class="rows">
          {#each Object.entries(view.pending) as [id, a] (id)}
            <li><div><b>{a.guest}</b> <span>{what(a)}</span></div>
              <button class="amp-btn small primary" onclick={() => act(() => call('remote', 'approve', { id }), 'Couldn\'t do that.')}>Approve</button>
              <button class="amp-btn small ghost" onclick={() => act(() => call('remote', 'block', { guest: a.guest }), 'Couldn\'t block that guest.')}>Block guest</button></li>
          {/each}
        </ul>
      </section>
    {/if}

    <section class="panel" aria-labelledby="req">
      <h2 id="req">Requests</h2>
      {#if view.waiting.length}
        <ul class="rows">
          {#each view.waiting as w (w.id)}
            <li><div><b>{titles[w.song] ?? '…'}</b><span>from {w.from}</span></div>
              <button class="amp-btn small" onclick={() => act(() => call('remote', 'play_next', { request: w.id }), 'Couldn\'t queue that song.')}>Play next</button>
              <button class="amp-btn small" onclick={() => act(() => call('remote', 'play_now', { request: w.id }), 'Couldn\'t play that song.')}>Play now</button>
              <button class="amp-btn small ghost" onclick={() => act(() => call('remote', 'remove_request', { request: w.id }), 'Couldn\'t remove that request.')}>Remove</button>
              <button class="amp-btn small ghost danger" onclick={() => act(() => call('remote', 'block', { guest: w.from }), 'Couldn\'t block that guest.')}>Block</button></li>
          {/each}
        </ul>
      {:else}<p class="hint">No requests yet.</p>{/if}
      {#if view.guests.length}<p class="fine">In the session: {view.guests.join(', ')}{view.blocked.length ? ` · Blocked: ${view.blocked.join(', ')}` : ''}</p>{/if}
    </section>
  {/if}

  <section class="panel" aria-labelledby="ctl">
    <h2 id="ctl">Control from other devices</h2>
    <p class="hint">Let your own phone or another computer on this network control AMP Verse fully, with a password. It's off until you set one, and only works on your local network.</p>
    <div class="pw">
      <input type="password" autocomplete="new-password" bind:value={pw1} placeholder="New password (12 or more characters)" aria-label="New password for control from other devices" />
      <input type="password" autocomplete="new-password" bind:value={pw2} placeholder="Type it again" aria-label="Type the password again" />
      <button class="amp-btn primary" disabled={!pw1 || !!pwProblem || pw1 !== pw2} onclick={setControl}>Turn on</button>
      <button class="amp-btn" onclick={offControl}>Turn off</button>
    </div>
    {#if pwProblem}<p class="fine warn">{pwProblem}</p>{/if}
    {#if controlNote}<p class="fine" role="status">{controlNote}</p>{/if}
    <p class="fine">Setting a new password replaces the old one.</p>
  </section>
</div>

<style>
  .remote { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 14px; padding: 20px 24px 32px; max-width: 900px; }
  @media (max-width: 720px) { .remote { padding: 12px 12px 24px; } }
  .panel { display: flex; flex-direction: column; gap: 12px; padding: 16px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); }
  header { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  h2 { margin: 0; font-size: 16px; }
  .grow { flex: 1; }
  .hint { margin: 0; font-size: 13px; color: var(--amp-text-soft); }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .warn { color: var(--amp-warn-soft); }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .join { display: flex; gap: 18px; align-items: center; flex-wrap: wrap; }
  .join img { background: #fff; padding: 8px; border-radius: var(--amp-radius); }
  .how { flex: 1 1 260px; display: flex; flex-direction: column; gap: 6px; font-size: 13px; color: var(--amp-text-soft); }
  .how b { font-size: 15px; color: var(--amp-text); }
  .url { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  code { flex: 1 1 220px; padding: 6px 8px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); font-size: 13px; user-select: all; overflow-wrap: anywhere; }
  .switches, .rows { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .switches li, .rows li { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); flex-wrap: wrap; }
  li > div { flex: 1 1 200px; display: flex; flex-direction: column; min-width: 0; }
  li b { font-size: 14px; }
  li span { font-size: 12px; color: var(--amp-text-dim); }
  .ghost { background: transparent; }
  .danger { color: var(--amp-danger-soft); }
  .pw { display: flex; gap: 8px; flex-wrap: wrap; }
  .pw input { flex: 1 1 200px; font: inherit; font-size: 14px; padding: 9px 11px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
</style>
