<script lang="ts">
  // A Pro side deck (3–6, issue 360): art in a ring of the deck's colour, a mini overview coloured by
  // section with a playhead, CUE / play / volume / SYNC / LOOP, and Move to deck A or B.
  import { dj, time } from '../../lib/dj.svelte'
  import { call } from '../../lib/engine'
  import { sectionTone } from '../../lib/sections'
  let { slot }: { slot: 3 | 4 | 5 | 6 } = $props()
  const TONE: Record<number, string> = { 3: 'var(--amp-accent-violet)', 4: 'var(--amp-accent-green)', 5: 'var(--amp-danger)', 6: 'var(--amp-info)' }
  const x = $derived(dj.side(slot))
  const s = $derived(x?.deck)
  const info = $derived(s?.song ? dj.songs[s.song] : undefined)
  const moveTo = $derived<'a' | 'b'>(slot % 2 === 1 ? 'a' : 'b')
  const loopLen = $derived(x?.loop_beats ?? 0)
  let art: string | null = $state(null)
  $effect(() => {
    const id = s?.song; art = null; if (!id) return
    let live = true
    call<string>('library', 'artwork', { id, size: 128 }).then(a => { if (live) art = a }).catch(() => {})
    return () => { live = false }
  })
  const segs = $derived.by(() => {
    const d = s?.duration ?? 0; if (!d || !info) return []
    const marks = [{ seconds: info.cueIn ?? 0, kind: 'intro' }, ...info.cues].sort((p, q) => p.seconds - q.seconds)
    return marks.map((m, i) => ({ left: (m.seconds / d) * 100, width: (((marks[i + 1]?.seconds ?? d) - m.seconds) / d) * 100, tone: sectionTone(m.kind) ?? TONE[slot] }))
  })
  const at = $derived(s?.duration ? ((s.seconds ?? 0) / s.duration) * 100 : 0)
  const status = $derived(!s?.song ? 'EMPTY' : s.playing ? 'PLAYING' : 'LOADED')
  function cycleLoop() { const next = loopLen === 0 ? 4 : loopLen === 4 ? 8 : loopLen === 8 ? 16 : 0; void dj.sideLoop(slot, next) }
</script>

<section class="side" style:--c={TONE[slot]} aria-label="Deck {slot}">
  <div class="top">
    <span class="num">{slot}</span><span class="st" class:on={status === 'PLAYING'}>{status}</span>
  </div>
  <div class="row1">
    <span class="ring" style:background-image={art ? `url(${art})` : undefined} aria-hidden="true"></span>
    <div class="names">
      <b>{info?.title ?? (s?.song ? 'Loading…' : 'No song')}</b>
      <small>{s?.song ? `${info?.artist ?? ''} · ${s.bpm ? Math.round(s.bpm * s.rate) : '–'} · ${info?.key ?? '–'} · −${time(Math.max(0, (s.duration ?? 0) - (s.seconds ?? 0)))}` : 'Load one with 3–6 ▾ in the browser'}</small>
    </div>
  </div>
  <div class="wave" aria-hidden="true">
    {#each segs as g}<span style:left="{g.left}%" style:width="{g.width}%" style:--t={g.tone}></span>{/each}
    <i style:left="{at}%"></i>
  </div>
  <div class="ctl">
    <button disabled={!s?.song} onclick={() => dj.sideCue(slot)} aria-label="Cue deck {slot}">CUE</button>
    <button class="play" disabled={!s?.song} onclick={() => dj.sidePlayPause(slot)} aria-label="{s?.playing ? 'Pause' : 'Play'} deck {slot}">{s?.playing ? '❚❚' : '▶'}</button>
    <button disabled={!s?.song} onclick={() => dj.sideSync(slot)} aria-label="Sync deck {slot}">SYNC</button>
    <button class:lit={loopLen > 0} disabled={!s?.song} onclick={cycleLoop} aria-label={loopLen ? `Loop deck ${slot}, ${loopLen} beats. Change` : `Loop deck ${slot}`}>LOOP{loopLen ? ` ${loopLen}` : ''}</button>
  </div>
  <input type="range" min="0" max="1" step="0.01" value={s?.fader ?? 1} disabled={!s?.song} aria-label="Deck {slot} volume" style:--pct="{(s?.fader ?? 1) * 100}%" oninput={e => dj.sideFader(slot, +e.currentTarget.value)} />
  <button class="move" disabled={!s?.song} onclick={() => dj.sideMove(slot, moveTo)}>{moveTo === 'a' ? '◀ Move to deck A' : 'Move to deck B ▶'}</button>
</section>

<style>
  .side { display: flex; flex-direction: column; gap: 8px; padding: 12px; border-radius: 14px; border: 1px solid var(--amp-line); background: color-mix(in srgb, var(--amp-panel) 88%, transparent); width: 220px; box-sizing: border-box; }
  .top { display: flex; align-items: center; gap: 8px; }
  .num { width: 24px; height: 24px; border-radius: 7px; display: grid; place-items: center; background: var(--c); color: var(--amp-bg-deep); font-weight: 800; font-size: 13px; }
  .st { font: 800 10px var(--amp-font); letter-spacing: 1px; color: var(--amp-text-dim); }
  .st.on { color: var(--c); }
  .row1 { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .ring { width: 48px; height: 48px; flex: none; border-radius: 50%; border: 3px solid var(--c); background: var(--amp-raised) center/cover; }
  .names { min-width: 0; display: flex; flex-direction: column; }
  .names b, .names small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .names b { font-size: 13px; }
  .names small { font-size: 11px; color: var(--amp-text-muted); }
  .wave { position: relative; height: 18px; border-radius: 4px; background: var(--amp-raised); overflow: hidden; }
  .wave span { position: absolute; top: 3px; bottom: 3px; background: color-mix(in srgb, var(--t) 70%, transparent); }
  .wave i { position: absolute; top: 0; bottom: 0; width: 2px; background: var(--amp-text); }
  .ctl { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 4px; }
  .ctl button, .move { height: 28px; border-radius: 7px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: 800 10px var(--amp-font); cursor: pointer; }
  .ctl .play { background: var(--c); color: var(--amp-bg-deep); border: 0; font-size: 11px; }
  .ctl .lit { border-color: var(--amp-accent); color: var(--amp-accent); }
  button:disabled { opacity: .45; cursor: default; }
  input[type=range] { appearance: none; height: 4px; border-radius: 2px; background: linear-gradient(to right, var(--c) var(--pct), var(--amp-raised) var(--pct)); }
  input[type=range]::-webkit-slider-thumb { appearance: none; width: 12px; height: 12px; border-radius: 6px; background: var(--amp-text); }
  .move { font-size: 11px; }
</style>
