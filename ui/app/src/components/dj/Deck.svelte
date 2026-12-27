<script lang="ts">
  // One deck, as in the mockup: the ring, song, CUE / play / SYNC / LOOP, and a pad panel with
  // Cues, Sampler and FX (Pro adds Loops and Jump), plus pitch and KEY LOCK in Pro.
  import DeckRing from './DeckRing.svelte'
  import { dj, FX } from '../../lib/dj.svelte'
  import { sectionTone } from '../../lib/sections'
  interface Props { deck: 'a' | 'b', badge?: string, onload: () => void, onpad: (pad: number) => void }
  let { deck, badge, onload, onpad }: Props = $props()
  type Tab = 'cues' | 'loops' | 'fx' | 'jump'
  let tab: Tab = $state('cues')
  const pro = $derived(dj.prefs.view === 'pro')
  // Issue 360: Cues / Loops / FX (+ Jump in Pro); the sampler sits under them, always shown.
  const tabs = $derived<{ id: Tab, label: string }[]>(pro
    ? [{ id: 'cues', label: 'Cues' }, { id: 'loops', label: 'Loops' }, { id: 'fx', label: 'FX' }, { id: 'jump', label: 'Jump' }]
    : [{ id: 'cues', label: 'Cues' }, { id: 'loops', label: 'Loops' }, { id: 'fx', label: 'FX' }])
  $effect(() => { if (!tabs.some(t => t.id === tab)) tab = 'cues' })
  const s = $derived(dj.deck(deck))
  const song = $derived(s?.song ? dj.songs[s.song] : undefined)
  const empty = $derived(!s?.song)
  const name = $derived(deck.toUpperCase())
  const pct = $derived(s ? (s.rate - 1) * 100 : 0)
  const bpm = $derived(s?.bpm ? (s.bpm * s.rate).toFixed(0) : song?.bpm ? Math.round(song.bpm) : '–')
  const padCount = 8
  // Cue pads: the cue-in point, then the song's numbered cues; colour by kind.
  const cuePads = $derived(Array.from({ length: padCount }, (_, i) => {
    if (i === 0) return { index: 0, label: 'Intro', kind: 'intro' }
    const c = song?.cues.find(c => c.number === i)
    return c ? { index: i, label: c.label || `Cue ${i}`, kind: c.kind } : null
  }))
  // Section colours (issue 360): intro and outro blue, verse yellow, build and break violet, drop red.
  const tone = (kind: string) => sectionTone(kind) ?? `var(--amp-deck-${deck})`
  const PAD_TONES = ['var(--amp-gold)', 'var(--amp-info)', 'var(--amp-accent-violet)', 'var(--amp-accent-green)', 'var(--amp-danger)', 'var(--amp-accent-violet)', 'var(--amp-warn)', 'var(--amp-info)']
  const hint = $derived(tab === 'cues' ? 'Tap to jump' : tab === 'fx' ? 'Tap to turn on or off' : '')
  const bankPads = $derived(Array.from({ length: 8 }, (_, i) => ({ index: dj.bank * 8 + i, pad: dj.pads[dj.bank * 8 + i] ?? null })))
  function pitch(e: KeyboardEvent) {
    if (!s) return
    const step = e.shiftKey ? 0.01 : 0.001
    if (e.key === 'ArrowUp' || e.key === 'ArrowRight') dj.tempo(deck, Math.min(1.5, s.rate + step))
    else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') dj.tempo(deck, Math.max(0.5, s.rate - step))
    else if (e.key === '0') dj.tempo(deck, 1)
    else return
    e.preventDefault()
  }
  function pitchDrag(e: PointerEvent) {
    if (!s) return
    const el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId)
    const x0 = e.clientX, r0 = s.rate
    const move = (m: PointerEvent) => dj.tempo(deck, Math.min(1.5, Math.max(0.5, Math.round((r0 + (m.clientX - x0) / 4000) * 1000) / 1000)))
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
</script>

