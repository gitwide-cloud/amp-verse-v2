<script lang="ts">
  // Cast, laid out like the "Cast" mockup: what's casting now, then a card per output (speakers, TVs,
  // other AMP Verse devices, OBS) with an on/off switch and its own sync delay so rooms line up.
  import { onMount } from 'svelte'
  import { Icon, type IconName } from '@amp/kit'
  import type { Output } from '@amp/api/cast'
  import Toggle from '../components/Toggle.svelte'
  import CastReceiver from '../components/CastReceiver.svelte'
  import { call, listen } from '../lib/engine'
  import { player } from '../lib/player.svelte'

  // Fields the engine may add (#99): what kind of output, a volume of its own, a note.
  type Out = Output & { kind?: string, volume?: number, note?: string }
  let outputs: Out[] = $state([])
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let finding = $state(false)
  let switching: Record<string, boolean> = $state({})
  let note = $state('')
  let urls: Record<string, string> = $state({})
  let copied: string | null = $state(null)
  const sendTimers = new Map<string, ReturnType<typeof setTimeout>>()
  const held = new Map<string, number>()

  const kindOf = (o: Out) => o.kind ?? (o.id === 'obs' ? 'obs' : o.id === 'amp' ? 'amp' : o.id.startsWith('dlna-') ? 'dlna' : o.id.startsWith('discord') ? 'discord' : 'chromecast')
  const KIND: Record<string, { label: string, icon: IconName }> = {
    obs: { label: 'Stream feed', icon: 'stream' },
    amp: { label: 'AMP Verse Cast', icon: 'server' },
    dlna: { label: 'DLNA', icon: 'tv' },
    chromecast: { label: 'Google Cast', icon: 'speaker' },
    discord: { label: 'Discord bot', icon: 'chat' },
  }
  const info = (o: Out) => KIND[kindOf(o)] ?? { label: kindOf(o), icon: 'globe' as IconName }
  const live = $derived(outputs.filter(o => o.active))

  function apply(next: Out[]) {
    const now = performance.now()
    outputs = next.map(o => {
      const output = o.id === 'amp' ? { ...o, name: 'Local network stream' } : o
      return (held.get(o.id) ?? 0) > now ? { ...output, ms: outputs.find(x => x.id === o.id)?.ms ?? o.ms } : output
    })
    for (const o of outputs) if (o.active && (o.id === 'obs' || o.id === 'amp') && !urls[o.id]) feed(o.id)
  }
  async function load(discover = false) {
    try { apply(await call<Out[]>('cast', 'outputs', discover ? { discover: true } : {})); phase = 'ready' }
    catch { if (!discover) phase = 'error'; else say('Couldn\'t search the network for devices. Check that this computer is on the same network.') }
  }
  async function feed(id: string) {
    try { urls[id] = await call<string>('cast', id === 'obs' ? 'obs_feed_url' : 'amp_feed_url') } catch { /* shown when it starts */ }
  }
  onMount(() => {
    player.start()
    load()
    return listen(['cast.state', 'cast.outputs'], a => apply(a.data as Out[]))
  })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }

  async function find() { finding = true; await load(true); finding = false }
  async function turn(o: Out, on: boolean) {
    switching[o.id] = true
    try {
      if (on) apply(await call<Out[]>('cast', 'start', { outputs: [o.id] }))
      else { apply(await call<Out[]>('cast', 'stop', { output: o.id })); delete urls[o.id] }
    } catch {
      await load()
      say(on ? `Couldn't start casting to ${o.name}. Make sure it's on and on the same network.` : `Couldn't stop ${o.name}. Try again.`)
    }
    switching[o.id] = false
  }
  async function stopAll() {
    try { apply(await call<Out[]>('cast', 'stop', { output: null })); urls = {} } catch { say('Couldn\'t stop casting. Try again.') }
  }
  function delay(o: Out, ms: number) {
    ms = Math.round(Math.max(-5000, Math.min(5000, ms)))
    outputs = outputs.map(x => x.id === o.id ? { ...x, ms } : x)
    held.set(o.id, performance.now() + 600)
    clearTimeout(sendTimers.get(o.id))
    sendTimers.set(o.id, setTimeout(() => call('cast', 'set_delay', { output: o.id, ms }).catch(() => say('Couldn\'t save that delay.')), 150))
  }
  function volume(o: Out, v: number) {
    outputs = outputs.map(x => x.id === o.id ? { ...x, volume: v } : x)
    clearTimeout(sendTimers.get(`v${o.id}`))
    sendTimers.set(`v${o.id}`, setTimeout(() => call('cast', 'set_volume', { output: o.id, volume: v }).catch(() => say('Couldn\'t change that volume.')), 120))
  }
  async function copy(id: string) {
    try { await navigator.clipboard.writeText(urls[id]); copied = id; setTimeout(() => (copied = null), 1500) }
    catch { say('Couldn\'t copy. Select the address and copy it yourself.') }
  }
  const signed = (ms: number) => `${ms > 0 ? '+' : ms < 0 ? '−' : ''}${Math.abs(ms)} ms`
  const foot = (o: Out) => o.note ?? (o.ms === 0 ? 'Plays with the main mix' : o.ms > 0 ? `Plays ${o.ms} ms after the main mix` : `Plays ${-o.ms} ms ahead of the main mix`)
