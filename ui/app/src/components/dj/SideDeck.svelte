<script lang="ts">
  // A Pro side deck (3–6, issue 360): art in a ring of the deck's colour, a mini overview coloured by
  // section with a playhead, CUE / play / volume / SYNC / LOOP, and Move to deck A or B.
  import { dj, time } from '../../lib/dj.svelte'
  import { call } from '../../lib/engine'
  import { sectionTone } from '../../lib/sections'
  let { slot }: { slot: 3 | 4 | 5 | 6 } = $props()
  const TONE: Record<number, string> = { 3: 'var(--amp-accent-violet)', 4: 'var(--amp-accent-green)', 5: 'var(--amp-danger)', 6: 'var(--amp-warn)' }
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
  // Mini waveform, 44 bars, section colours, played part dimmed (issue 360 mockup).
  const bars = $derived.by(() => {
    const d = s?.duration ?? 0
    if (!d || !s?.song) return Array.from({ length: 44 }, () => ({ h: 20, c: 'var(--amp-raised)' }))
    const peaks = dj.waveFor(String(slot) as '3' | '4' | '5' | '6', s.song)
    const marks = [{ seconds: info?.cueIn ?? 0, kind: 'intro' }, ...(info?.cues ?? [])].sort((p, q) => p.seconds - q.seconds)
    return Array.from({ length: 44 }, (_, i) => {
      const sec = ((i + 0.5) / 44) * d
      let tone = 'var(--amp-info)'; for (const m of marks) if (m.seconds <= sec) tone = sectionTone(m.kind) ?? tone
      const p = peaks?.length ? peaks[Math.min(peaks.length - 1, Math.floor((sec / d) * peaks.length))] : 0.6
      return { h: Math.round(25 + p * 75), c: sec < (s.seconds ?? 0) ? `color-mix(in srgb, ${tone} 40%, var(--amp-raised))` : tone }
    })
  })
  function volDrag(e: PointerEvent) {
    if (!s?.song) return
    const el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId)
    const set = (x: number) => { const r = el.getBoundingClientRect(); void dj.sideFader(slot, Math.min(1, Math.max(0, (x - r.left) / r.width))) }
    set(e.clientX)
    const move = (m: PointerEvent) => set(m.clientX)
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  function volKey(e: KeyboardEvent) {
    const v = s?.fader ?? 1, k = e.shiftKey ? 0.1 : 0.02
    if (e.key === 'ArrowUp' || e.key === 'ArrowRight') void dj.sideFader(slot, Math.min(1, v + k))
    else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') void dj.sideFader(slot, Math.max(0, v - k))
    else return
    e.preventDefault()
  }
  function cycleLoop() { const next = loopLen === 0 ? 4 : loopLen === 4 ? 8 : loopLen === 8 ? 16 : 0; void dj.sideLoop(slot, next) }
</script>

