<script lang="ts">
  // The mockup's big deck ring: played part in the deck colour, the rest split into the song's
  // sections (from its cues), the time left in the middle and where you are in the song.
  import { dj, section, time } from '../../lib/dj.svelte'
  import { spectrum } from '../../lib/sections'
  import { call } from '../../lib/engine'
  interface Props { deck: 'a' | 'b', badge: string, size?: number }
  let { deck, badge, size = 250 }: Props = $props()
  const s = $derived(dj.deck(deck))
  const songId = $derived(s?.song)
  const info = $derived(s?.song ? dj.songs[s.song] : undefined)
  const dur = $derived(s?.duration ?? 0)
  const at = $derived(dur ? Math.min(1, (s?.seconds ?? 0) / dur) : 0)
  // The song's cover in the middle of the ring (issue 360), under a dark fade.
  let art: string | null = $state(null)
  $effect(() => {
    const id = songId; art = null
    if (!id) return
    let live = true
    call<string>('library', 'artwork', { id, size: 256 }).then(a => { if (live) art = a }).catch(() => {})
    return () => { live = false }
  })
  const marks = $derived(spectrum(info?.sections ?? [], dur, s?.song ? dj.energy[s.song] : []))
  const ring = $derived.by(() => {
    if (!dur) return 'var(--amp-raised)'
    const stops = marks.map((m, i) => {
      const start = m.seconds / dur * 100
      const end = (marks[i + 1]?.seconds ?? dur) / dur * 100
      const dim = `color-mix(in srgb, ${m.tone} 40%, var(--amp-raised))`
      const head = Math.max(start, Math.min(end, at * 100))
      return `${dim} ${start}% ${head}%, ${m.tone} ${head}% ${end}%`
    })
    return `conic-gradient(${stops.join(', ')})`
  })
  const left = $derived(dur ? `−${time(Math.max(0, dur - (s?.seconds ?? 0)))}` : '–:––')
  const where = $derived(s?.song ? (s.playing ? section(info, s.seconds, s.bpm ? s.bpm * s.rate : null) : `${section(info, s.seconds, null).split(' · ')[0] || 'READY'} · cued`) : 'EMPTY')

  let held = $state(false)
  let turn = $state(0)
  let finish: (() => void) | undefined
  let pending = Promise.resolve()
  $effect(() => {
    const id = songId
    turn = 0
    return () => { if (id) finish?.() }
  })
  function nudge(e: KeyboardEvent) {
    const song = songId
    if (!song || held) return
    const step = e.key === 'ArrowRight' || e.key === 'ArrowUp' ? 1
      : e.key === 'ArrowLeft' || e.key === 'ArrowDown' ? -1 : 0
    if (!step) return
    e.preventDefault()
    const delta = step * 0.1
    turn += delta * 2 * Math.PI / 1.8
    pending = pending.then(async () => {
      await call('dj', 'scratch', { deck, song, delta, release: false })
      await call('dj', 'scratch', { deck, song, delta: 0, release: true })
    }).catch(() => {})
  }
  function grab(e: PointerEvent) {
    const song = songId
    if (!song || held || e.button !== 0) return
    const el = e.currentTarget as HTMLElement
    const box = el.getBoundingClientRect()
    const angle = (p: PointerEvent) => {
      const x = p.clientX - box.left - box.width / 2
      const y = p.clientY - box.top - box.height / 2
      return Math.hypot(x, y) < 8 ? null : Math.atan2(y, x)
    }
    el.setPointerCapture(e.pointerId)
    held = true
    let last = angle(e), delta = 0, frame = 0
    const send = (release = false) => {
      const data = { deck, song, delta, release }
      delta = 0
      pending = pending.then(() => call('dj', 'scratch', data)).then(() => {}, () => { if (finish === up) up() })
    }
    const move = (p: PointerEvent) => {
      if (p.pointerId !== e.pointerId) return
      const next = angle(p)
      if (next !== null && last !== null) {
        const diff = next - last
        const radians = Math.atan2(Math.sin(diff), Math.cos(diff))
        turn += radians
        delta += radians * 1.8 / (2 * Math.PI)
        if (!frame) frame = requestAnimationFrame(() => { frame = 0; send() })
      }
      last = next
    }
    const keep = setInterval(() => send(), 600)
    const up = (p?: PointerEvent) => {
      if (p && p.pointerId !== e.pointerId) return
      clearInterval(keep)
      cancelAnimationFrame(frame)
      el.removeEventListener('pointermove', move)
      el.removeEventListener('lostpointercapture', up)
      window.removeEventListener('blur', upOnBlur)
      held = false
      finish = undefined
      send(true)
    }
    const upOnBlur = () => up()
    finish = up
    el.addEventListener('pointermove', move)
    el.addEventListener('lostpointercapture', up)
    window.addEventListener('blur', upOnBlur)
    send()
  }