</script>

<div class="cast">
  <header class="head">
    <div class="titles">
      <h1>Cast</h1>
      <p class="sub">Receive music from your other devices, or send what's playing to speakers, TVs, other AMP Verse devices and OBS.</p>
    </div>
    <div class="acts">
      <a class="amp-btn dashed" href="#/addons">+ Add service</a>
      <button class="amp-btn primary" disabled={finding} onclick={find}>{finding ? 'Looking…' : 'Find devices'}</button>
    </div>
  </header>

  <CastReceiver />

  <h2 class="sect">Send</h2>
  <section class="panel now" aria-label="Casting now">
    {#if live.length}
      <span class="art" aria-hidden="true">{#if player.now?.art}<img src={player.now.art} alt="" />{/if}</span>
      <div class="titles">
        <span class="amp-label">Casting now · {live.length} {live.length === 1 ? 'output' : 'outputs'}</span>
        <b>{player.now ? `${player.now.title}${player.now.artist ? ` · ${player.now.artist}` : ''}` : 'Nothing playing yet'}</b>
        <span class="meta">{player.now ? (player.status === 'playing' ? 'Playing now' : 'Paused') : 'Press play and it goes to every output that\'s on'}</span>
      </div>
      <button class="amp-btn stop" onclick={stopAll}>Stop all</button>
    {:else}
      <div class="titles">
        <span class="amp-label">Not casting</span>
        <b>Turn on an output below</b>
        <span class="meta">Whatever is playing, from the player or the DJ, goes to every output that's on.</span>
      </div>
    {/if}
  </section>

  {#if note}<p class="note" role="status">{note}</p>{/if}

  {#if phase === 'loading'}<p class="dim">Loading outputs…</p>
  {:else if phase === 'error'}<p class="dim">Couldn't reach Cast. <button class="link" onclick={() => load()}>Try again</button></p>
  {:else}
    <ul class="grid">
      {#each outputs as o (o.id)}
        {@const k = info(o)}
        <li class="panel card" class:on={o.active} data-output={o.id}>
          <div class="chead">
            <span class="ico"><Icon name={k.icon} size={18} stroke={1.8} /></span>
            <div class="titles">
              <b>{o.name}</b>
              <span class="meta">{k.label} · <span class:playing={o.active}>{switching[o.id] ? 'Switching…' : o.active ? 'Playing' : 'Off'}</span></span>
            </div>
            <Toggle on={o.active} label="Cast to {o.name}" disabled={!!switching[o.id]} onchange={on => turn(o, on)} />
          </div>
          <div class="line">
            <span class="lbl">Delay</span>
            <button class="step" onclick={() => delay(o, o.ms - 10)} aria-label="10 ms earlier for {o.name}"><Icon name="minus" size={14} /></button>
            <button class="val" class:live={o.active} ondblclick={() => delay(o, 0)} title="Double-click to reset" aria-label="Delay for {o.name}: {signed(o.ms)}. Double-click to reset">{signed(o.ms)}</button>
            <button class="step" onclick={() => delay(o, o.ms + 10)} aria-label="10 ms later for {o.name}"><Icon name="plus" size={14} /></button>
          </div>
          {#if o.volume !== undefined}
            <label class="line">
              <span class="lbl">Volume</span>
              <input class="vol" type="range" min="0" max="1" step="0.01" value={o.volume} oninput={e => volume(o, Number(e.currentTarget.value))} aria-label="Volume for {o.name}" />
            </label>
          {/if}
          {#if o.active && urls[o.id]}
            <div class="url">
              <span class="meta">{o.id === 'obs' ? 'Add this as a Browser source in OBS:' : 'Open this on the other device:'}</span>
              <div class="row"><code>{urls[o.id]}</code><button class="amp-btn small" onclick={() => copy(o.id)}>{copied === o.id ? 'Copied' : 'Copy'}</button></div>
            </div>
          {:else}
            <p class="foot">{o.id === 'obs' && !o.active ? 'Turn it on to get the address for OBS' : o.id === 'amp' && !o.active ? 'Turn on to get a link for another device on your network.' : foot(o)}</p>
          {/if}
        </li>
      {/each}
      <li class="add">
        <a href="#/addons">
          <span class="plus"><Icon name="plus" size={18} /></span>
          <b>Add service</b>
          <span class="meta">Sonos, AirPlay, Snapcast, internet radio, Twitch… each one is an add-on.</span>
        </a>
      </li>
    </ul>
    <p class="fine">Delay: raise it if a device plays ahead of the others, lower it if it plays behind. Double-click the number to reset.</p>
  {/if}
</div>

<style>
  .cast { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 16px; padding: 24px 24px 32px; min-width: 0; }
  @media (max-width: 720px) { .cast { padding: 12px 12px 24px; } }
  .head { display: flex; align-items: flex-start; gap: 12px; flex-wrap: wrap; }
  .head > .titles { flex: 1 1 320px; }
  h1 { margin: 0; font: 700 30px/1.15 var(--amp-font-display); }
  .sub { margin: 6px 0 0; color: var(--amp-text-muted); font-size: 14px; }
  .acts { display: flex; gap: 8px; flex-wrap: wrap; }
  .acts a { text-decoration: none; }
  .dashed { border-style: dashed; }
  .panel { background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: var(--amp-radius-lg); }
  .titles { min-width: 0; display: flex; flex-direction: column; gap: 2px; }
  .meta { font-size: 12px; color: var(--amp-text-muted); }

  .now { display: flex; align-items: center; gap: 14px; padding: 14px 16px; }
  .now .titles { flex: 1; }
  .now b { font: 700 16px var(--amp-font-display); }
  .art { width: 52px; height: 52px; flex: none; border-radius: var(--amp-radius); overflow: hidden; background: color-mix(in srgb, var(--amp-accent) 55%, var(--amp-raised)); }
  .art img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .stop { border: 0; background: color-mix(in srgb, var(--amp-danger) 16%, transparent); color: var(--amp-danger-soft); }

  .grid { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(280px, 1fr)); gap: 12px; }
  .card { padding: 16px; display: flex; flex-direction: column; gap: 12px; min-width: 0; }
  .card.on { border-color: color-mix(in srgb, var(--amp-accent) 50%, transparent); }
  .chead { display: flex; align-items: center; gap: 12px; }
  .chead .titles { flex: 1; }
  .chead b { font-size: 15px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .ico { width: 38px; height: 38px; flex: none; display: flex; align-items: center; justify-content: center; border-radius: var(--amp-radius); background: var(--amp-raised-low); color: var(--amp-text-muted); }
  .card.on .ico { color: var(--amp-accent); }
  .playing { color: var(--amp-ok); }
  .line { display: flex; align-items: center; gap: 10px; }
  .lbl { width: 56px; flex: none; font-size: 13px; color: var(--amp-text-soft); }
  .step { width: 36px; height: 32px; flex: none; display: flex; align-items: center; justify-content: center; border: 1px solid var(--amp-border); border-radius: var(--amp-radius-sm); background: transparent; color: var(--amp-text); cursor: pointer; }
  .step:hover { background: var(--amp-raised-low); }
  .val { flex: 1; border: 0; background: none; font: 700 16px var(--amp-font); color: var(--amp-text-muted); font-variant-numeric: tabular-nums; cursor: default; }
  .val.live { color: var(--amp-accent); }
  .vol { flex: 1; accent-color: var(--amp-accent); }
  .foot { margin: 0; font-size: 12px; color: var(--amp-text-muted); }
  .url { display: flex; flex-direction: column; gap: 6px; }
  .row { display: flex; gap: 6px; align-items: center; }
  code { flex: 1; min-width: 0; padding: 6px 8px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); font-size: 12px; user-select: all; overflow-wrap: anywhere; }
  .add a { height: 100%; min-height: 160px; box-sizing: border-box; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 6px; padding: 16px; text-align: center; text-decoration: none; color: var(--amp-text); border: 1px dashed var(--amp-border); border-radius: var(--amp-radius-lg); }
  .add a:hover { background: var(--amp-raised-low); }
  .plus { width: 36px; height: 36px; display: flex; align-items: center; justify-content: center; border-radius: 50%; background: var(--amp-raised-low); color: var(--amp-accent); }

  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .fine { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .dim { color: var(--amp-text-dim); font-size: 13px; margin: 0; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  .sect { margin: 8px 0 -4px; font-size: 18px; }
</style>
