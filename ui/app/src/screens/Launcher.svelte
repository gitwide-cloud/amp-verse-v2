<script lang="ts">
  // The server's launcher window (issue 177), like Bitfocus Companion's: opened from the tray icon.
  // Status, the addresses to open AMP Verse at, and the few server switches. Closing the window only
  // hides it; the server keeps running in the tray. Also works in a browser at /#/launcher, minus the
  // buttons only the tray window can do (restart, logs, quit).
  import { onMount } from 'svelte'
  import { hostCommand, inApp } from '@amp/api'
  import Toggle from '../components/Toggle.svelte'
  import { call, listen, EngineError } from '../lib/engine'
  import qrcode from 'qrcode-generator'

  interface Status {
    state: 'running' | 'starting' | 'error', message: string | null, version: string, uptime_s: number, songs: number, devices: number,
    addresses: { label: string, url: string }[], lan_enabled: boolean, require_lan_code: boolean, trusted_vpn?: string, vpn_candidate?: string | null, away_days?: number, internet_enabled?: boolean | null, port: number, start_with_os: boolean,
    update: { available: boolean, version: string | null }
  }
  let password = $state('')
  let maps = $state('')
  let repeat = $state('')
  function migrate(name: string) {
    void hostDo(name, { password, maps: name === 'restore_server' ? maps : '' })
    password = repeat = ''
  }
  let scanning = $state(false)

  // Pair a device: the one-time codes and links the server makes (moved here from the dev page).
  let web = $state<{ url: string, setup: string, fingerprint: string } | null>(null)
  let invite = $state<{ link: string, qr_svg: string } | null>(null)
  let browserCode = $state('')
  let pairNote = $state('')
  let inviteTimer: ReturnType<typeof setTimeout> | undefined
  let codeTimer: ReturnType<typeof setTimeout> | undefined
  async function webStatus() {
    pairNote = ''
    try { web = await call('server', 'web_status', {}) } catch (e) { pairNote = (e as Error).message || 'Turn on Network access first.' }
  }
  async function phoneLink() {
    await webStatus(); if (!web) return
    try {
      invite = await call('server', 'pair_start', { controller: true })
      clearTimeout(inviteTimer); inviteTimer = setTimeout(() => (invite = null), 300_000)
    } catch (e) { pairNote = (e as Error).message }
  }
  async function newBrowserCode() {
    await webStatus(); if (!web) return
    try {
      browserCode = (await call<{ code: string }>('server', 'web_pair_code', {})).code
      clearTimeout(codeTimer); codeTimer = setTimeout(() => (browserCode = ''), 120_000)
    } catch (e) { pairNote = (e as Error).message }
  }
  let s: Status | null = $state(null)
  let problem = $state('')
  let note = $state('')
  let awayDays = $state<number | undefined>(undefined)
  let customDays = $state(false)
  const intervals = [3, 7, 10, 30, 0]
  let vpn = $state<string | undefined>(undefined)
  let vpnHint = $state('')
  async function detectVpn() {
    vpnHint = 'Looking for a recent connection…'
    await load()
    const ip = s?.vpn_candidate
    if (problem || !ip) {
      vpnHint = problem || 'Connect your phone to your VPN; a paired phone reconnects automatically. Then tap Detect within two minutes.'
      return
    }
    vpn = ip.slice(0, ip.lastIndexOf('.')) + '.0/24'
    vpnHint = `Saw ${ip}. The /24 range is an estimate. Check it against your VPN client range before saving. Everyone in the saved range can request pairing.`
  }
  let port = $state('')
  let copied = $state('')
  // The address whose QR code is shown full size, or null.
  let qrFor: { label: string, url: string } | null = $state(null)
  // Phones scan the network addresses; the "this PC" one only works on this PC, so it gets no code.
  const scannable = (url: string) => !/^https?:\/\/(127\.0\.0\.1|localhost)\b/.test(url)
  function qrSrc(url: string) { const q = qrcode(0, 'M'); q.addData(url); q.make(); return q.createDataURL(6, 2) }
  // Short links use LAN discovery. Never strip credentials from one-time invitations.
  function shortAddress(url: string) {
    return url.startsWith('ampverse://') ? url.replace(/\?fp=[a-f0-9]{64}$/i, '') : url
  }
  function manualAddress(url: string) {
    return url.replace(/^ampverse:\/\/((?:\d+\.){3}\d+|\[[a-f0-9:]+\]):(\d+)$/i, '$1:$2')
  }
  function label(a: { label: string, url: string }) {
    if (!a.url.startsWith('ampverse://')) return a.label
    const host = new URL(a.url).hostname
    if (host.endsWith('.local')) return 'Local device ID · use if two servers have the same name'
    if (host.includes('.') || host.startsWith('[')) return 'Manual pairing · enter this IP and port in the app'
    return 'Server name · try this first on home Wi-Fi'
  }
  // The tray window has host commands; a plain browser doesn't.
  let host = $state(false)
  interface Ratings { enabled: boolean, progress: { running: boolean, checked: number, applied: number, unmatched: number, errors: number } }
  let ratings = $state<Ratings>()
  let savingRatings = $state(false)
  let ratingError = $state('')
  async function setRatings(enabled: boolean) {
    if (savingRatings) return
    savingRatings = true
    ratingError = ''
    try { ratings = await call<Ratings>('server', 'genius_ratings', { enabled }) }
    catch (e) { ratingError = (e as Error).message }
    finally { savingRatings = false }
  }

  async function load() {
    try {
      s = await call<Status>('server', 'launcher_status', {})
      port = String(s.port)
      if (!savingRatings) {
        const previous = ratings
        const latest = await call<Ratings>('server', 'genius_ratings', {}).catch(() => undefined)
        if (!savingRatings && previous === ratings && latest) ratings = latest
      }
      problem = ''
      const jobs = await call<unknown[]>('library', 'scans', {}).catch(() => null)
      if (jobs) scanning = jobs.length > 0
    }
    catch (e) { problem = e instanceof EngineError && e.missing ? 'This server is older than the launcher. Update it, or use AMP Verse in the browser.' : (e as Error).message }
  }
  onMount(() => {
    void load()
    hostCommand('hide_launcher', { probe: true }).then(() => (host = true)).catch(() => (host = inApp()))
    const t = setInterval(load, 15000)
    const stop = listen(['server.launcher'], () => void load())
    return () => { clearInterval(t); stop() }
  })

  async function set(patch: Partial<{ start_with_os: boolean, lan_enabled: boolean, require_lan_code: boolean, trusted_vpn: string, away_days: number, internet_enabled: boolean, port: number }>) {
    note = ''
    try { await call('server', 'set_launcher', patch); await load() } catch (e) { note = (e as Error).message }
  }
  async function savePort() {
    const p = Number(port)
    if (!Number.isInteger(p) || p < 1024 || p > 65535) { note = 'Pick a port from 1024 to 65535.'; return }
    if (p !== s?.port) await set({ port: p })
  }
  async function hostDo(name: string, args: Record<string, unknown> = {}) {
    note = ''
    try { await hostCommand(name, args) } catch (e) { note = (e as Error).message }
  }
  function open(url: string) {
    if (host) void hostDo('open_in_browser', { url }); else window.open(url, '_blank', 'noopener')
  }
  async function copy(url: string) {
    try { await navigator.clipboard.writeText(url); copied = url; setTimeout(() => (copied = ''), 1500) } catch { /* no clipboard */ }
  }
  const uptime = (x: number) => x < 3600 ? `${Math.max(1, Math.round(x / 60))} min` : x < 86400 ? `${Math.floor(x / 3600)} h ${Math.round((x % 3600) / 60)} min` : `${Math.floor(x / 86400)} days`
  const stateName = { running: 'Running', starting: 'Starting…', error: 'Problem' } as const
