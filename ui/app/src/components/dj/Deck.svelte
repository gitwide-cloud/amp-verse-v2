<script lang="ts">
  // One deck: song, platter, play and cue, eight cue pads, tempo fader with sync and key lock.
  import { Icon } from '@amp/kit'
  import Fader from './Fader.svelte'
  import Jog from './Jog.svelte'
  import { dj } from '../../lib/dj.svelte'
  interface Props { deck: 'a' | 'b', onload: () => void }
  let { deck, onload }: Props = $props()

  const RANGES = [8, 16, 50]
  let range = $state(8)
  const s = $derived(dj.deck(deck))
  const song = $derived(s?.song ? dj.songs[s.song] : undefined)
  const bpm = $derived(s?.bpm ? s.bpm * s.rate : null)
  const pct = $derived(s ? (s.rate - 1) * 100 : 0)
  const empty = $derived(!s?.song)
  const name = $derived(deck.toUpperCase())
  // Pad 1 is the song's cue-in point; pads 2–8 are its numbered cues. Colour follows the cue's kind.
  const pads = $derived(Array.from({ length: 8 }, (_, i) => {
    if (i === 0) return { index: 0, label: 'Cue in', kind: 'in' }
    const c = song?.cues.find(c => c.number === i)
    return c ? { index: i, label: c.label || `Cue ${i}`, kind: c.kind } : null
  }))
  const tone = (kind: string) => /drop/i.test(kind) ? 'var(--amp-danger)' : /break|build/i.test(kind) ? 'var(--amp-accent-violet)'
    : /intro|in/i.test(kind) ? 'var(--amp-accent-green)' : /outro|out/i.test(kind) ? 'var(--amp-info)' : `var(--amp-deck-${deck})`
  $effect(() => { if (s && Math.abs(pct) > range) range = RANGES.find(r => r >= Math.abs(pct)) ?? 50 })
</script>

