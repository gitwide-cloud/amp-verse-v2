<script lang="ts">
  // The mini, micro and toast player windows of the desktop app (issue 360). Each is its own
  // always-on-top window showing what the Player is doing; drag anywhere on the empty space.
  import { onMount } from 'svelte'
  import { Icon, Logo } from '@amp/kit'
  import { clock, player } from '../lib/player.svelte'
  import { likes } from '../lib/likes.svelte'
  import { openPlayerWindow, closePlayerWindow } from '../lib/desktop-player.svelte'
  let { kind }: { kind: 'mini' | 'micro' | 'toast' } = $props()
  onMount(() => { player.start(); return likes.start() })
  const playing = $derived(player.status === 'playing')
  const pct = $derived(player.duration > 0 ? Math.min(100, (player.seconds / player.duration) * 100) : 0)
  const liked = $derived(!!player.now && likes.has(player.now.id))
  const go = (p: Promise<unknown>) => p.catch(() => {})
</script>

{#snippet art(size: number)}
  {#if player.now?.art}<img src={player.now.art} alt="" style:width="{size}px" style:height="{size}px" data-tauri-drag-region />
  {:else}<span class="tile" style:width="{size}px" style:height="{size}px" aria-hidden="true" data-tauri-drag-region>♪</span>{/if}
{/snippet}

{#if kind === 'mini'}
  <main class="mini" data-tauri-drag-region>
    <header data-tauri-drag-region><Logo size={16} /><span class="grow" data-tauri-drag-region></span>
      <button aria-label="Switch to the micro player" title="Micro player" onclick={() => openPlayerWindow('micro')}>▭</button>
      <button aria-label="Open AMP Verse" title="Open AMP Verse" onclick={() => openPlayerWindow('main')}>⤢</button>
      <button aria-label="Close the mini player" title="Close" onclick={() => closePlayerWindow()}>✕</button></header>
    <div class="big" data-tauri-drag-region>{@render art(300)}</div>
    <div class="names"><b>{player.now?.title ?? 'Nothing playing'}</b><small>{player.now?.artist ?? 'Pick something in AMP Verse'}</small></div>
    <div class="seek"><span>{clock(player.seconds)}</span>
      <input type="range" aria-label="Seek" min="0" max={Math.max(1, player.duration)} step="0.1" value={player.seconds} style:--pct="{pct}%" disabled={!player.now} onchange={e => go(player.seek(+e.currentTarget.value))} />
      <span>{clock(player.duration)}</span></div>
    <div class="row">
      {#if player.now?.kind === 'song'}<button class="ghost" class:on={liked} disabled={likes.busy} aria-pressed={liked} aria-label={liked ? 'Unlike' : 'Like'} onclick={() => go(likes.toggle(player.now!.id))}>{liked ? '♥' : '♡'}</button>{:else}<span class="ghost"></span>{/if}
      <button aria-label="Previous" disabled={!player.now} onclick={() => go(player.previous())}><Icon name="previous" size={18} /></button>
      <button class="main" aria-label={playing ? 'Pause' : 'Play'} disabled={!player.now} onclick={() => go(player.toggle())}><Icon name={playing ? 'pause' : 'play'} size={22} /></button>
      <button aria-label="Next" disabled={!player.now} onclick={() => go(player.next())}><Icon name="next" size={18} /></button>
      <span class="ghost"></span>
    </div>
    {#if likes.error}<small class="amp-error" role="alert">{likes.error}</small>{/if}
    <label class="vol"><span class="sr">Volume</span>
      <input type="range" min="0" max="1" step="0.01" value={player.volume} style:--pct="{player.volume * 100}%" oninput={e => go(player.setVolume(+e.currentTarget.value))} /></label>
  </main>
{:else if kind === 'micro'}
  <main class="micro" data-tauri-drag-region>
    {@render art(44)}
    <div class="names" data-tauri-drag-region><b>{player.now?.title ?? 'Nothing playing'}</b><small>{player.now?.artist ?? ''}</small></div>
    <button aria-label="Previous" disabled={!player.now} onclick={() => go(player.previous())}><Icon name="previous" size={16} /></button>
    <button class="main" aria-label={playing ? 'Pause' : 'Play'} disabled={!player.now} onclick={() => go(player.toggle())}><Icon name={playing ? 'pause' : 'play'} size={18} /></button>
    <button aria-label="Next" disabled={!player.now} onclick={() => go(player.next())}><Icon name="next" size={16} /></button>
    <button aria-label="Switch to the mini player" title="Mini player" onclick={() => openPlayerWindow('mini')}>⤢</button>
    <button aria-label="Close the micro player" title="Close" onclick={() => closePlayerWindow()}>✕</button>
    <span class="line" style:width="{pct}%" aria-hidden="true"></span>
  </main>
{:else}
  <main class="toast" role="status" data-tauri-drag-region>
    {@render art(60)}
    <div class="names"><span class="kick">Now playing</span><b>{player.now?.title ?? ''}</b><small>{player.now?.artist ?? ''}</small></div>
  </main>
{/if}

<style>
  main { background: var(--amp-bg); overflow: hidden; box-sizing: border-box; height: 100vh; color: var(--amp-text); font-family: var(--amp-font); user-select: none; }
  button { border: 0; background: none; color: var(--amp-text); cursor: pointer; display: grid; place-items: center; width: 34px; height: 34px; border-radius: 50%; font-size: 15px; }
  button:hover:not(:disabled) { background: var(--amp-raised-low); }
  button:disabled { opacity: .4; cursor: default; }
  .main { width: 52px; height: 52px; background: var(--amp-text); color: var(--amp-on-text); }
  .main:hover:not(:disabled) { background: var(--amp-text); filter: brightness(.9); }
  img, .tile { border-radius: 8px; object-fit: cover; flex: none; }
  .tile { display: grid; place-items: center; background: var(--amp-raised); color: var(--amp-text-dim); font-size: 22px; }
  .names { min-width: 0; display: flex; flex-direction: column; }
  .names b, .names small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .names small { color: var(--amp-text-muted); font-size: 13px; }
  .grow { flex: 1; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
  input[type=range] { flex: 1; appearance: none; height: 4px; border-radius: 2px; background: linear-gradient(to right, var(--amp-accent) var(--pct), var(--amp-raised) var(--pct)); }
  input[type=range]::-webkit-slider-thumb { appearance: none; width: 12px; height: 12px; border-radius: 6px; background: var(--amp-text); }
  .mini { display: flex; flex-direction: column; gap: 10px; padding: 10px 16px 16px; border: 1px solid var(--amp-line); }
  .mini header { display: flex; align-items: center; gap: 2px; }
  .mini header button { width: 28px; height: 28px; font-size: 13px; color: var(--amp-text-muted); }
  .big { display: flex; justify-content: center; }
  .big :global(img), .big :global(.tile) { width: 100% !important; height: auto !important; aspect-ratio: 1; max-height: 230px; max-width: 230px; }
  .mini .names { text-align: center; }
  .mini .names b { font-size: 17px; }
  .seek { display: flex; align-items: center; gap: 8px; font-size: 11px; color: var(--amp-text-muted); font-variant-numeric: tabular-nums; }
  .row { display: flex; align-items: center; justify-content: space-between; }
  .ghost { width: 34px; color: var(--amp-text-muted); font-size: 19px; }
  .ghost.on { color: var(--amp-danger); }
  .vol { display: flex; }
  .micro { position: relative; display: flex; align-items: center; gap: 6px; padding: 10px 8px 10px 10px; border: 1px solid var(--amp-line); border-radius: 10px; overflow: hidden; }
  .micro .names { flex: 1; font-size: 13px; }
  .micro .names small { font-size: 11px; }
  .micro .main { width: 38px; height: 38px; }
  .micro button:not(.main) { width: 28px; height: 28px; }
  .line { position: absolute; left: 0; top: 0; height: 2px; background: var(--amp-accent); }
  .toast { display: flex; align-items: center; gap: 12px; padding: 12px; border: 1px solid var(--amp-accent); border-radius: 12px; background: var(--amp-panel); }
  .kick { font: 800 10px var(--amp-font); letter-spacing: 1.2px; text-transform: uppercase; color: var(--amp-accent); }
</style>
