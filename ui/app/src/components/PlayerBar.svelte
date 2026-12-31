<script lang="ts">
  // The player bar along the bottom of every screen. Drag the seek bar; it commits on release.
  import { onMount } from 'svelte'
  import BookNotes from './BookNotes.svelte'
  import { Icon } from '@amp/kit'
  import { clock, player } from '../lib/player.svelte'
  import { listen } from '../lib/engine'
  import RadioFeedback from '../components/RadioFeedback.svelte'
  import { likes } from '../lib/likes.svelte'
  import OutputPicker from './OutputPicker.svelte'
  import { desktopApp, openPlayerWindow } from '../lib/desktop-player.svelte'

  let { barHeight = $bindable(0) }: { barHeight?: number } = $props()

  // "Skipped ad · 0:45 · Undo" when the Player jumps over an ad (Podcasts, off by default).
  onMount(() => likes.start())
  let skipped: { start: number, end: number } | null = $state(null)
  let skipTimer: ReturnType<typeof setTimeout>
  onMount(() => {
    player.start()

    return listen(['player.skipped'], ev => {
      const d = ev.data as { start: number, end: number, reason: string }
      if (d.reason !== 'ad') return
      skipped = { start: d.start, end: d.end }; clearTimeout(skipTimer); skipTimer = setTimeout(() => (skipped = null), 6000)
    })
  })
  function undoSkip() { if (skipped) void player.seek(skipped.start); skipped = null }
  let dragging: number | null = $state(null)
  const shown = $derived(dragging ?? player.seconds)
  const pct = $derived(player.duration > 0 ? Math.min(100, (shown / player.duration) * 100) : 0)
  const playing = $derived(player.status === 'playing')
  const idle = $derived(!player.now)
  // ♡ for songs (issue 353); episodes and books don't have likes.
  const likable = $derived(player.now?.kind === 'song')
  const liked = $derived(!!player.now && likes.has(player.now.id))
  const heart = () => player.now && likes.toggle(player.now.id).catch(() => {})
</script>

