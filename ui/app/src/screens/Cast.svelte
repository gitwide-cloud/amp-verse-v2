<script lang="ts">
  // Cast: send what's playing to OBS, other AMP Verse devices, network speakers (DLNA) and Chromecasts.
  // Each output has its own sync delay so speakers in different rooms line up.
  import { onMount } from 'svelte'
  import { Pill } from '@amp/kit'
  import type { Output } from '@amp/api/cast'
  import Fader from '../components/dj/Fader.svelte'
  import { call, listen } from '../lib/engine'

  let outputs: Output[] = $state([])
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let picked: Set<string> = $state(new Set())
  let finding = $state(false)
  let starting = $state(false)
  let note = $state('')
  let urls: Record<string, string> = $state({})
  let copied: string | null = $state(null)
  const sendTimers = new Map<string, ReturnType<typeof setTimeout>>()
  const held = new Map<string, number>()

  const kind = (o: Output) => o.id === 'obs' ? 'Browser source for OBS or other streaming apps'
    : o.id === 'amp' ? 'Another AMP Verse device or any browser on your network'
    : o.id.startsWith('dlna-') ? 'Speaker on your network (DLNA)' : 'Chromecast or Google speaker'
  const live = $derived(outputs.filter(o => o.active))

  function apply(next: Output[]) {
    const now = performance.now()
    outputs = next.map(o => (held.get(o.id) ?? 0) > now ? { ...o, ms: outputs.find(x => x.id === o.id)?.ms ?? o.ms } : o)
    for (const o of outputs) if (o.active && (o.id === 'obs' || o.id === 'amp') && !urls[o.id]) feed(o.id)
  }
  async function load(discover = false) {
    try { apply(await call<Output[]>('cast', 'outputs', discover ? { discover: true } : {})); phase = 'ready' }
    catch { if (!discover) phase = 'error'; else say('Couldn\'t search the network for speakers. Check that this computer is on the same network.') }
  }
  async function feed(id: string) {
    try { urls[id] = await call<string>('cast', id === 'obs' ? 'obs_feed_url' : 'amp_feed_url') } catch { /* shown when it starts */ }
  }
  onMount(() => {
    load()
    return listen(['cast.state', 'cast.outputs'], a => apply(a.data as Output[]))
  })

  let noteTimer: ReturnType<typeof setTimeout> | undefined
  function say(t: string) { note = t; clearTimeout(noteTimer); noteTimer = setTimeout(() => (note = ''), 8000) }

  async function find() { finding = true; await load(true); finding = false }
  function pick(id: string, on: boolean) { const next = new Set(picked); on ? next.add(id) : next.delete(id); picked = next }
  async function start(ids = [...picked]) {
    if (!ids.length) return
    starting = true
    try { apply(await call<Output[]>('cast', 'start', { outputs: ids })); picked = new Set() }
    catch {
      await load()
      const failed = ids.filter(id => !outputs.find(o => o.id === id)?.active).map(id => outputs.find(o => o.id === id)?.name ?? id)
      say(failed.length ? `Couldn't start casting to ${failed.join(', ')}. Make sure it's on and on the same network.` : 'Some outputs didn\'t start.')
    }
    starting = false
  }
  async function stop(output: string | null) {
    try { apply(await call<Output[]>('cast', 'stop', { output })); if (output) delete urls[output]; else urls = {} }
    catch { say('Couldn\'t stop casting. Try again.') }
  }
  function delay(o: Output, ms: number) {
    ms = Math.round(Math.max(-5000, Math.min(5000, ms)))
    outputs = outputs.map(x => x.id === o.id ? { ...x, ms } : x)
    held.set(o.id, performance.now() + 600)
    clearTimeout(sendTimers.get(o.id))
    sendTimers.set(o.id, setTimeout(() => call('cast', 'set_delay', { output: o.id, ms }).catch(() => say('Couldn\'t save that delay.')), 150))
  }
  async function copy(id: string) {
    try { await navigator.clipboard.writeText(urls[id]); copied = id; setTimeout(() => (copied = null), 1500) }
    catch { say('Couldn\'t copy. Select the address and copy it yourself.') }
  }
</script>