<section class="side" class:live={!!s?.song} style:--c={TONE[slot]} style:--main="var(--amp-deck-{moveTo})" aria-label="Deck {slot}">
  <div class="top"><span class="num">{slot}</span><span class="st">{status}</span></div>
  <span class="ring" role="img" aria-label="{info?.title ?? 'Empty'} cover art" style:background-image={art ? `url(${art})` : undefined}></span>
  <div class="names">
    <b>{info?.title ?? (s?.song ? 'Loading…' : 'Empty')}</b>
    <small>{s?.song ? `${s.bpm ? Math.round(s.bpm * s.rate) : '–'} · ${info?.key ?? '–'} · −${time(Math.max(0, (s.duration ?? 0) - (s.seconds ?? 0)))}` : 'Drop a song here'}</small>
  </div>
  <div class="wave" aria-label="Deck {slot} waveform">
    {#each bars as b}<span style:height="{b.h}%" style:background={b.c}></span>{/each}
    {#if s?.song}<i style:left="{at}%"></i>{/if}
  </div>
  <div class="row">
    <button class="t" disabled={!s?.song} onclick={() => dj.sideCue(slot)} aria-label="Cue deck {slot}">CUE</button>
    <button class="play" disabled={!s?.song} onclick={() => dj.sidePlayPause(slot)} aria-label="{s?.playing ? 'Pause' : 'Play'} deck {slot}">{s?.playing ? '❚❚' : '▶'}</button>
    <span class="vol" role="slider" tabindex="0" aria-label="Deck {slot} level" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((s?.fader ?? 1) * 100)} aria-disabled={!s?.song}
      onpointerdown={volDrag} onkeydown={volKey}><span style:width="{s?.song ? (s?.fader ?? 1) * 100 : 0}%"></span></span>
  </div>
  <div class="two">
    <button class="t" disabled={!s?.song} onclick={() => dj.sideSync(slot)} aria-label="Sync deck {slot}">SYNC</button>
    <button class="t" class:lit={loopLen > 0} disabled={!s?.song} onclick={cycleLoop} aria-label="Loop deck {slot}">{loopLen ? `LOOP ${loopLen}` : 'LOOP'}</button>
  </div>
  <button class="move" disabled={!s?.song} onclick={() => dj.sideMove(slot, moveTo)}>{moveTo === 'a' ? '◀ Move to deck A' : 'Move to deck B ▶'}</button>
</section>

<style>
  /* Issue 360 DJ Pro mockup: side decks 3 to 6. */
  .side { flex: 1; padding: 10px; border-radius: 14px; border: 1px solid var(--amp-line); background: var(--amp-panel); display: flex; flex-direction: column; gap: 8px; box-sizing: border-box; min-width: 0; }
  .side.live { border-color: color-mix(in srgb, var(--c) 45%, var(--amp-line)); }
  button { font: inherit; cursor: pointer; }
  button:disabled { cursor: default; }
  .top { display: flex; align-items: center; gap: 8px; }
  .num { width: 26px; height: 26px; border-radius: 7px; background: var(--c); color: var(--amp-on-accent); display: grid; place-items: center; font-weight: 800; flex: none; }
  .st { font-size: 11px; font-weight: 700; color: var(--amp-text-muted); }
  .ring { width: 66%; align-self: center; aspect-ratio: 1; border-radius: 50%; background: var(--amp-well) center/cover; box-shadow: 0 0 0 4px var(--amp-bg), 0 0 0 7px var(--amp-raised); margin: 7px 0; }
  .live .ring { box-shadow: 0 0 0 4px var(--amp-bg), 0 0 0 7px var(--c); background-color: color-mix(in srgb, var(--c) 40%, var(--amp-bg)); }
  .names { display: flex; flex-direction: column; min-width: 0; }
  .names b { font-size: 14px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .names small { font-size: 12px; color: var(--amp-text-muted); }
  .wave { height: 26px; display: flex; align-items: center; gap: 1px; position: relative; }
  .wave span { flex: 1; border-radius: 1px; }
  .wave i { position: absolute; top: -2px; bottom: -2px; width: 2px; background: var(--amp-text); }
  .row { display: flex; align-items: center; gap: 6px; }
  .t { height: 30px; padding: 0 8px; border-radius: 6px; border: 1px solid var(--amp-edge); background: transparent; color: var(--amp-text); font-size: 11px; font-weight: 800; }
  .t.lit { border-color: var(--amp-accent); background: color-mix(in srgb, var(--amp-accent) 18%, var(--amp-panel)); }
  .t:disabled, .play:disabled { opacity: .6; }
  .play { width: 30px; height: 30px; border-radius: 50%; border: 0; background: var(--c); color: var(--amp-on-accent); font-size: 11px; font-weight: 800; padding: 0; flex: none; }
  .vol { flex: 1; height: 4px; border-radius: 2px; background: var(--amp-raised); cursor: ew-resize; touch-action: none; padding: 6px 0; background-clip: content-box; }
  .vol span { display: block; height: 4px; border-radius: 2px; background: var(--amp-text-2); }
  .two { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 6px; }
  .move { height: 32px; border-radius: 8px; border: 1px solid var(--main); background: transparent; color: var(--main); font-size: 12px; font-weight: 800; }
  .move:disabled { opacity: .7; }
</style>
