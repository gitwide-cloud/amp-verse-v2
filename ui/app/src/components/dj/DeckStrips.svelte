<script lang="ts">
  // Pro · 6 decks (mockup): every deck as a strip. Decks 1 and 2 are A and B, the ones DJ⚡Ai
  // mixes. The engine has two decks today, so 3–6 wait for the DJ engine update.
  import { dj, time } from '../../lib/dj.svelte'
  const TONES = ['var(--amp-deck-a)', 'var(--amp-deck-b)', 'var(--amp-accent-violet)', 'var(--amp-accent-green)', 'var(--amp-danger)', 'var(--amp-gold)']
</script>

<section class="all" aria-label="All decks">
  <p class="lead"><b>ALL DECKS</b> DJ⚡Ai only mixes the decks in <span class="a">A</span> and <span class="b">B</span>; the rest are yours.</p>
  <div class="groups">
    {#each [[1, 2], [3, 4], [5, 6]] as pair}
      <div class="group">
        <span class="gname">DECKS {pair[0]} / {pair[1]}</span>
        {#each pair as n}
          {@const d = n === 1 ? 'a' : n === 2 ? 'b' : null}
          {@const s = d ? dj.deck(d) : null}
          {@const info = s?.song ? dj.songs[s.song] : undefined}
          <div class="strip" class:live={!!d} class:ina={n === 1} class:inb={n === 2} style:--c={TONES[n - 1]}>
            <div class="top">
              <span class="num">{n}</span>
              <div class="names">
                <b>{d ? info?.title ?? (s?.song ? 'Loading…' : 'Empty') : 'Empty'}</b>
                <span>{d && s?.song ? `${s.bpm ? Math.round(s.bpm * s.rate) : '–'} · ${info?.key ?? '–'} · −${time(Math.max(0, s.duration - s.seconds))}` : d ? '—' : 'Comes with the DJ engine update'}</span>
              </div>
              {#if d}<span class="slot">IN {d.toUpperCase()}</span>{/if}
            </div>
            <div class="bar"><span style:width="{s?.duration ? (s.seconds / s.duration) * 100 : 0}%"></span></div>
            <div class="row">
              <button disabled={!s?.song} onclick={() => d && dj.cue(d, 0)} aria-label="Cue deck {n}">CUE</button>
              <button class="play" disabled={!s?.song} onclick={() => d && dj.playPause(d)} aria-label="{s?.playing ? 'Pause' : 'Play'} deck {n}">{s?.playing ? '❚❚' : '▶'}</button>
              <input type="range" min="0" max="1" step="0.01" value={s?.fader ?? 0} disabled={!d} aria-label="Deck {n} volume" oninput={e => d && dj.fader(d, Number(e.currentTarget.value))} />
            </div>
          </div>
        {/each}
      </div>
    {/each}
  </div>
</section>

<style>
  .all { padding: 8px 24px 16px; display: flex; flex-direction: column; gap: 10px; }
  .lead { margin: 0; font-size: 13px; color: var(--amp-text-soft); }
  .lead b { letter-spacing: 1px; margin-right: 8px; color: var(--amp-text); }
  .a { color: var(--amp-deck-a); font-weight: 800; } .b { color: var(--amp-deck-b); font-weight: 800; }
  .groups { display: grid; grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)); gap: 12px; }
  .group { display: flex; flex-direction: column; gap: 10px; padding: 10px; border-radius: 16px; background: color-mix(in srgb, var(--amp-panel) 85%, transparent); border: 1px solid var(--amp-line); }
  .gname { font-size: 11px; font-weight: 800; letter-spacing: 1px; color: var(--amp-text-dim); }
  .strip { display: flex; flex-direction: column; gap: 8px; padding: 10px; border-radius: 12px; background: var(--amp-bg); border: 1px solid transparent; }
  .strip:not(.live) { opacity: .55; }
  .strip.ina, .strip.inb { border-color: var(--c); }
  .top { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .num { width: 26px; height: 26px; border-radius: 7px; display: grid; place-items: center; font-weight: 800; background: var(--c); color: var(--amp-bg-deep, var(--amp-bg)); flex: none; }
  .names { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .names b, .names span { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .names span { font-size: 11px; color: var(--amp-text-dim); }
  .slot { font-size: 11px; font-weight: 800; color: var(--c); }
  .bar { height: 6px; border-radius: 3px; background: color-mix(in srgb, var(--c) 20%, transparent); }
  .bar span { display: block; height: 100%; border-radius: 3px; background: var(--c); }
  .row { display: flex; align-items: center; gap: 6px; }
  .row button { height: 30px; min-width: 40px; border-radius: 8px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: inherit; font-size: 12px; font-weight: 800; cursor: pointer; }
  .row button:disabled { opacity: .45; cursor: default; }
  .row .play { background: var(--c); color: var(--amp-bg-deep, var(--amp-bg)); border: 0; }
  input[type=range] { flex: 1; accent-color: var(--c); }
</style>
