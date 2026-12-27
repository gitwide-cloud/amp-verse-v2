<script lang="ts">
  // The mockup's big deck ring: played part in the deck colour, the rest split into the song's
  // sections (from its cues), the time left in the middle and where you are in the song.
  import { dj, section, time } from '../../lib/dj.svelte'
  import { sectionTone } from '../../lib/sections'
  import { call } from '../../lib/engine'
  interface Props { deck: 'a' | 'b', badge: string, size?: number }
  let { deck, badge, size = 250 }: Props = $props()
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
  // The section the playhead is in, to colour the rest of it.
  const sectionAt = (f: number) => {
    let tone = 'var(--amp-info)'
    for (const q of [...(info?.cues ?? [])].sort((x, y) => x.seconds - y.seconds)) if (dur && q.seconds / dur <= f) tone = kindTone(q.kind)
    return tone
  }
  const ring = $derived.by(() => {
    const c = `var(--amp-deck-${deck})`
    if (!dur) return `conic-gradient(var(--amp-raised) 0 100%)`
    const stops = [`${c} 0 ${at * 100}%`]
    const cues = (info?.cues ?? []).filter(q => q.seconds / dur > at).sort((x, y) => x.seconds - y.seconds)
    let from = at
    let tone = sectionAt(at)
    for (const q of cues) {
      const to = q.seconds / dur
      stops.push(`color-mix(in srgb, ${tone} 75%, var(--amp-raised-low)) ${from * 100}% ${to * 100}%`)
      from = to; tone = kindTone(q.kind)
    }
    stops.push(`color-mix(in srgb, ${tone} 75%, var(--amp-raised-low)) ${from * 100}% 100%`)
    return `conic-gradient(${stops.join(', ')})`
  })
  const left = $derived(dur ? `−${time(Math.max(0, dur - (s?.seconds ?? 0)))}` : '–:––')
  const where = $derived(s?.song ? (s.playing ? section(info, s.seconds, s.bpm ? s.bpm * s.rate : null) : `${section(info, s.seconds, null).split(' · ')[0] || 'READY'} · cued`) : 'EMPTY')
</script>

<div data-part="jog" class="ring" class:small={size < 160} class:playing={s?.playing} style:--c="var(--amp-deck-{deck})" style:--on="var(--amp-on-deck-{deck})" style:--size="{size}px" style:background={ring}>
  <div class="face" role="img" aria-label="{info?.title ?? 'No song'} cover art">
    {#if art}<span class="cover" style:background-image="url({art})"></span>{:else}<span class="cover blank"></span>{/if}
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
  .face { position: absolute; inset: calc(var(--size) * .056); border-radius: 50%; overflow: hidden; display: flex; flex-direction: column; align-items: center; justify-content: flex-end; gap: 2px; padding-bottom: calc(var(--size) * .136); box-sizing: border-box; background: var(--amp-bg-deep); }
  .cover { position: absolute; inset: 0; border-radius: 50%; background-size: cover; background-position: center; }
  .cover.blank { background: radial-gradient(circle at 50% 40%, color-mix(in srgb, var(--c) 55%, var(--amp-panel)) 0 18%, transparent 19%), linear-gradient(180deg, color-mix(in srgb, var(--c) 18%, var(--amp-bg-deep)), var(--amp-bg-deep)); }
  .fade { position: absolute; inset: 0; border-radius: 50%; background: linear-gradient(to bottom, transparent 35%, color-mix(in srgb, var(--amp-on-accent) 85%, transparent) 80%); }
  .left { position: relative; font-family: var(--amp-font-time); font-weight: 700; font-size: calc(var(--size) * .125); color: var(--c); font-variant-numeric: tabular-nums; text-shadow: 0 2px 10px black; line-height: 1.1; }
  .where { position: relative; font-size: 12px; color: var(--amp-text); font-weight: 700; max-width: 80%; text-align: center; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .small .face { inset: 8px; padding-bottom: 20px; }
  .small .left { font-size: 20px; }
  .small .where { font-size: 10px; }
  .small .badge { height: 20px; min-height: 0; padding: 0 9px; font-size: 11px; }
  .badge { position: absolute; top: -8px; left: 50%; transform: translateX(-50%); height: calc(var(--size) * .104); min-height: 24px; max-height: 26px; padding: 0 12px; border-radius: 999px; background: var(--c); color: var(--on); font-weight: 800; font-size: 13px; white-space: nowrap; display: flex; align-items: center; }
</style>