</script>

<main class="launch">
  <header>
    <img src="/icon-192.png" alt="" width="56" height="56" />
    <div class="head">
      <h1 class="amp-display">AMP Verse server</h1>
      {#if s}<div class="state {s.state}"><span class="dot" aria-hidden="true"></span>{stateName[s.state]}{s.state === 'running' ? ` · ${uptime(s.uptime_s)}` : ''}</div>{/if}
    </div>
  </header>

  {#if problem}
    <p class="amp-error">{problem} <button class="link" onclick={load}>Try again</button></p>
  {:else if !s}
    <p class="dim">Checking the server…</p>
  {:else}
    {#if s.message}<p class="msg {s.state}">{s.message}</p>{/if}
    <div class="facts">
      <div><b>{scanning && !s.songs ? '…' : s.songs.toLocaleString()}</b><span>{scanning ? 'songs · scanning' : 'songs'}</span></div>
      <div><b>{s.devices}</b><span>{s.devices === 1 ? 'device connected' : 'devices connected'}</span></div>
      <div><b>{s.version}</b><span>version</span></div>
    </div>

    <button class="amp-btn primary big" onclick={() => open(s!.addresses[0]?.url ?? 'http://127.0.0.1:18790/')}>Open AMP Verse</button>

    <section aria-labelledby="addr">
      <h2 id="addr" class="amp-label">Open it at</h2>
      <ul class="addrs">
        {#each s.addresses as address (address.url)}
          {@const a = { ...address, url: shortAddress(address.url) }}
          <li>
            {#if scannable(a.url)}
              <button class="qr" onclick={() => (qrFor = a)} aria-label="Show QR code for {a.url}"><img src={qrSrc(a.url)} alt="" width="56" height="56" /></button>
            {/if}
            <span class="t"><span class="lbl">{label(a)}</span><a href={a.url} onclick={e => { e.preventDefault(); open(a.url) }}>{manualAddress(a.url)}</a></span>
            <button class="amp-btn small" onclick={() => copy(manualAddress(a.url))}>{copied === manualAddress(a.url) ? 'Copied' : 'Copy'}</button>
          </li>
        {/each}
      </ul>
    </section>

    {#if qrFor}
      <button class="bigqr" onclick={() => (qrFor = null)} aria-label="Close the QR code">
        <img src={qrSrc(qrFor.url)} alt="QR code for {qrFor.url}" />
        <span>Scan with your phone's camera to open AMP Verse</span>
        <small>{manualAddress(qrFor.url)} · tap to close</small>
      </button>
    {/if}

    <section aria-labelledby="pair" class="pair">
      <h2 id="pair" class="amp-label">Pair a device</h2>
      <p class="fine">On home Wi-Fi a phone can pair from Remote › Manual search with the address above. Use these for a VPN, a shared network, or a browser.</p>
      <div class="btns">
        <button class="amp-btn small" onclick={phoneLink}>New phone pairing link</button>
        <button class="amp-btn small" onclick={newBrowserCode}>New browser code</button>
        <button class="amp-btn small" onclick={webStatus}>Web player addresses</button>
      </div>
      {#if pairNote}<p class="msg error" role="alert">{pairNote}</p>{/if}
      {#if invite}
        <div class="invite">
          <img alt="One-time phone pairing code" width="180" height="180" src={'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(invite.qr_svg)} />
          <div>
            <b>Scan or paste within 5 minutes</b>
            <p class="fine">In the app: Remote › Manual search, paste this link. It works once. Share it only with your own phone.</p>
            <input class="amp-field" readonly value={invite.link} aria-label="Private phone pairing link" onclick={e => e.currentTarget.select()} />
            <button class="amp-btn small" onclick={() => copy(invite!.link)}>{copied === invite.link ? 'Copied' : 'Copy link'}</button>
          </div>
        </div>
      {/if}
      {#if browserCode}<p class="code">Browser code <b>{browserCode}</b> <span class="fine">· 2 minutes</span></p>{/if}
      {#if web}
        <dl class="web">
          <dt>1. Set up the certificate</dt><dd><a href={web.setup} target="_blank" rel="noreferrer">{web.setup}</a></dd>
          <dt>2. Open the web player</dt><dd><a href={web.url} target="_blank" rel="noreferrer">{web.url}</a></dd>
          <dt>Check it matches</dt><dd><code>{web.fingerprint}</code></dd>
        </dl>
      {/if}
    </section>

    {#if ratings}
      <section class="sw" aria-labelledby="content-ratings">
        <h2 id="content-ratings" class="amp-label">Genius content ratings</h2>
        <div class="row"><span><b>Automatically rate music and books</b>
          <small>Looks up titles and artists or authors on Apple or Google Books, including private book titles. No audio is sent. Checks existing items and new imports. Manual ratings take priority.</small></span>
          <Toggle on={ratings.enabled} label="Automatically rate music and books" onchange={setRatings} />
        </div>
        {#if ratings.enabled}
          <p role="status">{ratings.progress.running ? 'Checking' : 'Last pass'} · {ratings.progress.checked} checked · {ratings.progress.applied} rated · {ratings.progress.unmatched} left unrated · {ratings.progress.errors} errors</p>
        {/if}
        {#if ratingError}<p role="alert">{ratingError}</p>{/if}
      </section>
    {/if}
    <section aria-labelledby="sw" class="sw">
      <h2 id="sw" class="amp-label">Server</h2>
      <div class="row"><span><b>Start with Windows</b><small>Runs in the tray after you sign in.</small></span>
        <Toggle on={s.start_with_os} label="Start with Windows" onchange={v => set({ start_with_os: v })} /></div>
      <div class="row"><span><b>Network access</b><small>Phones, remotes and the web player on your Wi-Fi.</small></span>
        <Toggle on={s.lan_enabled} label="Network access" onchange={v => set({ lan_enabled: v })} /></div>
      {#if s.require_lan_code !== undefined}
        <div class="row"><span><b>Require a code on LAN</b><small>When off, anyone on this subnet or the trusted VPN range can pair in the app and download music.</small></span>
          <Toggle on={s.require_lan_code} label="Require a code on LAN" onchange={v => set({ require_lan_code: v })} /></div>
      {/if}
      {#if typeof s.trusted_vpn === 'string'}
        <label for="vpn"><b>Trusted VPN range</b><small>Enter your VPN client subnet for app pairing. Clear it to require a private link again.</small></label>
        <div class="row">
          <input id="vpn" class="amp-field" placeholder="No VPN range set" value={vpn ?? s.trusted_vpn}
            oninput={e => vpn = e.currentTarget.value} />
          <button class="amp-btn small" onclick={detectVpn}>Detect</button>
          <button class="amp-btn" disabled={vpn === undefined || vpn.trim() === s.trusted_vpn}
            onclick={async () => {
              const range = vpn?.trim()
              if (range === undefined) return
              await set({ trusted_vpn: range })
              if (s?.trusted_vpn === range) { vpn = undefined; vpnHint = '' }
            }}>Save</button>
        </div>
        {#if vpnHint}<p class="fine" role="status">{vpnHint}</p>{/if}
      {/if}
      {#if typeof s.internet_enabled === 'boolean'}
        <div class="row"><span><b>Internet access</b><small>Let paired devices and approved partner servers connect away from home. The web player and admin page stay off the internet.</small></span>
          <Toggle on={s.internet_enabled} label="Internet access" onchange={v => set({ internet_enabled: v })} /></div>
      {:else if s.internet_enabled === null}
        <div class="row"><span><b>Internet access</b><small>Another remote connection is set up. Turn it off in Settings before switching.</small></span></div>
      {/if}
      {#if typeof s.away_days === 'number'}
        <label for="away-days"><b>Require a handshake</b><small>Renew automatically whenever a paired device reconnects. Off removes the deadline. Revoked devices stay blocked.</small></label>
        {@const custom = customDays || !intervals.includes(awayDays ?? s.away_days)}
        <div class="row">
          <select id="away-days" class="amp-field" value={custom ? 'custom' : String(awayDays ?? s.away_days)}
            onchange={e => {
              customDays = e.currentTarget.value === 'custom'
              awayDays = customDays ? undefined : Number(e.currentTarget.value)
            }}>
            {#each intervals as days}
              <option value={String(days)}>{days ? days + ' days' : 'Off'}</option>
            {/each}
            <option value="custom">Custom</option>
          </select>
          {#if custom}
            <input aria-label="Custom days" class="amp-field port" type="number" min="1" max="365" step="1"
              value={awayDays ?? (s.away_days || 7)} oninput={e => awayDays = e.currentTarget.valueAsNumber} />
          {/if}
          <button class="amp-btn" disabled={awayDays === undefined || !Number.isInteger(awayDays) || awayDays < (custom ? 1 : 0) || awayDays > 365 || awayDays === s.away_days}
            onclick={async () => {
              const days = awayDays
              if (days === undefined) return
              await set({ away_days: days })
              if (s?.away_days === days) { awayDays = undefined; customDays = false }
            }}>Save</button>
        </div>
      {/if}
      <div class="row"><label for="port"><b>Port</b><small>Change only if another app uses {s.port}.</small></label>
        <input id="port" class="amp-field port" inputmode="numeric" bind:value={port} onblur={savePort} onkeydown={e => e.key === 'Enter' && savePort()} /></div>
    </section>

    {#if s.update.available}
      <p class="upd">Update {s.update.version} is ready. <button class="link" onclick={() => open(`${s!.addresses[0]?.url ?? 'http://127.0.0.1:18790/'}#/addons`)}>Install it</button></p>
    {/if}
    {#if note}<p class="amp-error" role="status">{note}</p>{/if}

    {#if host}
      <div class="acts">
        <button class="amp-btn" onclick={() => hostDo('restart_server')}>Restart</button>
        <button class="amp-btn" onclick={() => hostDo('open_logs')}>Logs</button>
        <span class="grow"></span>
        <button class="amp-btn" onclick={() => hostDo('hide_launcher')}>Hide</button>
        <button class="amp-btn danger" onclick={() => hostDo('quit')}>Quit</button>
      </div>
      <details>
        <summary>Server backup and restore</summary>
        <p class="dim small">Move profiles, linked devices, server keys and library data. Keep your NAS files in place. Both actions stop the server. Keep your passphrase separately for restore.</p>
        <label>Backup passphrase (12 or more characters) <input type="password" autocomplete="off" maxlength="256" bind:value={password} /></label>
        <details>
          <summary>Remap NAS folders on restore (optional)</summary>
          <p class="dim small">Enter one original folder and its new mounted location per line. Use the same media and subfolders. Leave blank to keep the original paths.</p>
          <label>Original folder =&gt; new folder
            <textarea rows="3" maxlength="1000" spellcheck="false" placeholder="\\NAS\Media =&gt; /mnt/media" bind:value={maps}></textarea>
          </label>
        </details>
        <label>Repeat for backup only <input type="password" autocomplete="off" maxlength="256" bind:value={repeat} /></label>
        <div class="acts">
          <button class="amp-btn" disabled={Array.from(password).length < 12 || password !== repeat} onclick={() => migrate('backup_server')}>Back up server…</button>
          <button class="amp-btn danger" disabled={Array.from(password).length < 12} onclick={() => migrate('restore_server')}>Restore server…</button>
        </div>
      </details>
      <p class="dim small">Closing this window keeps the server running in the tray.</p>
    {/if}
  {/if}
</main>

<style>
  .pair { display: flex; flex-direction: column; gap: 8px; }
  .btns { display: flex; gap: 8px; flex-wrap: wrap; }
  .invite { display: flex; gap: 14px; align-items: flex-start; flex-wrap: wrap; }
  .invite img { background: white; padding: 6px; border-radius: var(--amp-radius); }
  .invite > div { flex: 1; min-width: 220px; display: flex; flex-direction: column; gap: 6px; }
  .invite input { width: 100%; box-sizing: border-box; font-size: 12px; }
  .code b { font: 800 22px var(--amp-mono, ui-monospace, monospace); letter-spacing: .12em; }
  .web { display: grid; grid-template-columns: auto 1fr; gap: 4px 12px; margin: 0; font-size: 13px; }
  .web dt { color: var(--amp-text-dim); }
  .web dd { margin: 0; overflow-wrap: anywhere; }
  .web code { font-size: 11px; }
  :global(body) { margin: 0; background: var(--amp-bg); color: var(--amp-text); font-family: var(--amp-font); }
  .launch { max-width: 520px; margin: 0 auto; padding: 20px; display: flex; flex-direction: column; gap: 16px; box-sizing: border-box; }
  header { display: flex; gap: 14px; align-items: center; }
  header img { border-radius: 14px; }
  h1 { margin: 0; font-size: 22px; }
  .state { display: flex; align-items: center; gap: 8px; font-size: 14px; color: var(--amp-text-muted); margin-top: 4px; }
  .dot { width: 10px; height: 10px; border-radius: 5px; background: var(--amp-ok); }
  .state.starting .dot { background: var(--amp-warn); }
  .state.error .dot { background: var(--amp-danger); }
  .msg { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: var(--amp-raised-low); font-size: 14px; }
  .msg.error { border: 1px solid var(--amp-danger); }
  .facts { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
  .facts div { display: flex; flex-direction: column; gap: 2px; padding: 10px; border-radius: var(--amp-radius); background: var(--amp-panel); }
  .facts b { font-size: 18px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .facts span { font-size: 12px; color: var(--amp-text-muted); }
  .big { min-height: 48px; font-size: 16px; }
  h2 { margin: 0 0 6px; }
  .addrs { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 6px; }
  .addrs li { display: flex; align-items: center; gap: 10px; padding: 8px 10px; border-radius: var(--amp-radius); background: var(--amp-panel); }
  .addrs .t { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .lbl { font-size: 12px; color: var(--amp-text-muted); }
  .qr { flex: none; padding: 0; border: 0; background: none; cursor: zoom-in; }
  .qr img, .bigqr img { display: block; background: white; /* QR codes need a white quiet zone in every skin */ padding: 4px; border-radius: var(--amp-radius); image-rendering: pixelated; }
  .bigqr { position: fixed; inset: 0; z-index: 1000; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px; border: 0; background: var(--amp-scrim); backdrop-filter: blur(6px); color: var(--amp-text); font: 600 15px var(--amp-font); cursor: zoom-out; }
  .bigqr img { width: min(70vw, 60vh); height: auto; padding: 16px; }
  .bigqr small { font-weight: 400; color: var(--amp-text-dim); overflow-wrap: anywhere; padding: 0 16px; }
  .addrs a { color: var(--amp-accent); font-size: 14px; overflow-wrap: anywhere; }
  .sw { display: flex; flex-direction: column; gap: 4px; }
  .row { display: flex; align-items: center; gap: 12px; padding: 10px 0; border-top: 1px solid var(--amp-line); }
  .row > span, .row > label { flex: 1; display: flex; flex-direction: column; gap: 2px; }
  small { font-size: 12px; color: var(--amp-text-muted); }
  .port { width: 90px; text-align: center; }
  .upd { margin: 0; font-size: 14px; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; }
  .grow { flex: 1; }
  .dim { color: var(--amp-text-muted); margin: 0; }
  .small { font-size: 12px; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
</style>
