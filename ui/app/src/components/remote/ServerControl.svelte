<script lang="ts">
  // Control your AMP Verse PC or server from this device (the phone app, or another PC).
  // Pair once with the code the server shows (Remote → Add a phone or PC), unlock with the control
  // password, then play, pause, skip, change the volume, run DJ⚡Ai's requests and start playlists there.
  // Everything goes through server.control, which the server checks against its allowlist.
  import { onMount } from 'svelte'
  import { Icon } from '@amp/kit'
  import { call, EngineError } from '../../lib/engine'

  interface Status { host: boolean, paired: boolean, address: string | null }
  interface PlayerState { state: 'playing' | 'paused' | 'stopped', song: string | null, queue_index: number | null }
  interface Pos { seconds: number, duration: number }
  interface Req { id: string, song: string, from?: string }
  interface List { id: string, name: string }
  let { say }: { say: (t: string) => void } = $props()

  let status: Status | null = $state(null)
  let pairing = $state('')
  let connecting = $state(false)
  let password = $state('')
  let unlocked = $state(false)
  let unlocking = $state(false)
  let st: PlayerState | null = $state(null)
  let pos: Pos | null = $state(null)
  let volume = $state(0.8)
  let titles: Record<string, string> = $state({})
  let requests: Req[] = $state([])
  let lists: List[] = $state([])
  let showLists = $state(false)
  let lost = $state(false)

  onMount(() => {
    load()
    const t = setInterval(() => { if (unlocked) refresh() }, 2000)
    return () => clearInterval(t)
  })
  async function load() {
    try { status = await call<Status>('server', 'remote_status') } catch { status = null }
  }

  // The pairing text is what the server's QR code holds: {"address","certificate","code"}.
  async function connect() {
    let p: { address?: string, certificate?: string, code?: string }
    try { p = JSON.parse(pairing.trim()) } catch { say('That isn\'t the pairing text. On your server open Remote → Add a phone or PC, then copy the pairing text.'); return }
    if (!p.address || !p.certificate || !p.code) { say('That pairing text is incomplete. Copy all of it from your server.'); return }
    connecting = true
    try { await call('server', 'connect', { address: p.address, certificate: p.certificate, code: p.code }); pairing = ''; await load(); say('Connected. Unlock it with the control password you set on the server.') }
    catch (e) {
      say(e instanceof EngineError && e.code === 'denied' ? 'This app can\'t connect to a server yet. It arrives with the next update.' : 'Couldn\'t connect. Make sure both are on the same Wi-Fi and the code is less than 10 minutes old.')
    }
    connecting = false
  }

  // Every command carries the control password; it stays in this page only, never saved.
  async function ctl<T>(engine: string, method: string, params: unknown = {}): Promise<T> {
    return call<T>('server', 'control', { engine, method, params, password })
  }
  async function unlock() {
    unlocking = true
    try { await ctl('player', 'state'); unlocked = true; lost = false; await refresh(); void loadLists() }
    catch (e) { say(e instanceof EngineError && e.code === 'denied' ? 'The server didn\'t accept that. Check the control password, and that control is on there (Remote → Control this device).' : 'Couldn\'t reach your server. Is it on, and on the same Wi-Fi?') }
    unlocking = false
  }
  async function refresh() {
    try {
      ;[st, pos] = await Promise.all([ctl<PlayerState>('player', 'state'), ctl<Pos>('player', 'position').catch(() => null)])
      requests = await ctl<Req[]>('dj.ai', 'requests').catch(() => [])
      lost = false
      for (const id of [st?.song, ...requests.map(r => r.song)]) if (id && !titles[id]) void title(id)
    } catch { lost = true }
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
  const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`
</script>

{#if status && !status.host}
  <section class="panel ctl" aria-labelledby="srv">
    <div class="shead">
      <span class="ico"><Icon name="server" size={18} /></span>
      <div class="titles">
        <h2 id="srv">Your AMP Verse server</h2>
        <span class="meta">{!status.paired ? 'Not connected' : !unlocked ? 'Connected · locked' : lost ? 'Can\'t reach it right now' : 'Connected'}</span>
      </div>
      {#if unlocked}<button class="amp-btn small" onclick={() => { unlocked = false; password = '' }}>Lock</button>{/if}
    </div>

    {#if !status.paired}
      <p class="hint">Control the music on your PC or server from here. On the server open <b>Remote → Add a phone or PC</b>, copy the pairing text it shows, and paste it below. Both need to be on the same Wi-Fi.</p>
      <textarea bind:value={pairing} rows="3" placeholder={'{"address": "192.168.1.20:…", "certificate": "…", "code": "…"}'} aria-label="Pairing text from your server"></textarea>
      <button class="amp-btn primary" disabled={!pairing.trim() || connecting} onclick={connect}>{connecting ? 'Connecting…' : 'Connect'}</button>

    {:else if !unlocked}
      <p class="hint">Type the control password you set on the server. It's kept on this screen only.</p>
      <form class="row" onsubmit={e => { e.preventDefault(); unlock() }}>
        <input type="password" autocomplete="current-password" bind:value={password} placeholder="Control password" aria-label="Control password for your server" />
        <button class="amp-btn primary" disabled={!password || unlocking}>{unlocking ? 'Unlocking…' : 'Unlock'}</button>
      </form>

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
    {/if}
  </section>
{/if}

<style>
  .panel { display: flex; flex-direction: column; gap: 12px; padding: 16px; border-radius: var(--amp-radius-lg); background: var(--amp-panel); border: 1px solid color-mix(in srgb, var(--amp-accent) 50%, transparent); min-width: 0; }
  .shead { display: flex; align-items: center; gap: 12px; }
  .ico { width: 38px; height: 38px; flex: none; display: flex; align-items: center; justify-content: center; border-radius: var(--amp-radius); background: var(--amp-raised-low); color: var(--amp-accent); }
  .titles { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 3px; }
  h2 { margin: 0; font: 700 18px var(--amp-font-display); }
  .meta { font-size: 12px; color: var(--amp-text-muted); }
  .hint { margin: 0; font-size: 13px; color: var(--amp-text-soft); }
  .dim { margin: 0; font-size: 13px; color: var(--amp-text-dim); }
  textarea, input[type=password] { box-sizing: border-box; width: 100%; font: 13px var(--amp-font); padding: 9px 11px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); resize: vertical; }
  .row { display: flex; gap: 8px; margin: 0; }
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
</style>