<section data-part="deck" data-deck={deck} class="deck" style:--deck="var(--amp-deck-{deck})" style:--on-deck="var(--amp-on-deck-{deck})" aria-label="Deck {name}">
  <header>
    <span class="tag">{name}</span>
    <div class="song">
      {#if song}<b title={song.title}>{song.title}</b><span>{song.artist || 'Unknown artist'}</span>
      {:else if s?.song}<b>Loading…</b><span>&nbsp;</span>
      {:else}<b class="dim">No song</b><span>Load one to start</span>{/if}
    </div>
    <button class="load" onclick={onload}>Load</button>
  </header>

  <div class="facts">
    <span><b>{bpm ? bpm.toFixed(1) : '–'}</b> BPM</span>
    <span><b>{song?.key ?? '–'}</b> Key</span>
    <span class:shifted={Math.abs(pct) >= 0.05}><b>{pct >= 0 ? '+' : ''}{pct.toFixed(1)}%</b> Tempo</span>
  </div>

  <div class="body">
    <div class="left">
      <Jog {deck} seconds={s?.seconds ?? 0} duration={s?.duration ?? 0} playing={!!s?.playing} disabled={empty} ontap={() => dj.playPause(deck)} />
      <div class="transport">
        <button class="play" class:on={s?.playing} disabled={empty} onclick={() => dj.playPause(deck)} aria-label={s?.playing ? `Pause deck ${name}` : `Play deck ${name}`}>
          <Icon name={s?.playing ? 'pause' : 'play'} />
        </button>
        <button disabled={empty} onclick={() => dj.cue(deck, 0)} title="Back to the cue-in point">Cue</button>
        <button disabled={empty} onclick={() => dj.sync(deck)} title="Match tempo and beat to the other deck">Sync</button>
      </div>
    </div>
    <div class="tempo">
      <Fader vertical size={160} label="Tempo" min={1 - range / 100} max={1 + range / 100} step={0.0005} home={1}
        value={s?.rate ?? 1} tone="var(--deck)" show={v => `${v >= 1 ? '+' : ''}${((v - 1) * 100).toFixed(1)}`}
        oninput={v => dj.tempo(deck, v)} />
      <button class="small" onclick={() => (range = RANGES[(RANGES.indexOf(range) + 1) % RANGES.length])} title="Tempo fader range">±{range}%</button>
      <button class="small" class:on={s?.key_lock} aria-pressed={!!s?.key_lock} disabled={empty} onclick={() => dj.keyLock(deck, !s?.key_lock)} title="Keep the key when the tempo changes">Key lock</button>
    </div>
  </div>

  <div data-part="pads" class="pads" role="group" aria-label="Deck {name} cue pads">
    {#each pads as pad, i}
      {#if pad}
        <button style:--pad={tone(pad.kind)} disabled={empty} onclick={() => dj.cue(deck, pad.index)} title={pad.label}>
          <small>{i + 1}</small><span>{pad.label}</span>
        </button>
      {:else}
        <button class="unset" disabled title="No cue {i + 1} on this song yet. DJ marks cues when it prepares a song."><small>{i + 1}</small></button>
      {/if}
    {/each}
  </div>

  <div class="fx">
    <button class:on={(s?.echo_mix ?? 0) > 0} aria-pressed={(s?.echo_mix ?? 0) > 0} disabled={empty} onclick={() => dj.echo(deck, !((s?.echo_mix ?? 0) > 0))} title="Echo, ¾ beat">Echo</button>
    <button disabled={empty || !s?.playing} onclick={() => dj.brake(deck)} title="Stop like a turntable losing power">Brake</button>
  </div>
</section>

<style>
  .deck { display: flex; flex-direction: column; gap: 12px; padding: 14px; border-radius: var(--amp-radius-lg); background: var(--amp-panel);
    border: 1px solid var(--amp-line); border-top: 3px solid var(--deck); min-width: 0; }
  header { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .tag { flex: none; width: 30px; height: 30px; border-radius: 8px; display: grid; place-items: center; font-weight: 800; background: var(--deck); color: var(--on-deck); }
  .song { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .song b { font-size: 15px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .song b.dim { color: var(--amp-text-dim); }
  .song span { font-size: 12px; color: var(--amp-text-dim); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .facts { display: flex; gap: 14px; font-size: 11px; color: var(--amp-text-dim); text-transform: uppercase; letter-spacing: .05em; }
  .facts b { font-size: 15px; color: var(--amp-text); text-transform: none; letter-spacing: 0; font-variant-numeric: tabular-nums; margin-right: 3px; }
  .facts .shifted b { color: var(--deck); }
  .body { display: flex; gap: 12px; align-items: flex-start; }
  .left { flex: 1; display: flex; flex-direction: column; align-items: center; gap: 12px; min-width: 0; }
  .transport { display: flex; gap: 8px; }
  .tempo { display: flex; flex-direction: column; align-items: center; gap: 6px; }
  button { font: inherit; font-size: 13px; font-weight: 600; padding: 8px 12px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border);
    background: var(--amp-raised-low); color: var(--amp-text); cursor: pointer; }
  button:disabled { opacity: .4; cursor: default; }
  button.on { background: var(--deck); color: var(--on-deck); border-color: var(--deck); }
  button.small { font-size: 11px; padding: 5px 8px; }
  .load { flex: none; }
  .play { width: 52px; display: grid; place-items: center; }
  .pads { display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px; }
  .pads button { --pad: var(--deck); position: relative; height: 46px; padding: 4px 6px; text-align: left; display: flex; flex-direction: column; justify-content: flex-end;
    background: color-mix(in srgb, var(--pad) 22%, var(--amp-raised-low)); border-color: color-mix(in srgb, var(--pad) 55%, transparent); }
  .pads button:not(:disabled):active { background: var(--pad); color: var(--amp-bg-deep); }
  .pads button.unset { background: var(--amp-bg); border-style: dashed; border-color: var(--amp-line); }
  .pads small { position: absolute; top: 3px; left: 6px; font-size: 10px; opacity: .7; }
  .pads span { font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .fx { display: flex; gap: 8px; }
</style>
