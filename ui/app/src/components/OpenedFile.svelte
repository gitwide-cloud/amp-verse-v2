<script lang="ts">
  // A music file opened from outside AMP Verse (Android's "Open with", Explorer/Finder) with one of
  // three choices (issue 168):
  //   AMP Player   plays it now in the Player, nothing imported;
  //   AMP Preview  pauses what's playing and plays just this file in a small card; closing the
  //                card picks up what was playing. Nothing is imported or changed;
  //   Load to DJ   puts it on an empty deck (asks which one if both decks are busy).
  import { onMount } from 'svelte'
  import { Dialog, Icon } from '@amp/kit'
  import { hostCommand, inApp } from '@amp/api'
  import { call, listen } from '../lib/engine'
  import { clock } from '../lib/player.svelte'

  type Mode = 'player' | 'preview' | 'dj'
  interface Opened { mode: Mode, path: string, name: string }
  interface PreviewState { state: 'playing' | 'paused' | 'stopped', seconds: number, duration: number }

  let preview: (Opened & PreviewState) | null = $state(null)
  let askDeck: Opened | null = $state(null)
  let toast = $state('')
  let toastTimer: ReturnType<typeof setTimeout>
  function say(t: string) { toast = t; clearTimeout(toastTimer); toastTimer = setTimeout(() => (toast = ''), 3500) }
  const soon = (what: string) => `${what} from outside the app needs the latest AMP Verse on this device and your server.`
  const missing = (e: unknown) => /not_implemented|not implemented|unknown method|bad_params/i.test(String((e as Error)?.message ?? e)) || (e as { code?: string })?.code === 'not_implemented'

  async function handle(o: Opened) {
    if (!o?.path) return
    if (o.mode === 'player') {
      try { await call('player', 'play_file', { path: o.path }); location.hash = '#/music' } catch (e) { say(missing(e) ? soon('Playing a file') : (e as Error).message) }
    } else if (o.mode === 'preview') {
      try {
        await call('player', 'preview', { path: o.path })
        preview = { ...o, state: 'playing', seconds: 0, duration: 0 }
      } catch (e) { say(missing(e) ? soon('Previewing a file') : (e as Error).message) }
    } else {
      await loadDeck(o, 'empty')
    }
  }
  async function loadDeck(o: Opened, deck: 'empty' | 'A' | 'B') {
    try {
      const r = await call<{ deck: 'A' | 'B' }>('dj', 'load_file', { path: o.path, deck })
      askDeck = null; location.hash = '#/dj'; say(`Loaded on Deck ${r?.deck ?? deck}`)
    } catch (e) {
      const m = (e as Error).message
      if (/both decks|no empty deck/i.test(m)) askDeck = o
      else say(missing(e) ? soon('Loading a file to DJ') : m)
    }
  }
  async function control(action: 'pause' | 'resume') {
    try { await call('player', 'preview_control', { action }) } catch (e) { say((e as Error).message) }
  }
  async function seek(seconds: number) {
    try { await call('player', 'preview_control', { action: 'seek', seconds }) } catch { /* ignore */ }
  }
  async function closePreview(resume = true) {
    const was = preview; preview = null
    try { await call('player', 'preview_stop', { resume_main: resume }) } catch { /* already over */ }
    return was
  }
  // From the card: keep listening in the Player, or send it to DJ.
  async function toPlayer() { const o = await closePreview(false); if (o) await handle({ ...o, mode: 'player' }) }
  async function toDj() { const o = await closePreview(true); if (o) await handle({ ...o, mode: 'dj' }) }

  onMount(() => {
    const stops = [
      listen(['host.open_file'], a => void handle(a.data as Opened)),
      listen(['player.preview'], a => {
        const d = a.data as PreviewState
        if (!preview) return
        if (d.state === 'stopped') { preview = null; return }
        preview = { ...preview, ...d }
      }),
    ]
    // A file that opened the app (cold start) waits in the host until the screens are ready.
    if (inApp()) hostCommand<Opened | null>('take_opened_file', {}).then(o => { if (o) void handle(o) }).catch(() => {})
    return () => stops.forEach(s => s())
  })
</script>

{#if preview}
  <div class="pv" role="region" aria-label="Preview">
    <span class="tag">Preview</span>
    <div class="t"><b>{preview.name}</b><span>Not added to your library</span></div>
    <button class="pp" aria-label={preview.state === 'playing' ? 'Pause preview' : 'Play preview'}
      onclick={() => control(preview!.state === 'playing' ? 'pause' : 'resume')}><Icon name={preview.state === 'playing' ? 'pause' : 'play'} size={18} /></button>
    <input class="seek" type="range" aria-label="Preview position" min="0" max={Math.max(1, preview.duration)} step="0.1" value={preview.seconds}
      style:--pct="{preview.duration ? (preview.seconds / preview.duration) * 100 : 0}%" onchange={e => seek(+e.currentTarget.value)} />
    <span class="time">{clock(preview.seconds)} / {clock(preview.duration)}</span>
    <div class="acts">
      <button class="amp-btn small" onclick={toPlayer}>Play in Player</button>
      <button class="amp-btn small" onclick={toDj}>Load to DJ</button>
      <button class="amp-btn small primary" onclick={() => closePreview(true)}>Done</button>
    </div>
  </div>
{/if}

<Dialog open={askDeck !== null} title="Both decks are busy" onclose={() => (askDeck = null)}>
  <p>Which deck should <b>{askDeck?.name}</b> go on? The song on it now is replaced.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (askDeck = null)}>Cancel</button>
    <button class="amp-btn" onclick={() => loadDeck(askDeck!, 'A')}>Deck A</button>
    <button class="amp-btn primary" onclick={() => loadDeck(askDeck!, 'B')}>Deck B</button>
  {/snippet}
</Dialog>

{#if toast}<div class="toast" role="status">{toast}</div>{/if}

<style>
  .pv {
    position: fixed; left: 50%; transform: translateX(-50%); bottom: calc(var(--amp-phone-bar, 96px) + 12px); z-index: 75;
    width: min(460px, calc(100vw - 20px)); display: grid; grid-template-columns: 1fr auto; gap: 8px 10px; align-items: center;
    padding: 12px 14px; border-radius: var(--amp-radius-lg); background: var(--amp-raised); border: 1px solid var(--amp-accent);
    box-shadow: var(--amp-shadow-menu); animation: up var(--amp-dur) var(--amp-ease-out);
  }
  .tag { grid-column: 1 / -1; font: var(--amp-label); letter-spacing: var(--amp-label-spacing); text-transform: uppercase; color: var(--amp-accent); }
  .t { min-width: 0; display: flex; flex-direction: column; }
  .t b { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .t span { font-size: 12px; color: var(--amp-text-muted); }
  .pp { width: 44px; height: 44px; border-radius: 22px; border: 0; display: grid; place-items: center; background: var(--amp-text); color: var(--amp-on-text); cursor: pointer; }
  .seek { width: 100%; accent-color: var(--amp-accent); }
  .time { font-size: 12px; color: var(--amp-text-muted); font-variant-numeric: tabular-nums; }
  .acts { grid-column: 1 / -1; display: flex; gap: 6px; flex-wrap: wrap; justify-content: flex-end; }
  .toast { position: fixed; left: 50%; transform: translateX(-50%); bottom: calc(var(--amp-phone-bar, 96px) + 12px); z-index: 80; padding: 10px 16px; border-radius: var(--amp-radius); background: var(--amp-raised); color: var(--amp-text); box-shadow: var(--amp-shadow-menu); font-size: 14px; }
  @keyframes up { from { opacity: 0; transform: translate(-50%, 8px) } }
</style>
