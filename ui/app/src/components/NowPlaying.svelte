<script lang="ts">
  // The big player at the top of Music.
  import { onMount } from 'svelte'
  import { Icon } from '@amp/kit'
  import { clock, player } from '../lib/player.svelte'
  import SongActions from './SongActions.svelte'

  onMount(() => player.start())
  let playbackError = $state('')
  let dragging: number | null = $state(null)
  const shown = $derived(dragging ?? player.seconds)
  const pct = $derived(player.duration > 0 ? Math.min(100, (shown / player.duration) * 100) : 0)
  const playing = $derived(player.status === 'playing')
  const idle = $derived(!player.now)
</script>

<section class="np" data-part="now-playing" aria-label="Now playing">
  <div class="art" data-part="art">{#if player.now?.art}<img style:object-fit={player.now.kind === 'book' ? 'contain' : undefined} src={player.now.art} alt="" />{:else}<span aria-hidden="true">{player.now?.kind === 'book' ? '📖' : '♪'}</span>{/if}</div>
  <div class="side">
    <div class="amp-label np-label">{idle ? 'NOTHING PLAYING' : player.now?.kind === 'book' ? 'BOOKSHELF' : player.now?.kind === 'episode' ? 'PODCAST' : 'NOW PLAYING'}</div>
    <h1 class="amp-display" data-testid="now-title" data-amp-bind="title">{#if player.now}{player.now.title}{:else}<span class="welcome" role="img" aria-label="Welcome to the AMP Universe">Welcome to the AMP<svg class="bolt" viewBox="0 0 60 100" aria-hidden="true"><path d="M44 0 L10 56 H30 L16 100 L52 40 H32 Z" /></svg> Universe</span>{/if}</h1>
    <div class="artist">{player.now ? player.now.artist : 'Choose a song, playlist or podcast below.'}</div>
    {#if player.now && player.now.kind === 'song'}<div class="songacts"><SongActions id={player.now.id} title={player.now.title} artist={player.now.artist} size={40} /></div>{/if}

    <div class="seek" data-part="seek">
      <span class="time">{clock(shown)}</span>
      <input type="range" aria-label="Seek" min="0" max={Math.max(1, player.duration)} step="0.1" value={shown} style:--pct="{pct}%"
        disabled={idle || player.duration <= 0}
        oninput={e => (dragging = +e.currentTarget.value)}
        onchange={e => { const v = +e.currentTarget.value; dragging = null; player.seek(v).catch(() => {}) }} />
      <span class="time">{clock(player.duration)}</span>
    </div>

    <div class="controls" data-part="transport">
      <button class="side-btn" class:lit={player.shuffle} aria-label="Shuffle" aria-pressed={player.shuffle} disabled={idle} onclick={() => player.setShuffle(!player.shuffle).catch(() => {})}><Icon name="shuffle" size={18} /></button>
      <button aria-label="Previous" disabled={idle} onclick={() => player.previous().catch(() => {})}><Icon name="previous" size={22} /></button>
      <button class="main" aria-label={playing ? 'Pause' : 'Play'} disabled={idle} onclick={() => { playbackError = ''; player.toggle().catch(e => playbackError = e.message || 'Could not start playback.') }}><Icon name={playing ? 'pause' : 'play'} size={28} /></button>
      <button aria-label="Next" disabled={idle} onclick={() => player.next().catch(() => {})}><Icon name="next" size={22} /></button>
      <button class="side-btn" class:lit={player.repeat !== 'off'} aria-label="Repeat: {player.repeat}" disabled={idle} onclick={() => player.cycleRepeat().catch(() => {})}><Icon name="repeat" size={18} /></button>
      <span class="vsep" aria-hidden="true"></span>
      <label class="volume" data-part="volume"><span class="sr">Volume</span>
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9z" /></svg>
        <input type="range" min="0" max="1" step="0.01" value={player.volume} style:--pct="{player.volume * 100}%" oninput={e => player.setVolume(+e.currentTarget.value).catch(() => {})} />
      </label>
    </div>
  </div>
  {#if playbackError}<div class="amp-error" role="alert">{playbackError}</div>{/if}
</section>

<style>
  /* Issue 360 Music mockup: violet card with the song's colours, orange label, centred transport. */
  .np { border: 1px solid var(--amp-line); background: radial-gradient(120% 140% at 85% 20%, color-mix(in srgb, var(--amp-accent-violet) 30%, transparent), transparent 60%), linear-gradient(120deg, color-mix(in srgb, var(--amp-accent-violet) 22%, var(--amp-panel)), color-mix(in srgb, var(--amp-accent-violet) 10%, var(--amp-bg))) !important; border-radius: 16px !important; padding: 20px !important; }
  .np-label { color: var(--amp-accent) !important; }
  .controls { justify-content: center; }
  .side-btn { width: 36px !important; height: 36px !important; color: var(--amp-text-soft) !important; }
  .side-btn.lit { color: var(--amp-accent) !important; }
  .vsep { width: 1px; height: 26px; background: var(--amp-edge); margin: 0 8px; }
  .volume { margin-left: 0 !important; width: 130px !important; }
  .bolt { width: .62em; height: 1.04em; margin: 0 .05em -.12em .04em; fill: var(--amp-gold); }
  .np { display: flex; gap: 24px; align-items: center; padding: 24px; border-radius: var(--amp-radius-xl); background: linear-gradient(135deg, var(--amp-panel), var(--amp-bg)); flex-wrap: wrap; }
  .art { width: 200px; height: 200px; flex: none; border-radius: 18px; overflow: hidden; background: var(--amp-raised); display: grid; place-items: center; font-size: 56px; color: var(--amp-text-dim); box-shadow: var(--amp-shadow-art); }
  .art img { width: 100%; height: 100%; object-fit: cover; }
  .side { flex: 1 1 320px; min-width: 0; display: flex; flex-direction: column; gap: 6px; }
  h1 { margin: 0; font-size: 44px; font-weight: 800; line-height: 1.1; overflow-wrap: anywhere; }
  .artist { color: var(--amp-text-soft); font-size: 16px; }
  .songacts { display: flex; margin-top: 4px; }
  .seek { display: flex; align-items: center; gap: 10px; margin-top: 14px; }
  .time { font-size: 12px; color: var(--amp-text-muted); width: 44px; text-align: center; font-variant-numeric: tabular-nums; }
  input[type=range] { flex: 1; appearance: none; height: 5px; border-radius: 3px; cursor: pointer; background: linear-gradient(to right, var(--amp-accent) var(--pct), var(--amp-raised) var(--pct)); }
  input[type=range]::-webkit-slider-thumb { appearance: none; width: 14px; height: 14px; border-radius: 7px; background: var(--amp-text); }
  input[type=range]::-moz-range-thumb { width: 14px; height: 14px; border: 0; border-radius: 7px; background: var(--amp-text); }
  input:disabled { opacity: .5; cursor: default; }
  .controls { display: flex; align-items: center; gap: 14px; margin-top: 6px; }
  .controls > button { width: 44px; height: 44px; border: 0; border-radius: 22px; background: none; color: var(--amp-text); display: grid; place-items: center; cursor: pointer; }
  .controls > button.main { width: 60px; height: 60px; border-radius: 30px; background: var(--amp-text); color: var(--amp-on-text); }
  .controls > button:disabled { opacity: .35; cursor: default; }
  .volume { margin-left: auto; display: flex; align-items: center; gap: 8px; width: 170px; }
  .volume svg { width: 18px; height: 18px; fill: var(--amp-text-soft); flex: none; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
  @media (max-width: 720px) {
    .np { padding: 16px; gap: 14px; justify-content: center; text-align: center; }
    .art { width: min(62vw, 240px); height: min(62vw, 240px); }
    h1 { font-size: 24px; }
    .controls { justify-content: center; }
    .songacts { justify-content: center; }
    .volume { display: none; }
  }
</style>
