<script lang="ts">
  // The mockup's big deck ring: played part in the deck colour, the rest split into the song's
  // sections (from its cues), the time left in the middle and where you are in the song.
  import { dj, section, time } from '../../lib/dj.svelte'
  import { sectionTone } from '../../lib/sections'
  import { call } from '../../lib/engine'
  interface Props { deck: 'a' | 'b', badge: string, size?: number }
  let { deck, badge, size = 300 }: Props = $props()
  const s = $derived(dj.deck(deck))
  const info = $derived(s?.song ? dj.songs[s.song] : undefined)
  const dur = $derived(s?.duration ?? 0)
  const at = $derived(dur ? Math.min(1, (s?.seconds ?? 0) / dur) : 0)
  // Section colours by cue kind, at low strength for the part still to come.
  const kindTone = (k: string) => sectionTone(k) ?? 'var(--amp-border)'
  // The song's cover in the middle of the ring (issue 360), under a dark fade.
  let art: string | null = $state(null)
  $effect(() => {
    const id = s?.song; art = null
    if (!id) return
    let live = true
    call<string>('library', 'artwork', { id, size: 256 }).then(a => { if (live) art = a }).catch(() => {})
    return () => { live = false }
  })
  const ring = $derived.by(() => {
    const c = `var(--amp-deck-${deck})`
    if (!dur) return `conic-gradient(var(--amp-raised) 0 100%)`
    const stops = [`${c} 0 ${at * 100}%`]
    const cues = (info?.cues ?? []).filter(q => q.seconds / dur > at).sort((x, y) => x.seconds - y.seconds)
    let from = at
    let tone = 'var(--amp-raised)'
    for (const q of cues) {
      const to = q.seconds / dur
      stops.push(`color-mix(in srgb, ${tone} 75%, var(--amp-raised)) ${from * 100}% ${to * 100}%`)
      from = to; tone = kindTone(q.kind)
    }
    stops.push(`color-mix(in srgb, ${tone} 75%, var(--amp-raised)) ${from * 100}% 100%`)
    return `conic-gradient(${stops.join(', ')})`
  })
  const left = $derived(dur ? `−${time(Math.max(0, dur - (s?.seconds ?? 0)))}` : '–:––')
  const where = $derived(s?.song ? (s.playing ? section(info, s.seconds, s.bpm ? s.bpm * s.rate : null) : `${section(info, s.seconds, null).split(' · ')[0] || 'READY'} · cued`) : 'EMPTY')
</script>

<div data-part="jog" class="ring" class:playing={s?.playing} style:--c="var(--amp-deck-{deck})" style:--on="var(--amp-on-deck-{deck})" style:--size="{size}px" style:background={ring}>
  <div class="face">
    {#if art}<span class="cover" aria-hidden="true" style:background-image="url({art})"></span>{/if}
    <span class="disc" class:spin={s?.playing} class:hide={!!art} aria-hidden="true"></span>
    <span class="left">{left}</span>
    <span class="where">{where}</span>
  </div>
  <span class="badge">{badge}</span>
</div>

<style>
  .ring { position: relative; width: var(--size); height: var(--size); border-radius: 50%; flex: none; transition: box-shadow 300ms; }
  .ring.playing { box-shadow: 0 0 70px color-mix(in srgb, var(--c) 30%, transparent); }
  .face { position: absolute; inset: 14px; border-radius: 50%; overflow: hidden; justify-content: flex-end; padding-bottom: 18%; background: var(--amp-bg-deep, var(--amp-bg)); display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 6px; }
  .disc { width: 43%; aspect-ratio: 1; border-radius: 50%; background: radial-gradient(circle at 35% 30%, color-mix(in srgb, var(--c) 90%, white), color-mix(in srgb, var(--c) 60%, black) 75%);
    box-shadow: inset 0 0 0 8px color-mix(in srgb, var(--amp-bg-deep, var(--amp-bg)) 55%, transparent); }
  .cover { position: absolute; inset: 0; border-radius: 50%; background-size: cover; background-position: center; opacity: .9; }
  .cover::after { content: ''; position: absolute; inset: 0; border-radius: 50%; background: linear-gradient(to bottom, transparent 35%, var(--amp-bg-deep, var(--amp-bg)) 85%); }
  .disc.hide { visibility: hidden; height: 0; }
  .left, .where { position: relative; }
  .disc.spin { animation: spin 1.8s linear infinite; }
  @keyframes spin { to { transform: rotate(360deg) } }
  @media (prefers-reduced-motion: reduce) { .disc.spin { animation: none; } }
  .left { font-family: var(--amp-font-display, inherit); font-weight: 700; font-size: calc(var(--size) / 10); color: var(--c); font-variant-numeric: tabular-nums; }
  .where { font-size: 12px; color: var(--amp-text-dim); font-weight: 600; max-width: 80%; text-align: center; }
  .badge { position: absolute; top: -6px; left: 50%; transform: translateX(-50%); height: 26px; padding: 0 12px; border-radius: 999px; background: var(--c); color: var(--on); font-weight: 800; white-space: nowrap; display: flex; align-items: center; }
</style>