<div class="cast">
  <div class="bar">
    <div class="status">
      {#if live.length}<Pill tone="ok">Casting to {live.length}</Pill>{:else}<Pill>Not casting</Pill>{/if}
    </div>
    <span class="grow"></span>
    <button class="amp-btn" disabled={finding} onclick={find}>{finding ? 'Looking for speakers…' : 'Find speakers'}</button>
    {#if live.length}<button class="amp-btn" onclick={() => stop(null)}>Stop all</button>{/if}
    <button class="amp-btn primary" disabled={!picked.size || starting} onclick={() => start()}>{starting ? 'Starting…' : picked.size ? `Start casting to ${picked.size}` : 'Start casting'}</button>
  </div>
  <p class="hint">Whatever is playing (the player or the DJ) goes to every output that's on. Pick outputs, then Start casting.</p>
  {#if note}<p class="note" role="status">{note}</p>{/if}

  {#if phase === 'loading'}<p class="dim">Loading outputs…</p>
  {:else if phase === 'error'}<p class="dim">Couldn't reach Cast. <button class="link" onclick={() => load()}>Try again</button></p>
  {:else}
    <ul class="outputs">
      {#each outputs as o (o.id)}
        <li class:active={o.active} data-output={o.id}>
          <div class="head">
            {#if o.active}<span class="dot" aria-hidden="true"></span>
            {:else}<input type="checkbox" checked={picked.has(o.id)} onchange={e => pick(o.id, e.currentTarget.checked)} aria-label="Cast to {o.name}" />{/if}
            <div class="info"><b>{o.name}</b><span>{kind(o)}</span></div>
            {#if o.active}<Pill tone="ok">On</Pill><button class="amp-btn small" onclick={() => stop(o.id)}>Stop</button>
            {:else}<button class="amp-btn small" disabled={starting} onclick={() => start([o.id])}>Start</button>{/if}
          </div>
          {#if o.active && urls[o.id]}
            <div class="url">
              <span>{o.id === 'obs' ? 'Add this as a Browser source in OBS:' : 'Open this on the other device:'}</span>
              <code>{urls[o.id]}</code>
              <button class="amp-btn small" onclick={() => copy(o.id)}>{copied === o.id ? 'Copied' : 'Copy'}</button>
            </div>
          {/if}
          <div class="delay">
            <Fader label="Sync delay" min={-1000} max={1000} step={5} home={0} value={Math.max(-1000, Math.min(1000, o.ms))}
              show={() => `${o.ms > 0 ? '+' : ''}${o.ms} ms`} oninput={v => delay(o, v)} />
            <button class="amp-btn small" onclick={() => delay(o, o.ms - 10)} aria-label="10 ms earlier for {o.name}">−10</button>
            <button class="amp-btn small" onclick={() => delay(o, o.ms + 10)} aria-label="10 ms later for {o.name}">+10</button>
          </div>
        </li>
      {/each}
    </ul>
    <p class="fine">Sync delay: raise it if this output plays ahead of the others, lower it if it plays behind. Double-click the fader to reset.</p>
  {/if}
</div>

<style>
  .cast { flex: 1 1 100%; box-sizing: border-box; display: flex; flex-direction: column; gap: 12px; padding: 20px 24px 32px; max-width: 900px; }
  @media (max-width: 720px) { .cast { padding: 12px 12px 24px; } }
  .bar { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .grow { flex: 1; }
  .hint, .fine { margin: 0; font-size: 13px; color: var(--amp-text-dim); }
  .fine { font-size: 12px; }
  .note { margin: 0; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .dim { color: var(--amp-text-dim); font-size: 13px; }
  .outputs { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 8px; }
  li { display: flex; flex-direction: column; gap: 10px; padding: 14px; border-radius: var(--amp-radius); background: var(--amp-panel); border: 1px solid var(--amp-line); }
  li.active { border-color: var(--amp-ok, var(--amp-accent)); }
  .head { display: flex; align-items: center; gap: 12px; }
  .head input { width: 18px; height: 18px; accent-color: var(--amp-accent); }
  .dot { width: 10px; height: 10px; margin: 0 4px; border-radius: 50%; background: var(--amp-ok, var(--amp-accent)); box-shadow: 0 0 0 4px color-mix(in srgb, var(--amp-ok, var(--amp-accent)) 25%, transparent); }
  .info { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .info b { font-size: 15px; }
  .info span { font-size: 12px; color: var(--amp-text-dim); }
  .url { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; font-size: 12px; color: var(--amp-text-soft); }
  code { flex: 1 1 240px; padding: 6px 8px; border-radius: var(--amp-radius-sm); background: var(--amp-bg); font-size: 12px; user-select: all; overflow-wrap: anywhere; }
  .delay { display: flex; align-items: center; gap: 6px; }
  .delay :global(.fader) { flex: 1; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
</style>