{#if likes.error}<div class="skipped" data-part="toast" role="alert">{likes.error}<button onclick={() => likes.error = ''}>Dismiss</button></div>
{:else if skipped}<div class="skipped" data-part="toast" role="status">Skipped ad · {clock(skipped.end - skipped.start)} <button onclick={undoSkip}>Undo</button></div>{/if}
<section bind:offsetHeight={barHeight} class="bar" data-part="player-bar" aria-label="Player" class:idle>
  <div class="now">
    <span class="art-slot" data-part="art">{#if player.now?.art}<img style:object-fit={player.now.kind === 'book' ? 'contain' : undefined} src={player.now.art} alt="" data-amp-bind="art" />{:else}<span class="tile" aria-hidden="true">{player.now?.kind === 'book' ? '📖' : '♪'}</span>{/if}</span>
    <div class="text">
      <div class="title" data-testid="now-title" data-amp-bind="title">{#if player.now}{player.now.title}{:else}<span class="welcome" role="img" aria-label="Welcome to the AMP Universe">Welcome to the AMP<svg class="bolt" viewBox="0 0 60 100" aria-hidden="true"><path d="M44 0 L10 56 H30 L16 100 L52 40 H32 Z" /></svg> Universe</span>{/if}</div>
      <div class="artist" class:hint={!player.now}>{player.now ? player.now.artist : 'Pick a song or playlist to start'}</div>
    </div>
  {#if player.listSource?.kind==='smart' && !player.listSource.owner && player.now?.kind==='song' && player.listSource.songs.has(player.now.id)}
    <RadioFeedback id={player.listSource.id} song={player.now.id} title={player.now.title} compact={true}/>
  {/if}
    {#if likable}<button class="like" disabled={likes.busy} class:on={liked} aria-pressed={liked} aria-label={liked ? `Unlike ${player.now?.title}` : `Like ${player.now?.title}`} onclick={heart}>{liked ? '♥' : '♡'}</button>{/if}
  </div>

  <div class="middle">
    <div class="transport" data-part="transport">
      <button class="mode" class:on={player.shuffle} aria-label="Shuffle" aria-pressed={player.shuffle} title={player.shuffle ? 'Shuffle on' : 'Shuffle off'}
        onclick={() => player.setShuffle(!player.shuffle).catch(() => {})}><Icon name="shuffle" size={16} /></button>
      <button aria-label="Previous" onclick={() => player.previous().catch(() => {})} disabled={idle}><Icon name="previous" size={18} /></button>
      <button class="main" aria-label={playing ? 'Pause' : 'Play'} onclick={() => player.toggle().catch(() => {})} disabled={idle}>
        <Icon name={playing ? 'pause' : 'play'} size={22} />
      </button>
      <button aria-label="Next" onclick={() => player.next().catch(() => {})} disabled={idle}><Icon name="next" size={18} /></button>
      <button class="mode" class:on={player.repeat !== 'off'} title={player.repeat === 'off' ? 'Repeat off' : player.repeat === 'all' ? 'Repeat all' : 'Repeat one'}
        aria-label={player.repeat === 'off' ? 'Repeat off' : player.repeat === 'all' ? 'Repeat all' : 'Repeat one'}
        onclick={() => player.cycleRepeat().catch(() => {})}><Icon name={player.repeat === 'one' ? 'repeat-one' : 'repeat'} size={16} /></button>
    </div>
    <div class="seek" data-part="seek">
      <span class="time">{clock(shown)}</span>
      <input type="range" aria-label="Seek" min="0" max={Math.max(1, player.duration)} step="0.1" value={shown}
        style:--pct="{pct}%" disabled={idle || player.duration <= 0}
        oninput={e => (dragging = +e.currentTarget.value)}
        onchange={e => { const v = +e.currentTarget.value; dragging = null; player.seek(v).catch(() => {}) }} />
      <span class="time">{clock(player.duration)}</span>
    </div>
  </div>

  <div class="right">
  <label class="volume" data-part="volume">
    <span class="sr">Volume</span>
    <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 9v6h4l5 4V5L8 9z" /><path class="wave" d="M16 8.5a5 5 0 0 1 0 7" /></svg>
    <input type="range" min="0" max="1" step="0.01" value={player.volume} style:--pct="{player.volume * 100}%"
      oninput={e => player.setVolume(+e.currentTarget.value).catch(() => {})} />
  </label>
  <OutputPicker />
  {#if desktopApp()}<button class="popout" aria-label="Open the mini player" title="Mini player" onclick={() => openPlayerWindow('mini').catch(() => {})}>⧉</button>{/if}
  </div>
  <div class="thin" style:width="{pct}%" aria-hidden="true"></div>
  {#if player.song?.startsWith('book:') || player.now?.kind === 'episode'}<div class="book-row"><BookNotes /></div>{/if}
</section>

<style>
  .book-row { grid-column: 1 / -1; order: 5; }
  .transport .mode { color: var(--amp-text-dim); }
  /* The welcome line may wrap rather than cut off on a phone; the hint under it steps aside. */
  .title:has(.welcome) { white-space: normal; }
  @media (max-width: 720px) { .artist.hint { display: none; } }
  .bolt { width: .62em; height: 1.04em; margin: 0 .05em -.12em .04em; fill: var(--amp-gold); }
  .transport .mode.on { color: var(--amp-accent); }
  .skipped {
    position: fixed; left: 50%; bottom: calc(96px + var(--amp-safe-bottom, 0px)); transform: translateX(-50%); z-index: 40; display: flex; align-items: center; gap: 12px;
    padding: 8px 8px 8px 16px; border-radius: var(--amp-radius); background: var(--amp-raised); color: var(--amp-text);
    box-shadow: var(--amp-shadow-menu); font-size: 14px; animation: rise var(--amp-dur) var(--amp-ease-out);
  }
  .skipped button { border: 0; border-radius: var(--amp-radius-pill); padding: 6px 12px; background: none; color: var(--amp-accent); font: 700 14px var(--amp-font); cursor: pointer; }
  .skipped button:hover { background: var(--amp-raised-low); }
  @keyframes rise { from { opacity: 0; transform: translate(-50%, 8px) } }
  .bar {
    position: sticky; bottom: 0; z-index: 15; display: grid; grid-template-columns: minmax(180px, 1fr) minmax(280px, 2fr) minmax(140px, 1fr);
    align-items: center; gap: 16px; padding: 10px 18px calc(10px + var(--amp-safe-bottom, 0px)); background: var(--amp-panel); border-top: 1px solid var(--amp-line);
  }
  .now { display: flex; align-items: center; gap: 12px; min-width: 0; }
  .art-slot { display: flex; flex: none; }
  img, .tile { width: 68px; height: 68px; border-radius: 8px; flex: none; object-fit: cover; }
  .tile { display: grid; place-items: center; background: var(--amp-raised); color: var(--amp-text-dim); font-size: 20px; }
  .text { min-width: 0; }
  .title { font-weight: 700; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .artist { font-size: 13px; color: var(--amp-text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .middle { display: flex; flex-direction: column; align-items: center; gap: 4px; }
  .transport { display: flex; align-items: center; gap: 10px; }
  .transport button {
    width: 36px; height: 36px; border: 0; border-radius: 18px; background: none; color: var(--amp-text);
    display: grid; place-items: center; cursor: pointer;
  }
  .transport button.main { width: 56px; height: 56px; border-radius: 28px; background: var(--amp-text); color: var(--amp-on-text); }
  .transport button.main:disabled { opacity: .6; }
  .like { flex: none; width: 34px; height: 34px; border: 0; border-radius: 50%; background: none; color: var(--amp-text-muted); font-size: 20px; cursor: pointer; }
  .like.on { color: var(--amp-danger); }
  .popout { width: 34px; height: 34px; border-radius: 9px; border: 1px solid var(--amp-border); background: none; color: var(--amp-text); cursor: pointer; font-size: 16px; }
  .right { display: flex; align-items: center; gap: 14px; justify-self: end; }
  .transport button:disabled { opacity: .35; cursor: default; }
  .seek { display: flex; align-items: center; gap: 10px; width: 100%; }
  .time { font-size: 12px; color: var(--amp-text-muted); width: 44px; text-align: center; font-variant-numeric: tabular-nums; }
  input[type=range] {
    flex: 1; appearance: none; height: 4px; border-radius: 2px; cursor: pointer;
    background: linear-gradient(to right, var(--amp-accent) var(--pct), var(--amp-raised) var(--pct));
  }
  input[type=range]::-webkit-slider-thumb { appearance: none; width: 12px; height: 12px; border-radius: 6px; background: var(--amp-text); }
  input[type=range]::-moz-range-thumb { width: 12px; height: 12px; border: 0; border-radius: 6px; background: var(--amp-text); }
  input[type=range]:disabled { cursor: default; opacity: .5; }
  .volume { display: flex; align-items: center; gap: 8px; width: 130px; }
  .volume svg { width: 18px; height: 18px; fill: var(--amp-text-soft); flex: none; }
  .volume .wave { fill: none; stroke: var(--amp-text-soft); stroke-width: 2; stroke-linecap: round; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
  .thin { display: none; }

  @media (max-width: 720px) {
    /* Phones: a taller bar, about a tenth of the screen, that stays clear of the navigation buttons. */
    .bar { grid-template-columns: 1fr auto; gap: 12px; padding: 10px 14px calc(10px + var(--amp-safe-bottom, 0px)); min-height: calc(clamp(76px, 11vh, 120px) + var(--amp-safe-bottom, 0px)); box-sizing: border-box; }
    img, .tile { width: clamp(48px, 7vh, 72px); height: clamp(48px, 7vh, 72px); border-radius: 10px; }
    .transport button.main { width: clamp(48px, 6.5vh, 64px); height: clamp(48px, 6.5vh, 64px); border-radius: 50%; }
    .title { font-size: 16px; }
    .artist { font-size: 14px; }
    .seek, .volume, .transport button:not(.main), .right :global(.out) { display: none; }
    .middle { order: 2; }
    .thin { display: block; position: absolute; left: 0; top: 0; height: 3px; background: var(--amp-accent); }
  }
</style>
