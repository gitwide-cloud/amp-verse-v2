<script lang="ts">
  // Remote, laid out like the "Remote" mockup: the guest session (QR, way in, what guests can do) on the
  // left; requests and control from your own devices on the right.
  import { onMount } from 'svelte'
  import { Dialog, MenuButton, type MenuItem } from '@amp/kit'
  import ServerControl from '../components/remote/ServerControl.svelte'
  import type { Link, Switches, Waiting } from '@amp/api/remote'
  import type { Song } from '@amp/api/library'
  import Toggle from '../components/Toggle.svelte'
  import { call } from '../lib/engine'
  import { tileColor } from '../lib/library'
  import qrcode from 'qrcode-generator'

  interface Action { guest: string, command: string, item: string | null }
  interface Guests { guests: string[], waiting: Waiting[], pending: Record<string, Action>, blocked: string[] }

  const SWITCHES: { id: keyof Switches, name: string, about: string }[] = [
    { id: 'request', name: 'Request songs', about: 'Search the library and ask for a song' },
    { id: 'see_playlists', name: 'See playlists', about: 'Browse playlists, not just the library' },
    { id: 'switch_playlist', name: 'Switch playlist', about: 'Change what DJ⚡Ai is playing from' },
    { id: 'play_next', name: 'Play next', about: 'Put a song right after the current one' },
    { id: 'play_now', name: 'Play now / mix now', about: 'Mix a song in right away' },
    { id: 'skip', name: 'Skip', about: 'Skip the current song' },
    { id: 'approve_first', name: 'Ask me first', about: 'Nothing guests ask for happens until you approve it here' },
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
  // null = unknown (older engines have no control_status, #99).
  let controlOn: boolean | null = $state(null)
  let controlForm = $state(false)
  let started: number | null = $state(null)
  let bigQr = $state(false)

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
    call<{ on: boolean }>('remote', 'control_status').then(c => (controlOn = c.on)).catch(() => {})
    // Remote has no announcements yet, so ask every 2 seconds while a session runs.
    const t = setInterval(() => { if (link) poll() }, 2000)
    return () => clearInterval(t)
  })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }

  // On the PC or server: show a pairing code so a phone or another PC can control this one.
  interface Invite { code: string, certificate: string, fingerprint: string, address: string, qr_svg: string }
  let invite: Invite | null = $state(null)
  let pairCopied = $state(false)
  async function addDevice() {
    try { invite = await call<Invite>('server', 'pair_start') }
    catch { say('Couldn\'t make a pairing code. Pairing works on the AMP Verse PC or server app.') }
  }
  const pairText = (i: Invite) => JSON.stringify({ address: i.address, certificate: i.certificate, code: i.code })
  async function copyPair() {
    if (!invite) return
    try { await navigator.clipboard.writeText(pairText(invite)); pairCopied = true; setTimeout(() => (pairCopied = false), 1500) }
    catch { say('Couldn\'t copy. Select the text and copy it yourself.') }
  }
  // The server's own QR picture is SVG made by the engine; draw it as an image, not as markup.
  const svgUrl = (svg: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`
  async function act(job: () => Promise<unknown>, fail: string) {
    try { await job(); return true } catch { say(fail); return false } finally { poll() }
  }

  async function startSession() {
    busy = true
    try { link = await call<Link>('remote', 'session_start', { switches }); started = Date.now(); await poll() }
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
    try { await call('remote', 'enable_control', { password: pw1 }); controlNote = 'Control from other devices is on. They\'ll ask for this password.'; pw1 = ''; pw2 = ''; controlOn = true; controlForm = false }
    catch { controlNote = 'Couldn\'t save the password.' }
  }
  async function offControl() {
    try { await call('remote', 'disable_control'); controlNote = 'Control from other devices is off.'; controlOn = false; controlForm = false } catch { controlNote = 'Couldn\'t turn it off.' }
  }
  function switchControl(on: boolean) { if (on) { controlForm = true; controlNote = '' } else if (controlOn) offControl(); else controlForm = false }
  const requestMenu = (w: Waiting): MenuItem[] => [
    { label: 'Remove request', onselect: () => act(() => call('remote', 'remove_request', { request: w.id }), 'Couldn\'t remove that request.') },
    { label: `Block ${w.from}`, danger: true, onselect: () => act(() => call('remote', 'block', { guest: w.from }), 'Couldn\'t block that guest.') },
  ]
  const clock = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' })
  const pendingCount = $derived(Object.keys(view.pending).length)
</script>

<div class="remote">
  <header class="head">
    <div class="titles">
      <h1>Remote</h1>
      <p class="sub">Let guests request songs, and control this device from your phone.</p>
    </div>
  </header>
  {#if note}<p class="note" role="status">{note}</p>{/if}

  <ServerControl {say} />

  <div class="split">
    <div class="col">
      <section class="panel session" class:on={!!link} aria-labelledby="party">
        <div class="shead">
          <span class="dot" class:live={!!link} aria-hidden="true"></span>
          <div class="titles">
            <h2 id="party">{link ? 'Guest session is on' : 'Guest session is off'}</h2>
            <span class="meta">{#if link}{started ? `Started ${clock(started)} · ` : ''}{view.guests.length} {view.guests.length === 1 ? 'guest' : 'guests'} · {view.waiting.length} {view.waiting.length === 1 ? 'request' : 'requests'} waiting{:else}Guests join from their phones with a QR code, no app needed.{/if}</span>
          </div>
          {#if link}<button class="amp-btn end" onclick={stopSession}>End session</button>
          {:else}<button class="amp-btn primary" disabled={busy || phase === 'loading'} onclick={startSession}>{busy ? 'Starting…' : 'Start guest session'}</button>{/if}
        </div>
        {#if link}
          <div class="join">
            <button class="qr" onclick={() => (bigQr = true)} aria-label="Show QR full screen"><img src={qr} alt="QR code to join the party session" width="148" height="148" /></button>
            <div class="how">
              <span class="amp-label">Way in</span>
              <span class="meta">{link.local_only ? 'This computer only' : 'Your network'} · guests scan the code or open the address</span>
              <div class="url"><code>{link.url}</code><button class="amp-btn small" onclick={copy}>{copied ? 'Copied' : 'Copy'}</button></div>
              <div class="url"><button class="amp-btn small" onclick={() => (bigQr = true)}>Show QR full screen</button></div>
              {#if link.local_only}<span class="warn">Phones can't reach this address yet: this computer isn't on a home or office network. Connect it to your Wi-Fi or network and start the session again.</span>{/if}
            </div>
          </div>
        {/if}
        <span class="amp-label">What guests can do · web page and Discord</span>
        <ul class="switches">
          {#each SWITCHES as s}
            <li><div><b>{s.name}</b><span>{s.about}</span></div><Toggle on={switches[s.id]} label={s.name} onchange={on => setSwitch(s.id, on)} /></li>
          {/each}
        </ul>
      </section>
    </div>

    <div class="col">
      <section class="panel" aria-labelledby="req">
        <div class="rhead"><h2 id="req">Requests</h2><span class="meta">DJ⚡Ai fits them in by tempo, key and energy</span></div>
        {#if pendingCount}
          <ul class="rows">
            {#each Object.entries(view.pending) as [id, a] (id)}
              <li class="ask"><div class="txt"><b>{a.guest}</b><span class="meta">{what(a)}</span></div>
                <button class="amp-btn small primary" onclick={() => act(() => call('remote', 'approve', { id }), 'Couldn\'t do that.')}>Approve</button>
                <button class="amp-btn small" onclick={() => act(() => call('remote', 'block', { guest: a.guest }), 'Couldn\'t block that guest.')}>Block</button></li>
            {/each}
          </ul>
        {/if}
        {#if view.waiting.length}
          <ul class="rows">
            {#each view.waiting as w (w.id)}
              <li>
                <span class="tile" style:background={tileColor(w.song)} aria-hidden="true"></span>
                <div class="txt"><b>{titles[w.song] ?? '…'}</b><span class="meta">{w.from}</span></div>
                <button class="amp-btn small" onclick={() => act(() => call('remote', 'play_next', { request: w.id }), 'Couldn\'t queue that song.')}>Play next</button>
                <button class="amp-btn small primary" onclick={() => act(() => call('remote', 'play_now', { request: w.id }), 'Couldn\'t play that song.')}>Mix now</button>
                <MenuButton label="More for {titles[w.song] ?? 'this request'}" title={titles[w.song] ?? 'Request'} subtitle="From {w.from}" items={requestMenu(w)} size={36} />
              </li>
            {/each}
          </ul>
        {:else if !pendingCount}<p class="hint">{link ? 'No requests yet.' : 'Start a guest session and requests show up here.'}</p>{/if}
        {#if view.guests.length}<p class="fine">In the session: {view.guests.join(', ')}{view.blocked.length ? ` · Blocked: ${view.blocked.join(', ')}` : ''}</p>{/if}
      </section>

      <section class="panel" aria-labelledby="ctl">
        <div class="chead">
          <div class="titles">
            <h2 id="ctl" class="small">Control this device from another device</h2>
            <span class="meta">{controlOn ? 'On' : 'Off until you turn it on'} · home network only · password required</span>
          </div>
          <Toggle on={controlOn === true || controlForm} label="Control this device from another device" onchange={switchControl} />
        </div>
        {#if controlForm}
          <p class="hint">Your own phone or another computer on this network can then control AMP Verse fully. Setting a new password replaces the old one.</p>
          <div class="pw">
            <input type="password" autocomplete="new-password" bind:value={pw1} placeholder="New password (12 or more characters)" aria-label="New password for control from other devices" />
            <input type="password" autocomplete="new-password" bind:value={pw2} placeholder="Type it again" aria-label="Type the password again" />
            <button class="amp-btn primary" disabled={!pw1 || !!pwProblem || pw1 !== pw2} onclick={setControl}>Turn on</button>
          </div>
          {#if pwProblem}<p class="fine warn">{pwProblem}</p>{/if}
        {:else if controlOn}
          <button class="link" onclick={() => (controlForm = true)}>Change the password</button>
        {/if}
        {#if controlNote}<p class="fine" role="status">{controlNote}</p>{/if}
        <button class="amp-btn small" onclick={addDevice}>Add a phone or PC</button>
      </section>
    </div>
  </div>
</div>

{#if bigQr && link}
  <button class="bigqr" onclick={() => (bigQr = false)} aria-label="Close the full-screen QR code">
    <img src={qr} alt="QR code to join the party session, full screen" />
    <span>Scan to join · tap to close</span>
  </button>
{/if}

<Dialog open={!!invite} title="Add a phone or PC" onclose={() => (invite = null)} width={480}>
  {#if invite}
    <p>On the phone or other PC, open AMP Verse → <b>Remote</b> → <b>Your AMP Verse server</b>, and paste this pairing text. It works once, for 10 minutes.</p>
    <img class="pairqr" src={svgUrl(invite.qr_svg)} alt="Pairing code for this server" width="200" height="200" />
    <code class="pairtext">{pairText(invite)}</code>
    <p class="fine">Code {invite.code} · {invite.address} · fingerprint {invite.fingerprint.slice(0, 16)}…</p>
  {/if}
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (invite = null)}>Done</button>
    <button class="amp-btn primary" onclick={copyPair}>{pairCopied ? 'Copied' : 'Copy pairing text'}</button>
  {/snippet}
</Dialog>

<style>
  .pairqr { display: block; margin: 12px auto; background: #fff; padding: 8px; border-radius: var(--amp-radius); }
  .pairtext { display: block; max-height: 90px; overflow: auto; padding: 8px 10px; border-radius: var(--amp-radius-sm); background: var(--amp-field); font-size: 11px; overflow-wrap: anywhere; user-select: all; }
  .remote { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 16px; padding: 24px 24px 32px; min-width: 0; }
  @media (max-width: 720px) { .remote { padding: 12px 12px 24px; } }
  .head { display: flex; align-items: flex-start; gap: 12px; }
  h1 { margin: 0; font: 700 30px/1.15 var(--amp-font-display); }
  .sub { margin: 6px 0 0; color: var(--amp-text-muted); font-size: 14px; }
  .split { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); gap: 16px; align-items: start; }
  @media (max-width: 1000px) { .split { grid-template-columns: minmax(0, 1fr); } }
  .col { display: flex; flex-direction: column; gap: 16px; min-width: 0; }
  .panel { display: flex; flex-direction: column; gap: 12px; padding: 16px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid var(--amp-line); min-width: 0; }
  .session.on { border-color: color-mix(in srgb, var(--amp-accent) 50%, transparent); }
  .titles { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  h2 { margin: 0; font: 700 18px var(--amp-font-display); }
  h2.small { font: 700 15px var(--amp-font); }
  .meta { font-size: 12px; color: var(--amp-text-muted); }
  .shead, .chead { display: flex; align-items: center; gap: 12px; }
  .rhead { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; flex-wrap: wrap; }
  .dot { width: 10px; height: 10px; flex: none; border-radius: 50%; background: var(--amp-text-dim); }
  .dot.live { background: var(--amp-ok); box-shadow: 0 0 0 4px color-mix(in srgb, var(--amp-ok) 22%, transparent); }
  .end { border: 0; background: color-mix(in srgb, var(--amp-danger) 16%, transparent); color: var(--amp-danger-soft); }
  .hint { margin: 0; font-size: 13px; color: var(--amp-text-soft); }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .warn { color: var(--amp-warn-soft); font-size: 12px; }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .join { display: flex; gap: 16px; align-items: flex-start; flex-wrap: wrap; }
  .qr { padding: 0; border: 0; background: none; cursor: zoom-in; }
  .qr img, .bigqr img { display: block; background: #fff; padding: 8px; border-radius: var(--amp-radius); }
  .how { flex: 1 1 240px; display: flex; flex-direction: column; gap: 8px; min-width: 0; }
  .url { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  code { flex: 1 1 200px; min-width: 0; padding: 7px 10px; border-radius: var(--amp-radius-sm); background: var(--amp-field); font-size: 13px; user-select: all; overflow-wrap: anywhere; }
  .switches, .rows { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .switches li { display: flex; align-items: center; gap: 10px; padding: 6px 0; }
  .switches li > div { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .switches b { font-size: 14px; }
  .switches span { font-size: 12px; color: var(--amp-text-muted); }
  .rows li { display: flex; align-items: center; gap: 10px; padding: 10px; border-radius: var(--amp-radius-md); background: var(--amp-raised-low); flex-wrap: wrap; }
  .rows li.ask { background: color-mix(in srgb, var(--amp-warn) 10%, var(--amp-raised-low)); }
  .tile { width: 44px; height: 44px; flex: none; border-radius: var(--amp-radius-sm); }
  .txt { flex: 1 1 160px; min-width: 0; display: flex; flex-direction: column; }
  .txt b { font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .pw { display: flex; gap: 8px; flex-wrap: wrap; }
  .pw input { flex: 1 1 200px; font: inherit; font-size: 14px; padding: 9px 11px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  .link { align-self: flex-start; background: none; border: 0; padding: 0; font: inherit; font-size: 13px; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  .bigqr { position: fixed; inset: 0; z-index: 1000; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 16px; border: 0; background: var(--amp-scrim); backdrop-filter: blur(6px); color: var(--amp-text); font: 600 15px var(--amp-font); cursor: zoom-out; }
  .bigqr img { width: min(70vw, 70vh); height: auto; image-rendering: pixelated; padding: 16px; }
</style>