</script>

<div data-part="jog" class={['ring', { small: size < 160, playing: s?.playing, held, loaded: !!songId }]}
  role="slider" aria-label="{badge} vinyl" aria-valuemin={0} aria-valuemax={dur}
  aria-valuenow={at * dur} aria-valuetext={left} aria-disabled={!songId} tabindex={songId ? 0 : -1}
  onkeydown={nudge} style:--c="var(--amp-deck-{deck})" style:--on="var(--amp-on-deck-{deck})" style:--size="{size}px" onpointerdown={grab}>
  {#key songId}
  <div class="vinyl" style:background={ring} style:rotate="{turn}rad">
    {#if art}<span class="cover" style:background-image="url({art})"></span>{:else}<span class="cover blank"></span>{/if}
  </div>
  {/key}
  <div class="face" role="img" aria-label="{info?.title ?? 'No song'} cover art">
    <span class="fade"></span>
    <span class="left">{left}</span>
    <span class="where">{where}</span>
  </div>
  <span class="badge">{badge}</span>
</div>

<style>
  /* Issue 360 mockup: ring 250 (Simple) or 200 (Pro), art face, time in Space Grotesk. */
  .ring { position: relative; width: var(--size); height: var(--size); border-radius: 50%; flex: none; transition: box-shadow 300ms; }
  .ring.playing { box-shadow: 0 0 calc(var(--size) / 4) color-mix(in srgb, var(--c) 28%, transparent); }
  .face { position: absolute; inset: calc(var(--size) * .056); border-radius: 50%; overflow: hidden; display: flex; flex-direction: column; align-items: center; justify-content: flex-end; gap: 2px; padding-bottom: calc(var(--size) * .136); box-sizing: border-box; }
  .loaded:focus-visible { outline: 2px solid var(--c); outline-offset: 3px; }
  .loaded { touch-action: none; user-select: none; cursor: grab; }
  .held { cursor: grabbing; }
  .vinyl { position: absolute; inset: 0; border-radius: 50%; }
  @media (prefers-reduced-motion: no-preference) {
    .vinyl { animation: spin 1.8s linear infinite paused; }
    .playing:not(.held) .vinyl { animation-play-state: running; }
  }
  @keyframes spin { to { transform: rotate(1turn); } }
  .small .cover { inset: 8px; }
  .cover { position: absolute; inset: calc(var(--size) * .056); background-color: var(--amp-bg-deep); border-radius: 50%; background-size: cover; background-position: center; }
  .cover.blank { background: conic-gradient(from 25deg, transparent, color-mix(in srgb, var(--c) 30%, transparent) 20deg, transparent 50deg), repeating-radial-gradient(circle, transparent 0 3px, var(--amp-scrim) 4px), radial-gradient(circle at center, color-mix(in srgb, var(--c) 55%, var(--amp-panel)) 0 18%, transparent 19%), linear-gradient(180deg, color-mix(in srgb, var(--c) 18%, var(--amp-bg-deep)), var(--amp-bg-deep)); }
  .fade { position: absolute; inset: 0; border-radius: 50%; background: linear-gradient(to bottom, transparent 35%, color-mix(in srgb, var(--amp-on-accent) 85%, transparent) 80%); }
  .left { position: relative; font-family: var(--amp-font-time); font-weight: 700; font-size: calc(var(--size) * .125); color: var(--c); font-variant-numeric: tabular-nums; text-shadow: 0 2px 10px black; line-height: 1.1; }
  .where { position: relative; font-size: 12px; color: var(--amp-text); font-weight: 700; max-width: 80%; text-align: center; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .small .face { inset: 8px; padding-bottom: 20px; }
  .small .left { font-size: 20px; }
  .small .where { font-size: 10px; }
  .small .badge { height: 20px; min-height: 0; padding: 0 9px; font-size: 11px; }
  .badge { position: absolute; top: -8px; left: 50%; transform: translateX(-50%); height: calc(var(--size) * .104); min-height: 24px; max-height: 26px; padding: 0 12px; border-radius: 999px; background: var(--c); color: var(--on); font-weight: 800; font-size: 13px; white-space: nowrap; display: flex; align-items: center; }
</style>
