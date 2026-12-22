<script lang="ts">
  // The platter: a ring for how far through the song, a mark that turns like a record at 33⅓ rpm
  // while playing, and the time left in the middle. Tap to play or pause.
  import { time } from '../../lib/dj.svelte'
  interface Props { seconds: number, duration: number, playing: boolean, deck: 'a' | 'b', ontap: () => void, disabled?: boolean }
  let { seconds, duration, playing, deck, ontap, disabled = false }: Props = $props()
  const R = 46, C = 2 * Math.PI * R
  const done = $derived(duration > 0 ? Math.min(1, seconds / duration) : 0)
  const left = $derived(Math.max(0, duration - seconds))
  const ending = $derived(duration > 0 && left < 30)
</script>

<button data-part="jog" class="jog" class:ending style:--deck="var(--amp-deck-{deck})" onclick={ontap} {disabled}
  aria-label={playing ? `Pause deck ${deck.toUpperCase()}` : `Play deck ${deck.toUpperCase()}`}>
  <svg viewBox="0 0 100 100" aria-hidden="true">
    <circle cx="50" cy="50" r={R} class="groove" />
    <circle cx="50" cy="50" r={R} class="done" stroke-dasharray="{C * done} {C}" transform="rotate(-90 50 50)" />
    <g transform="rotate({(seconds * 200) % 360} 50 50)"><line x1="50" y1="12" x2="50" y2="22" class="mark" /></g>
  </svg>
  <span class="mid">
    <b>{duration ? `-${time(left)}` : '--:--'}</b>
    <small>{playing ? 'Playing' : duration ? 'Paused' : 'Empty'}</small>
  </span>
</button>

<style>
  .jog { position: relative; width: min(100%, 190px); aspect-ratio: 1; border-radius: 50%; border: 0; padding: 0; cursor: pointer;
    background: radial-gradient(circle at 50% 50%, var(--amp-panel) 0 52%, var(--amp-bg-deep) 53% 100%); color: var(--amp-text); }
  .jog:disabled { cursor: default; opacity: .6; }
  .jog:focus-visible { outline: 2px solid var(--deck); outline-offset: 3px; }
  svg { position: absolute; inset: 0; width: 100%; height: 100%; }
  .groove { fill: none; stroke: var(--amp-raised); stroke-width: 4; }
  .done { fill: none; stroke: var(--deck); stroke-width: 4; stroke-linecap: round; }
  .mark { stroke: var(--deck); stroke-width: 3; stroke-linecap: round; }
  .mid { position: absolute; inset: 0; display: grid; place-content: center; text-align: center; gap: 2px; }
  b { font-size: 22px; font-variant-numeric: tabular-nums; }
  small { font-size: 11px; color: var(--amp-text-dim); text-transform: uppercase; letter-spacing: .08em; }
  .ending b { color: var(--amp-danger-soft); }
</style>