<section data-part="deck" data-deck={deck} class="deck" style:--c="var(--amp-deck-{deck})" style:--on="var(--amp-on-deck-{deck})" aria-label="Deck {name}">
  <DeckRing {deck} badge={badge ?? name} />
  <div class="song">
    {#if song}<b title={song.title}>{song.title}</b><span>{song.artist || 'Unknown artist'} · <em>{bpm} · {song.key ?? '–'}</em></span>
    {:else if s?.song}<b>Loading…</b><span>&nbsp;</span>
    {:else}<b class="dim">No song</b><span><button class="link" onclick={onload}>Load a song</button></span>{/if}
  </div>
  <div class="transport">
    <button class="t" disabled={empty} onclick={() => dj.cue(deck, 0)} aria-label="Cue deck {name}">CUE</button>
    <button class="t play" disabled={empty} onclick={() => dj.playPause(deck)} aria-label={s?.playing ? `Pause deck ${name}` : `Play deck ${name}`}>
      {#if s?.playing}<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 5h4v14H7zM13 5h4v14h-4z" /></svg>{:else}<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5v14l11-7z" /></svg>{/if}
    </button>
    <button class="t sync" disabled={empty} onclick={() => dj.sync(deck)} aria-label="Sync deck {name}">SYNC</button>
    <button class="t loop" disabled title="Loops come with the DJ engine update" aria-label="Loop deck {name}, not available yet">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M17 2l3 3-3 3M4 11V9a4 4 0 0 1 4-4h12M7 22l-3-3 3-3M20 13v2a4 4 0 0 1-4 4H4" /></svg>LOOP
    </button>
  </div>

  <div class="pads-box">
    <div class="tabs" role="tablist" aria-label="Deck {name} pads">
      {#each tabs as t}<button role="tab" aria-selected={tab === t.id} class:on={tab === t.id} onclick={() => (tab = t.id)}>{t.label}</button>{/each}
      <span class="grow"></span>{#if !pro}<span class="hint">{hint}</span>{/if}
    </div>
    <div data-part="pads" class="pads" role="group" aria-label="Deck {name} {tab}">
      {#if tab === 'cues'}
        {#each cuePads as p, i}
          {#if p}<button class="pad full" style:--p={tone(p.kind)} disabled={empty} onclick={() => dj.cue(deck, p.index)}>{p.label}</button>
          {:else}<button class="pad unset" disabled title="DJ marks cues when it prepares a song">{i + 1}</button>{/if}
        {/each}
      {:else if tab === 'fx'}
        {#each FX.slice(0, padCount === 8 ? 8 : 4) as f, i}
          <button class="pad soft" class:lit={dj.fxOn(deck, f.id)} style:--p={PAD_TONES[i]} disabled={empty && f.id !== 'filter'} aria-pressed={dj.fxOn(deck, f.id)}
            title={dj.fxAvailable(f.id) ? '' : 'Comes with the Lab add-on'} class:locked={!dj.fxAvailable(f.id)} onclick={() => dj.fx(deck, f.id)}>{f.label}</button>
        {/each}
      {:else}
        <p class="soon">{tab === 'loops' ? 'Loops' : 'Beat jumps'} come with the DJ engine update.</p>
      {/if}
    </div>
    <div class="sampler" aria-label="Sampler, shared by A and B">
      <div class="shead"><span class="amp-label">Sampler</span><span class="grow"></span>
        <button class="bk" aria-label="Previous bank" disabled={dj.bank === 0} onclick={() => (dj.bank = Math.max(0, dj.bank - 1))}>‹</button>
        <span class="hint">Bank {dj.bank + 1} of {dj.BANKS}</span>
        <button class="bk" aria-label="Next bank" disabled={dj.bank >= dj.BANKS - 1} onclick={() => (dj.bank = Math.min(dj.BANKS - 1, dj.bank + 1))}>›</button></div>
      <div class="pads" role="group" aria-label="Sampler bank {dj.bank + 1}">
        {#each bankPads as { index, pad: p }, i (index)}
          {#if p}<button class="pad full" style:--p={PAD_TONES[i]} onclick={() => dj.hitPad(index)} oncontextmenu={e => { e.preventDefault(); onpad(index) }} title="Right-click to change">{p.name}</button>
          {:else}<button class="pad unset" onclick={() => onpad(index)} aria-label="Load a sound on pad {i + 1}, bank {dj.bank + 1}">+</button>{/if}
        {/each}
      </div>
      <label class="svol"><span>Sampler volume</span>
        <input type="range" min="0" max="1" step="0.01" value={dj.sampleVolume} style:--pct="{dj.sampleVolume * 100}%" oninput={e => dj.setSampleVolume(+e.currentTarget.value)} />
        <b>{Math.round(dj.sampleVolume * 100)}%</b></label>
    </div>
  </div>

  {#if pro}
    <div class="pro">
      <button class="pitch" disabled={empty} role="slider" aria-label="Tempo, deck {name}" aria-valuemin={-50} aria-valuemax={50} aria-valuenow={Number(pct.toFixed(1))}
        title="Drag sideways or use the arrow keys. Double-click to reset." onpointerdown={pitchDrag} onkeydown={pitch} ondblclick={() => dj.tempo(deck, 1)}>{pct >= 0 ? '+' : '−'}{Math.abs(pct).toFixed(1)}%</button>
      <button class="keylock" class:on={s?.key_lock} disabled={empty} aria-pressed={!!s?.key_lock} onclick={() => dj.keyLock(deck, !s?.key_lock)}>KEY LOCK</button>
    </div>
  {/if}
</section>

<style>
  .deck { flex: 0 1 380px; display: flex; flex-direction: column; align-items: center; gap: 14px; min-width: 0; }
  .song { text-align: center; max-width: 360px; display: flex; flex-direction: column; }
  .song b { font-weight: 700; font-size: 18px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .song b.dim { color: var(--amp-text-dim); }
  .song span { color: var(--amp-text-soft); font-size: 13px; }
  .song em { font-style: normal; color: var(--c); font-weight: 700; }
  .transport { display: flex; gap: 8px; }
  button { font: inherit; cursor: pointer; }
  button:disabled { cursor: default; }
  .t { width: 64px; height: 48px; border-radius: 14px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font-weight: 800; font-size: 14px; display: flex; align-items: center; justify-content: center; }
  .t:disabled { opacity: .45; }
  .play { border: 0; background: var(--c); color: var(--on); }
  .play svg { width: 22px; height: 22px; fill: currentColor; }
  .sync { border-color: var(--c); color: var(--c); }
  .loop { width: 52px; font-size: 11px; flex-direction: column; gap: 2px; }
  .loop svg { width: 16px; height: 16px; }
  .pads-box { width: 360px; max-width: 100%; box-sizing: border-box; background: color-mix(in srgb, var(--amp-panel) 85%, transparent); border: 1px solid var(--amp-line); border-radius: 16px; padding: 10px; display: flex; flex-direction: column; gap: 8px; }
  .tabs { display: flex; gap: 4px; align-items: center; }
  .tabs button { height: 28px; padding: 0 10px; border-radius: 999px; border: 0; font-size: 12px; font-weight: 700; background: transparent; color: var(--amp-text-soft); }
  .tabs button.on { background: var(--c); color: var(--on); }
  .grow { flex: 1; }
  .hint { font-size: 11px; color: var(--amp-text-dim); font-weight: 600; white-space: nowrap; }
  .pads { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 6px; }
  .pad { height: 54px; border-radius: 10px; font-size: 12px; font-weight: 800; line-height: 1.15; padding: 0 4px; overflow: hidden; text-overflow: ellipsis; border: 1px solid transparent; }
  .pad.full { background: var(--p); color: var(--amp-bg-deep, var(--amp-bg)); }
  .pad.full:active { filter: brightness(1.15); }
  .pad.soft { background: color-mix(in srgb, var(--p) 16%, var(--amp-panel)); border-color: color-mix(in srgb, var(--p) 55%, transparent); color: var(--p); }
  .pad.soft.lit { background: var(--p); color: var(--amp-bg-deep, var(--amp-bg)); }
  .pad.locked { opacity: .45; }
  .pad.unset { background: transparent; border: 1px dashed var(--amp-line); color: var(--amp-text-dim); }
  .pad:disabled { opacity: .5; }
  .sampler { display: flex; flex-direction: column; gap: 8px; border-top: 1px solid var(--amp-line); padding-top: 8px; }
  .shead { display: flex; align-items: center; gap: 6px; }
  .bk { width: 24px; height: 24px; border-radius: 6px; border: 1px solid var(--amp-border); background: none; color: var(--amp-text); font-size: 14px; line-height: 1; }
  .bk:disabled { opacity: .35; }
  .svol { display: flex; align-items: center; gap: 10px; font-size: 12px; color: var(--amp-text-soft); }
  .svol input { flex: 1; appearance: none; height: 4px; border-radius: 2px; background: linear-gradient(to right, var(--amp-accent) var(--pct), var(--amp-raised) var(--pct)); }
  .svol input::-webkit-slider-thumb { appearance: none; width: 12px; height: 12px; border-radius: 6px; background: var(--amp-text); }
  .svol b { width: 36px; text-align: right; font-variant-numeric: tabular-nums; }
  .soon { grid-column: 1 / -1; margin: 6px 0; font-size: 12px; color: var(--amp-text-dim); text-align: center; }
  .pro { display: flex; gap: 6px; width: 300px; max-width: 100%; }
  .pitch, .keylock { flex: 1; height: 32px; border-radius: 9px; background: none; font-size: 12px; font-weight: 700; }
  .pitch { border: 1px solid var(--amp-border); color: var(--amp-text-soft); cursor: ew-resize; touch-action: none; font-variant-numeric: tabular-nums; }
  .keylock { border: 1px solid var(--c); color: var(--c); }
  .keylock.on { background: var(--c); color: var(--on); }
  .link { background: none; border: 0; padding: 0; color: var(--c); text-decoration: underline; font-size: 13px; }
</style>
