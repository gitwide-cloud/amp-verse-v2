<script lang="ts">
  import MusicOrganizer from '../MusicOrganizer.svelte'
  // Control your AMP Verse PC or server from this device (the phone app, or another PC).
  // The server may have no screen of its own, so being on the same Wi-Fi is what pairing needs:
  // servers on the network show up by themselves, tap Pair, done. A paired device can play, pause, skip,
  // change the volume, handle requests and start playlists. Managing the server (settings, devices,
  // updates) needs its admin password; the first device to pair sets it if the server has none yet.
  // Pairing codes are only for partner servers (Settings → Partner servers); circles go through Discord.
  import { onMount } from 'svelte'
  import { refreshProfiles, resetProfiles } from '../../lib/profiles'
  import { Icon } from '@amp/kit'
  import { call, EngineError } from '../../lib/engine'
  import { hostCommand, inApp } from '@amp/api'
  import { isAndroidApp } from '../../lib/safe-area'

  interface Status { host: boolean, paired: boolean, address: string | null, name?: string, admin_set?: boolean, admin?: boolean }
  interface Found { name: string, address: string, fingerprint: string, version: string }
  interface PlayerState { state: 'playing' | 'paused' | 'stopped', song: string | null, queue_index: number | null }
  interface Pos { seconds: number, duration: number }
  interface Req { id: string, song: string, from?: string }
  interface List { id: string, name: string }
  let { say, companion = $bindable('') }: { say: (t: string) => void, companion?: string } = $props()

  let status = $state<Status | null>(null)
  $effect(() => {
    companion = status && status.host !== status.paired && !isAndroidApp() ? (status.host ? 'host' : status.address || 'paired') : ''
  })
  let found: Found[] = $state([])
  let looking = $state(false)
  let discoverMissing = $state(false)
  let pairingWith: string | null = $state(null)
  let st = $state<PlayerState | null>(null)
  let pos = $state<Pos | null>(null)
  let volume = $state(0.8)
  let titles: Record<string, string> = $state({})
  let requests: Req[] = $state([])
  let lists: List[] = $state([])
  let showLists = $state(false)
  let lost = $state(false)
  let checking = false
  let nextCheck = 0
  let lastRenewal = $state('')
  let adminOpen = $state(false)
  let pw1 = $state('')
  let pw2 = $state('')
  let admin = $state(false)

  const paired = $derived(!!status?.paired)
  onMount(() => {
    load()
    const t = setInterval(() => { if (paired && !renewing && Date.now() >= nextCheck) void refresh() }, 2000)
    return () => clearInterval(t)
  })
  async function load() {
    try { status = await call<Status>('server', 'remote_status'); admin = !!status.admin } catch { status = null }
    if (status && !status.host && !status.paired) void discover()
    lastRenewal = ''
    if (status?.paired) await refresh(true)
  }

  // Servers on this network announce themselves.
  async function discover() {
    looking = true
    try { found = await call<Found[]>('server', 'discover'); discoverMissing = false }
    catch (e) { found = []; discoverMissing = e instanceof EngineError && ['not_implemented', 'not_found', 'denied'].includes(e.code) }
    looking = false
  }
  let manual = $state(false)
  let address = $state('')
  let problem = $state('')
  async function connect(event: SubmitEvent) {
    event.preventDefault()
    const value = address.trim()
    if (!value || pairingWith) return
    const link = value.startsWith('ampverse://') ? value : 'ampverse://' + value
    problem = ''
    pairingWith = 'manual'
    try {
      await call('server', 'connect', { link })
      resetProfiles()
      void refreshProfiles(true)
      address = ''
      manual = false
      await load()
      say('Paired with ' + (status?.name || 'your server') + '.')
    } catch (e) {
      problem = e instanceof EngineError && e.code !== 'bad_params'
        ? e.message : 'Enter an IP address and port, such as 192.168.1.20:18791, or paste a pairing link.'
    } finally {
      pairingWith = null
    }
  }
  async function pair(s: Found) {
    pairingWith = s.address
    try { await call('server', 'pair_lan', { address: s.address, fingerprint: s.fingerprint }); resetProfiles(); void refreshProfiles(true); await load(); say(`Paired with ${s.name}.`) }
    catch (e) { say(e instanceof EngineError && e.code === 'not_implemented' ? 'Pairing by tapping arrives with the next update.' : 'Couldn\'t pair. Make sure both are on the same Wi-Fi.') }
    pairingWith = null
  }
  // The server's own screens, inside this app: everything you'd see sitting at the server (issue 207).
  // The server hands out a short-lived sign-in for its web screens; the app opens them in its own
  // window and checks the server's certificate against the one it paired with.
  let opening = $state(false)
  async function openServer(screen = '') {
    opening = true
    try {
      const s = await call<{ url: string, fingerprint: string }>('server', 'ui_session', {})
      if (screen) s.url = s.url.replace(/#.*$/, '') + screen
      const name = status?.name ?? 'Your server'
      if (inApp()) await hostCommand('open_server_ui', { url: s.url, fingerprint: s.fingerprint, name })
      else window.open(s.url, '_blank', 'noopener')
    } catch (e) {
      say(e instanceof EngineError && ['not_implemented', 'not_found', 'bad_params'].includes(e.code)
        ? 'Opening the server\'s screens from here arrives with the next update.'
        : (e as Error).message || 'Couldn\'t open the server.')
    }
    opening = false
  }
  let renewing = $state(false)
  async function renewAccess() {
    if (renewing) return
    renewing = true
    try {
      await call('server', 'renew_access')
      lastRenewal = new Date().toLocaleTimeString()
      void refreshProfiles(true)
      say('Access renewed. Syncing your library.')
    } catch (e) {
      say((e as Error).message || 'Couldn’t renew access. Check your connection and pairing.')
    } finally { renewing = false }
  }
  async function unpair() {
    try { await call('server', 'unpair'); resetProfiles(); await load() } catch { say('Couldn\'t forget the server.') }
  }

  // Playback commands need no password from a paired device on the same Wi-Fi.
  async function ctl<T>(engine: string, method: string, params: unknown = {}): Promise<T> {
    return call<T>('server', 'control', { engine, method, params })
  }
  async function refresh(initial = false) {
    if (checking) return
    checking = true
    try {
      ;[st, pos] = await Promise.all([ctl<PlayerState>('player', 'state'), ctl<Pos>('player', 'position').catch(() => null)])
      requests = await ctl<Req[]>('dj.ai', 'requests').catch(() => [])
      if (initial || lost) void loadLists()
      lost = false
      nextCheck = 0
      for (const id of [st?.song, ...requests.map(r => r.song)]) if (id && !titles[id]) void title(id)
    } catch {
      lost = true
      nextCheck = Date.now() + 30000
    } finally { checking = false }
  }
  async function title(id: string) {
    try { const s = await ctl<{ title: string, artist?: string | null }>('library', 'song', { id }); titles[id] = s.artist ? `${s.title} · ${s.artist}` : s.title }
    catch { titles[id] = 'A song on your server' }
  }
  async function loadLists() { try { lists = await ctl<List[]>('playlists', 'list') } catch { lists = [] } }
  async function act(engine: string, method: string, params: unknown = {}, fail = 'The server didn\'t do that.') {
    try { await ctl(engine, method, params); await refresh() } catch { say(fail) }
  }
  let volTimer: ReturnType<typeof setTimeout> | undefined
  function setVolume(v: number) {
    volume = v; clearTimeout(volTimer)
    volTimer = setTimeout(() => act('player', 'set_volume', { volume: v }, 'Couldn\'t change the volume.'), 150)
  }

  // Admin: set the server's admin password (only while it has none), or unlock with it.
  const pwProblem = $derived(pw1 && pw1.length < 6 ? 'Use 6 or more characters.' : '')
  async function setAdmin() {
    try { await call('server', 'admin_claim', { password: pw1 }); admin = true; pw1 = pw2 = ''; adminOpen = false; await load(); say('This device is now the server\'s admin. Keep that password somewhere safe.') }
    catch (e) {
      if (e instanceof EngineError && e.code === 'denied') {
        // Another device (your phone) set it since this one paired, so this device's "no admin yet" was
        // out of date. Switch to Unlock, and try the password just typed: it's usually the same one.
        if (status) status = { ...status, admin_set: true }
        pw2 = ''
        try { await call('server', 'admin_unlock', { password: pw1 }); admin = true; pw1 = ''; adminOpen = false; say('Unlocked: this device can now manage the server.') }
        catch { say('This server already has an admin password, set from another device. Type that password to unlock.') }
        return
      }
      say(notYet(e) ? 'Managing the server from here arrives with the next update.' : 'Couldn\'t reach the server.')
    }
  }
  async function unlockAdmin() {
    try { await call('server', 'admin_unlock', { password: pw1 }); admin = true; pw1 = ''; adminOpen = false }
    catch (e) { say(e instanceof EngineError && e.code === 'denied' ? 'That isn\'t the server\'s admin password.' : notYet(e) ? 'Managing the server from here arrives with the next update.' : 'Couldn\'t reach the server.') }
  }
  const notYet = (e: unknown) => e instanceof EngineError && ['not_implemented', 'not_found'].includes(e.code)
  const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`
</script>

{#if status && !status.host}
  <section class="panel ctl" aria-labelledby="srv">
    <div class="shead">
      <span class="ico"><Icon name="server" size={18} /></span>
      <div class="titles">
        <h2 id="srv">{paired ? status.name ?? 'Your AMP Verse server' : 'Your AMP Verse server'}</h2>
        <span class="meta">{!paired ? 'Not paired' : lost ? 'Paired · Local controls unavailable' : admin ? 'Paired · admin' : 'Paired'}</span>
      </div>
      {#if paired}
        <button class="amp-btn small primary" disabled={opening || lost} onclick={() => openServer()}>{opening ? 'Opening…' : `Open ${status.name ?? 'server'}`}</button>
        <button class="amp-btn small" onclick={unpair}>Forget</button>
      {/if}
    </div>

    {#if paired}
      <button class="amp-btn small" disabled={renewing} onclick={renewAccess}>{renewing ? 'Syncing…' : 'Sync'}</button>
      {#if lastRenewal}<small role="status">Library access renewed at {lastRenewal}</small>{/if}
      {#if lost}<small>Server controls need Wi-Fi or VPN. Use Sync to check library access over the internet.</small>{/if}
    {/if}
    {#if !paired}
      <div class="lhead"><span class="amp-label">On your Wi-Fi</span><button class="amp-btn small" disabled={looking || !!pairingWith} onclick={() => { manual = false; address = ''; void discover() }}>{looking ? 'Looking…' : 'Look again'}</button></div>
      <button class="amp-btn small" aria-expanded={manual} disabled={!!pairingWith}
        onclick={() => { manual = !manual; address = ''; problem = '' }}>{manual ? 'Cancel' : 'Manual search'}</button>
      {#if manual}
        <form class="manual" onsubmit={connect}>
          <label for="manual-server">Server IP and port or pairing link</label>
          <input id="manual-server" type="text" bind:value={address} placeholder="192.168.1.20:18791"
            autocomplete="off" autocapitalize="none" spellcheck="false" maxlength="350" disabled={!!pairingWith} />
          {#if problem}
            <p role="alert"><strong>Couldn’t connect.</strong> {problem}</p>
          {:else}
            <p class="hint">Enter the server’s IP and port. If your VPN requires verification, paste a fresh private pairing link.</p>
          {/if}
          <button class="amp-btn primary" type="submit" disabled={!!pairingWith || !address.trim()}>{pairingWith === 'manual' ? 'Connecting…' : 'Connect'}</button>
        </form>
      {:else if found.length}
        <ul class="rows">
          {#each found as s (s.address)}
            <li><span class="ico small"><Icon name="server" size={16} /></span><div class="txt"><b>{s.name}</b><span class="meta">AMP Verse {s.version}</span></div>
              <button class="amp-btn small primary" disabled={!!pairingWith} onclick={() => pair(s)}>{pairingWith === s.address ? 'Pairing…' : 'Pair'}</button></li>
          {/each}
        </ul>
      {:else if !looking}
        <p class="hint">{discoverMissing ? 'Finding servers by itself arrives with the next update.' : 'No AMP Verse server found on this Wi-Fi.'} Make sure this phone and the server are on the same Wi-Fi, and that the server lets other devices use it.</p>
      {/if}

    {:else}
      <div class="now">
        <div class="titles">
          <span class="amp-label">{st?.state === 'playing' ? 'Playing on your server' : st?.state === 'paused' ? 'Paused' : 'Stopped'}</span>
          <b>{st?.song ? titles[st.song] ?? '…' : 'Nothing playing'}</b>
          {#if pos && pos.duration}<div class="bar"><span style:width="{Math.min(100, (pos.seconds / pos.duration) * 100)}%"></span></div><span class="meta">{clock(pos.seconds)} / {clock(pos.duration)}</span>{/if}
        </div>
      </div>
      <div class="transport">
        <button class="tbtn" aria-label="Previous song" onclick={() => act('player', 'previous')}><Icon name="previous" size={18} /></button>
        <button class="tplay" aria-label={st?.state === 'playing' ? 'Pause' : 'Play'} onclick={() => act('player', st?.state === 'playing' ? 'pause' : 'play')}><Icon name={st?.state === 'playing' ? 'pause' : 'play'} size={22} /></button>
        <button class="tbtn" aria-label="Next song" onclick={() => act('player', 'next')}><Icon name="next" size={18} /></button>
        <button class="amp-btn small" onclick={() => act('dj.ai', 'skip', {}, 'DJ⚡Ai isn\'t mixing right now.')}>DJ⚡Ai: mix next now</button>
      </div>
      <label class="vol"><span>Volume</span><input type="range" min="0" max="1" step="0.01" value={volume} oninput={e => setVolume(Number(e.currentTarget.value))} aria-label="Volume on your server" /></label>

      <span class="amp-label">Requests on the server</span>
      {#if requests.length}
        <ul class="rows">
          {#each requests as r (r.id)}
            <li><div class="txt"><b>{titles[r.song] ?? '…'}</b>{#if r.from}<span class="meta">{r.from}</span>{/if}</div>
              <button class="amp-btn small" onclick={() => act('dj.ai', 'play_next', { request: r.id })}>Play next</button>
              <button class="amp-btn small primary" onclick={() => act('dj.ai', 'mix_now', { request: r.id })}>Mix now</button>
              <button class="amp-btn small" aria-label="Remove {titles[r.song] ?? 'this request'}" onclick={() => act('dj.ai', 'remove_request', { request: r.id })}>Remove</button></li>
          {/each}
        </ul>
      {:else}<p class="dim">No requests waiting.</p>{/if}

      <button class="amp-btn small" aria-expanded={showLists} onclick={() => (showLists = !showLists)}>{showLists ? 'Hide playlists' : 'Play a playlist on the server'}</button>
      {#if showLists}
        <ul class="rows">
          {#each lists as l (l.id)}<li><div class="txt"><b>{l.name}</b></div><button class="amp-btn small primary" onclick={() => act('playlists', 'play', { id: l.id }, 'Couldn\'t start that playlist.')}>Play</button></li>
          {:else}<li class="dim">No playlists on the server.</li>{/each}
        </ul>
      {/if}

      <div class="admin">
        <div class="titles"><b>Manage this server</b><span class="meta">{admin ? 'Settings, folders, devices and updates' : status.admin_set === false ? 'This server has no admin yet' : 'Needs the server\'s admin password'}</span></div>
        {#if admin}<button class="amp-btn small" disabled={opening || lost} onclick={() => openServer('#/settings')}>{opening ? 'Opening…' : 'Server settings'}</button>
        {:else}<button class="amp-btn small" aria-expanded={adminOpen} onclick={() => (adminOpen = !adminOpen)}>{status.admin_set === false ? 'Become admin' : 'Unlock admin'}</button>{/if}
      </div>
      {#if admin && !lost}
        <MusicOrganizer remote openAnalysis={() => openServer('#/library/analysis')} />
      {/if}
      {#if adminOpen && !admin}
        {#if status.admin_set === false}
          <p class="hint">Set the server's admin password. Anyone who wants to change its settings will need it, and this device stays admin.</p>
          <form class="row col" onsubmit={e => { e.preventDefault(); setAdmin() }}>
            <input type="password" autocomplete="new-password" bind:value={pw1} placeholder="New admin password (6 or more characters)" aria-label="New admin password for the server" />
            <input type="password" autocomplete="new-password" bind:value={pw2} placeholder="Type it again" aria-label="Type the admin password again" />
            <button class="amp-btn primary" disabled={!pw1 || !!pwProblem || pw1 !== pw2}>Become admin</button>
          </form>
          {#if pwProblem}<p class="fine">{pwProblem}</p>{/if}
        {:else}
          <form class="row" onsubmit={e => { e.preventDefault(); unlockAdmin() }}>
            <input type="password" autocomplete="current-password" bind:value={pw1} placeholder="Server admin password" aria-label="Server admin password" />
            <button class="amp-btn primary" disabled={!pw1}>Unlock</button>
          </form>
        {/if}
      {/if}
    {/if}
  </section>
{/if}

<style>
  .panel { display: flex; flex-direction: column; gap: 12px; padding: 16px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid color-mix(in srgb, var(--amp-accent) 50%, transparent); min-width: 0; }
  .shead, .lhead, .admin { display: flex; align-items: center; gap: 12px; }
  .lhead { justify-content: space-between; }
  .ico { width: 38px; height: 38px; flex: none; display: flex; align-items: center; justify-content: center; border-radius: var(--amp-radius); background: var(--amp-raised-low); color: var(--amp-accent); }
  .ico.small { width: 32px; height: 32px; }
  .titles { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  h2 { margin: 0; font: 700 18px var(--amp-font-display); }
  .meta { font-size: 12px; color: var(--amp-text-muted); }
  .hint { margin: 0; font-size: 13px; color: var(--amp-text-soft); }
  .dim { margin: 0; font-size: 13px; color: var(--amp-text-dim); }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .manual { display: grid; gap: 10px; min-width: 0; }
  #manual-server, input[type=password] { box-sizing: border-box; width: 100%; font: 13px var(--amp-font); padding: 9px 11px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); resize: vertical; }
  .row { display: flex; gap: 8px; margin: 0; }
  .row.col { flex-direction: column; }
  .row input { flex: 1; }
  .now b { font-size: 16px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .bar { height: 4px; margin-top: 6px; border-radius: 2px; background: var(--amp-raised); overflow: hidden; }
  .bar span { display: block; height: 100%; background: var(--amp-accent); }
  .transport { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .tbtn { width: 44px; height: 44px; display: flex; align-items: center; justify-content: center; border: 1px solid var(--amp-border); border-radius: 50%; background: transparent; color: var(--amp-text); cursor: pointer; }
  .tplay { width: 56px; height: 56px; display: flex; align-items: center; justify-content: center; border: 0; border-radius: 50%; background: var(--amp-accent); color: var(--amp-on-accent); cursor: pointer; }
  .vol { display: flex; align-items: center; gap: 10px; font-size: 13px; color: var(--amp-text-soft); }
  .vol input { flex: 1; accent-color: var(--amp-accent); }
  .rows { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .rows li { display: flex; align-items: center; gap: 8px; padding: 8px 10px; border-radius: var(--amp-radius-md); background: var(--amp-raised-low); flex-wrap: wrap; }
  .txt { flex: 1 1 140px; min-width: 0; display: flex; flex-direction: column; }
  .txt b { font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .admin { padding-top: 10px; border-top: 1px solid var(--amp-line); }
  .admin a { text-decoration: none; }
  .link { align-self: flex-start; background: none; border: 0; padding: 0; font: inherit; font-size: 13px; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
</style>
