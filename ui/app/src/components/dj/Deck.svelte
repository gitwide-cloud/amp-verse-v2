<script lang="ts">
  // One deck, as in the mockup: the ring, song, CUE / play / SYNC / LOOP, and a pad panel with
  // Cues, Sampler and FX (Pro adds Loops and Jump), plus pitch and KEY LOCK in Pro.
  import { Dialog } from '@amp/kit'
  import DeckRing from './DeckRing.svelte'
  import { dj, FX } from '../../lib/dj.svelte'
  import { sectionTone } from '../../lib/sections'
  interface Props { deck: 'a' | 'b', badge?: string, compact?: boolean, onload: () => void, onpad: (pad: number) => void }
  // compact: the phone DJ⚡Ai layout (issue 360): ring, song, CUE / play / SYNC only.
  let { deck, badge, compact = false, onload, onpad }: Props = $props()
  type Tab = 'cues' | 'loops' | 'fx' | 'jump'
  let tab: Tab = $state('cues')
  const pro = $derived(dj.prefs.view === 'pro')
  // Issue 360: Cues / Loops / FX (+ Jump in Pro); the sampler sits under them, always shown.
  const tabs = $derived<{ id: Tab, label: string }[]>(pro
    ? [{ id: 'cues', label: 'Cues' }, { id: 'loops', label: 'Loops' }, { id: 'fx', label: 'FX' }, { id: 'jump', label: 'Jump' }]
    : [{ id: 'cues', label: 'Cues' }, { id: 'loops', label: 'Loops' }, { id: 'fx', label: 'FX' }])
  // Sampler pad colours, as in the mockup: Airhorn orange, Siren red, Hey! yellow, Scratch violet,
  // Clap green, Riser cyan, Laser pink, Rewind blue.
  const SAMPLE_TONES = ['var(--amp-accent)', 'var(--amp-danger)', 'var(--amp-deck-a)', 'var(--amp-accent-violet)', 'var(--amp-accent-green)', 'var(--amp-deck-b)', 'var(--amp-accent-pink)', 'var(--amp-info)']
  const LOOPS = [1, 2, 4, 8, 16]
  const JUMPS = [-16, -4, -1, 1, 4, 16]
  const loopLen = $derived(dj.loopOf(deck))
  function cycleLoop() { void dj.loop(deck, loopLen === 0 ? 4 : loopLen === 4 ? 8 : loopLen === 8 ? 16 : 0) }
  function pitchVDrag(e: PointerEvent) {
    if (!s) return
    const el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId)
    const set = (y: number) => { const r = el.getBoundingClientRect(); const f = Math.min(1, Math.max(0, (y - r.top) / r.height)); dj.tempo(deck, Math.round((1 + (f - 0.5) * 0.16) * 1000) / 1000) }
    set(e.clientY)
    const move = (m: PointerEvent) => set(m.clientY)
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  // Tempo fader: ±8 % over its length, centre is the song's own tempo; up is slower, as on decks.
  $effect(() => { if (!tabs.some(t => t.id === tab)) tab = 'cues' })
  const s = $derived(dj.deck(deck))
  const song = $derived(s?.song ? dj.songs[s.song] : undefined)
  const empty = $derived(!s?.song)
  const name = $derived(deck.toUpperCase())
  const pct = $derived(s ? (s.rate - 1) * 100 : 0)
  const bpm = $derived(s?.bpm ? (s.bpm * s.rate).toFixed(0) : song?.bpm ? Math.round(song.bpm) : '–')
  let draft = $state<{id: string, number: number, seconds: number, label: string} | null>(null)
  let saving = $state(false)
  let error = $state('')
  function mark(number: number) {
    if (!s?.song || !song) return
    const seconds = s.seconds
    const last = song.cues.filter(c => c.seconds <= seconds && sectionTone(c.kind))
      .sort((a, b) => b.seconds - a.seconds)[0]
    draft = { id: s.song, number, seconds, label: last?.label || (seconds < song.cueIn + 8 ? 'Intro' : 'Cue ' + (number + 1)) }
    error = ''
  }
  async function save() {
    if (!draft || saving || !draft.label.trim()) return
    saving = true
    try {
      await dj.addCue(draft.id, draft.number, draft.seconds, draft.label.trim())
      draft = null
    } catch { error = 'Couldn’t save this cue. Check that this song is local and the pad is still free.' }
    finally { saving = false }
  }
  const padCount = 8
  const pitchY = $derived(Math.min(100, Math.max(0, 50 + pct / 0.16)))
  // Cue pads: the cue-in point, then the song's numbered cues; colour by kind.
  const cuePads = $derived(Array.from({ length: padCount }, (_, i) => {
    if (i === 0) return { index: 0, label: 'Intro', kind: 'intro' }
    const c = song?.cues.find(c => c.number === i)
    return c ? { index: i, label: c.label || `Cue ${i}`, kind: c.kind } : null
  }))
  // Section colours (issue 360): intro and outro blue, verse yellow, build and break violet, drop red.
  const tone = (kind: string) => sectionTone(kind) ?? 'var(--amp-info)'
  const PAD_TONES = ['var(--amp-accent)', 'var(--amp-info)', 'var(--amp-accent-violet)', 'var(--amp-accent-green)', 'var(--amp-danger)', 'var(--amp-accent-violet)', 'var(--amp-warn)', 'var(--amp-deck-b)']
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

<section data-part="deck" data-deck={deck} class="deck" class:pro={pro && !compact} class:compact class:live={!!s?.playing && !s.buffering} style:--c="var(--amp-deck-{deck})" style:--on="var(--amp-on-deck-{deck})" aria-label="Deck {name}">
  <div class="top" class:flip={deck === 'b'}>
    {#if pro && !compact}
      <div class="pitchcol">
        <span class="pct">{pct >= 0 ? '+' : '−'}{Math.abs(pct).toFixed(1)}%</span>
        <div class="vtrack" role="slider" tabindex="0" aria-label="Tempo deck {name}" aria-valuemin={-8} aria-valuemax={8} aria-valuenow={Number(pct.toFixed(1))} aria-disabled={empty}
          title="Drag or use the arrow keys. Double-click to reset." onpointerdown={pitchVDrag} onkeydown={pitch} ondblclick={() => dj.tempo(deck, 1)}>
          <span class="vcap" style:top="calc({pitchY}% - 11px)"></span><span class="vmid"></span>
        </div>
        <button class="key" class:on={s?.key_lock} disabled={empty} aria-pressed={!!s?.key_lock} aria-label="Key lock deck {name}" onclick={() => dj.keyLock(deck, !s?.key_lock)}>KEY</button>
      </div>
    {/if}
    <div class="center">
      <DeckRing {deck} badge={badge ?? `DECK ${name}`} size={compact ? 132 : pro ? 200 : 250} />
      {#if s?.song}
        <div class="track">
          <div class="details">
            {#if song}<b class="title" title={song.title}>{song.title}</b><span class="meta">{song.artist || 'Unknown artist'} · {bpm} BPM · {song.key ?? '–'}</span>
            {:else}<b class="title">Loading…</b><span class="meta">&nbsp;</span>{/if}
          </div>
          <button class="dislike" title="Dislike" aria-label="Dislike {song?.title ?? 'song'} on deck {name}" onclick={() => dj.dislike(deck)}>
            <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true">
              <path d="M17 3H6a2 2 0 0 0-2 1.6l-2 8A2 2 0 0 0 4 15h6l-1 4c-.4 2 2 3 3 2l5-7h5V3h-5v11"/>
            </svg>
          </button>
        </div>
      {:else}<b class="title dim">No song</b><span class="meta"><button class="link" onclick={onload}>Load a song</button></span>{/if}
    </div>
  </div>
  <div class="transport">
    <button class="t" disabled={empty} onclick={() => dj.cue(deck, 0)} aria-label="Cue deck {name}">CUE</button>
    <button class="play" disabled={empty} onclick={() => dj.playPause(deck)} aria-label={s?.playing ? `Pause deck ${name}` : `Play deck ${name}`}>
      {#if s?.playing}<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 5h4v14H7zM13 5h4v14h-4z" /></svg>{:else}<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 5v14l11-7z" /></svg>{/if}
    </button>
    <button class="t" disabled={empty} onclick={() => dj.sync(deck)} aria-label="Sync deck {name}">SYNC</button>
    {#if !compact}<button class="t" class:lit={loopLen > 0} disabled={empty} onclick={cycleLoop} aria-label="Loop deck {name}" aria-pressed={loopLen > 0}>{loopLen ? `LOOP ${loopLen}` : 'LOOP'}</button>{/if}
  </div>
  {#if !compact}

  <div class="tabs" role="tablist" aria-label="Deck {name} pads">
    {#each tabs as t}<button role="tab" aria-selected={tab === t.id} class:on={tab === t.id} onclick={() => (tab = t.id)}>{t.label}</button>{/each}
  </div>
  <div data-part="pads" class="pads" role="group" aria-label="Deck {name} {tab}">
    {#if tab === 'cues'}
      {#each cuePads as p, i}
        {#if p}<button class="pad" style:--p={tone(p.kind)} disabled={empty} onclick={() => dj.cue(deck, p.index)}>{p.label}</button>
        {:else}<button class="pad unset" disabled={empty || !song || !!s?.song?.startsWith('server:')} onclick={() => mark(i)} aria-label="Add cue on pad {i + 1}">+ {i + 1}</button>{/if}
      {/each}
    {:else if tab === 'loops'}
      {#each LOOPS as n, i}<button class="pad" class:lit={loopLen === n} style:--p={PAD_TONES[i]} disabled={empty} aria-pressed={loopLen === n} onclick={() => dj.loop(deck, loopLen === n ? 0 : n)}>{n} {n === 1 ? 'beat' : 'beats'}</button>{/each}
      <button class="pad" style:--p="var(--amp-text-3)" disabled={empty || !loopLen} onclick={() => dj.loop(deck, 0)}>Exit loop</button>
      <button class="pad" style:--p="var(--amp-warn)" disabled={empty || !loopLen} onclick={() => dj.loop(deck, Math.max(1, loopLen / 2))}>½ loop</button>
      <button class="pad" style:--p="var(--amp-deck-b)" disabled={empty || !loopLen || loopLen >= 16} onclick={() => dj.loop(deck, loopLen * 2)}>2× loop</button>
    {:else if tab === 'jump'}
      {#each JUMPS as n, i}<button class="pad" style:--p={PAD_TONES[i]} disabled={empty} onclick={() => dj.jump(deck, n)}>{n > 0 ? '+' : '−'}{Math.abs(n)} {Math.abs(n) === 1 ? 'beat' : 'beats'}</button>{/each}
      <button class="pad" style:--p="var(--amp-info)" disabled={empty} onclick={() => dj.cue(deck, 0)}>To intro</button>
      <button class="pad" style:--p="var(--amp-danger)" disabled={empty} onclick={() => dj.brake(deck)}>Brake</button>
    {:else}
      {#each FX.slice(0, 8) as f, i}
        <button class="pad" class:lit={dj.fxOn(deck, f.id)} style:--p={PAD_TONES[i]} disabled={empty && f.id !== 'filter'} aria-pressed={dj.fxOn(deck, f.id)}
          title={dj.fxAvailable(f.id) ? '' : 'Comes with the Lab add-on'} class:locked={!dj.fxAvailable(f.id)} onclick={() => dj.fx(deck, f.id)}>{f.label}</button>
      {/each}
    {/if}
  </div>
  <div class="shead"><b>SAMPLER</b><span>Bank {dj.bank + 1} of {dj.BANKS}</span>
    <button class="bk" aria-label="Previous sampler bank" disabled={dj.bank === 0} onclick={() => (dj.bank = Math.max(0, dj.bank - 1))}>&lt;</button>
    <button class="bk" aria-label="Next sampler bank" disabled={dj.bank >= dj.BANKS - 1} onclick={() => (dj.bank = Math.min(dj.BANKS - 1, dj.bank + 1))}>&gt;</button></div>
  <div class="pads" role="group" aria-label="Sampler bank {dj.bank + 1}">
    {#each bankPads as { index, pad: p }, i (index)}
      {#if p}<button class="pad small" style:--p={SAMPLE_TONES[i]} onclick={() => dj.hitPad(index)} oncontextmenu={e => { e.preventDefault(); onpad(index) }} title="Right-click to change">{p.name}</button>
      {:else}<button class="pad small empty" style:--p={SAMPLE_TONES[i]} onclick={() => onpad(index)} aria-label="Load a sound on pad {i + 1}, bank {dj.bank + 1}">+</button>{/if}
    {/each}
  </div>
  <label class="svol">Sampler volume
    <input type="range" min="0" max="1" step="0.01" value={dj.sampleVolume} aria-label="Sampler volume" style:--pct="{dj.sampleVolume * 100}%" oninput={e => dj.setSampleVolume(+e.currentTarget.value)} />
    <span>{Math.round(dj.sampleVolume * 100)}%</span></label>
  {/if}
</section>

<Dialog open={!!draft} title="Add cue" onclose={() => { if (!saving) draft = null }}>
  {#if draft}
    <label>Cue label · {draft.seconds.toFixed(2)} s
      <input class="amp-field" maxlength="48" disabled={saving} bind:value={draft.label} onkeydown={e => { if (e.key === 'Enter') save() }} />
    </label>
    {#if error}<p role="alert">{error}</p>{/if}
    <button class="amp-btn primary" disabled={saving || !draft.label.trim()} onclick={save}>Save cue</button>
  {/if}
</Dialog>

<style>
  /* Issue 360 DJ mockup, Simple (padding 22/16/14, ring 250) and Pro (18/12/12, ring 200, tempo column). */
  .deck { min-width: 0; padding: 22px 16px 14px; border-radius: 16px; border: 1px solid var(--amp-line); background: var(--amp-panel); display: flex; flex-direction: column; align-items: stretch; gap: 10px; box-sizing: border-box; }
  .deck.pro { padding: 18px 12px 12px; }
  button { font: inherit; cursor: pointer; }
  button:disabled { cursor: default; }
  .top { display: flex; align-items: flex-start; gap: 10px; }
  .top.flip { flex-direction: row-reverse; }
  .center { flex: 1; min-width: 0; display: flex; flex-direction: column; align-items: center; gap: 6px; }
  .deck:not(.pro) .center { gap: 10px; }
  .track { width: 100%; display: flex; gap: 4px; align-items: center; }
  .details { display: flex; flex-direction: column; min-width: 0; flex: 1; align-items: center; }
  .dislike { flex: none; width: 40px; height: 44px; display: grid; place-items: center; background: transparent; color: var(--amp-text-muted); border: 0; }
  .dislike:hover, .dislike:focus-visible { color: var(--amp-danger); }
  .title { font-size: 22px; font-weight: 700; margin-top: 4px; max-width: 100%; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .pro .title { font-size: 20px; margin-top: 0; }
  .title.dim { color: var(--amp-text-dim); }
  .meta { font-size: 14px; color: var(--amp-text-2); }
  .pro .meta { font-size: 13px; }
  .pitchcol { flex: none; width: 40px; display: flex; flex-direction: column; align-items: center; gap: 6px; }
  .pct { font-size: 11px; font-weight: 700; color: var(--amp-text-2); font-variant-numeric: tabular-nums; }
  .vtrack { position: relative; width: 6px; height: 170px; border-radius: 3px; background: var(--amp-raised); cursor: ns-resize; touch-action: none; }
  .vcap { position: absolute; left: -11px; width: 28px; height: 22px; border-radius: 4px; background: var(--amp-text-2); border-top: 2px solid var(--amp-text); box-sizing: border-box; }
  .vmid { position: absolute; left: -6px; top: 50%; width: 18px; height: 1px; background: var(--amp-accent); }
  .key { width: 30px; height: 26px; border-radius: 6px; border: 1px solid var(--amp-edge); background: var(--amp-well); color: var(--amp-text); font-size: 11px; font-weight: 800; padding: 0; }
  .key.on { border-color: var(--c); color: var(--c); }
  .transport { display: flex; gap: 8px; justify-content: center; align-items: center; }
  .t { height: 38px; padding: 0 14px; border-radius: 8px; border: 1px solid var(--amp-edge-strong); background: transparent; color: var(--amp-text); font-weight: 800; font-size: 13px; }
  .pro .t { height: 36px; padding: 0 12px; }
  .t.lit { border-color: var(--amp-accent); background: color-mix(in srgb, var(--amp-accent) 18%, var(--amp-panel)); }
  .t:disabled, .play:disabled { opacity: .5; }
  .play { width: 48px; height: 48px; border-radius: 50%; border: 0; background: var(--c); color: var(--on); display: grid; place-items: center; padding: 0; }
  .pro .play { width: 44px; height: 44px; }
  .play svg { width: 18px; height: 18px; fill: currentColor; }
  .tabs { display: flex; border-top: 1px solid var(--amp-line); padding-top: 8px; }
  .pro .tabs { padding-top: 6px; }
  .tabs button { flex: 1; height: 32px; border: 0; border-bottom: 2px solid transparent; background: transparent; color: var(--amp-text-2); font-size: 14px; font-weight: 700; }
  .pro .tabs button { height: 30px; font-size: 13px; }
  .tabs button.on { border-bottom-color: var(--amp-accent); color: var(--amp-accent); font-weight: 800; }
  .pads { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 6px; }
  .pad { height: 54px; border-radius: 8px; border: 1px solid var(--p); background: color-mix(in srgb, var(--p) 18%, var(--amp-panel)); color: var(--amp-text); font-weight: 700; font-size: 13px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; padding: 0 2px; }
  .pro .pad, .pad.small { font-size: 12px; }
  .pad:active, .pad.lit { background: color-mix(in srgb, var(--p) 55%, var(--amp-panel)); }
  .pad.locked { opacity: .45; }
  .pad.unset { border: 1px dashed var(--amp-edge); background: transparent; color: var(--amp-text-3); }
  .pad.empty { border-style: dashed; background: transparent; color: var(--p); font-size: 18px; }
  .pad:disabled { opacity: .55; }
  .shead { display: flex; align-items: center; gap: 6px; margin-top: 2px; }
  .shead b { font-size: 12px; letter-spacing: 1px; color: var(--amp-text-muted); margin-right: auto; }
  .shead span { font-size: 11px; color: var(--amp-text-3); }
  .bk { width: 26px; height: 26px; border-radius: 6px; border: 1px solid var(--amp-edge); background: var(--amp-well); color: var(--amp-text); font-size: 12px; font-weight: 800; padding: 0; }
  .bk:disabled { opacity: .4; }
  .svol { display: flex; align-items: center; gap: 8px; white-space: nowrap; font-size: 12px; font-weight: 700; color: var(--amp-text-muted); }
  .svol input { flex: 1; appearance: none; height: 5px; border-radius: 3px; margin: 0; background: linear-gradient(to right, var(--amp-accent) var(--pct), var(--amp-raised) var(--pct)); }
  .svol input::-webkit-slider-thumb { appearance: none; width: 16px; height: 16px; border-radius: 50%; background: var(--amp-text); }
  .svol input::-moz-range-thumb { width: 16px; height: 16px; border: 0; border-radius: 50%; background: var(--amp-text); }
  .svol span { color: var(--amp-text-2); width: 32px; text-align: right; font-variant-numeric: tabular-nums; }
  .deck.compact { padding: 14px 8px 10px; border-radius: 14px; gap: 4px; }
  .compact .center { gap: 4px; }
  .compact .title { font-size: 15px; margin-top: 4px; }
  .compact .meta { font-size: 12px; text-align: center; }
  .compact .transport { gap: 6px; margin-top: 4px; }
  .compact .t { height: 34px; padding: 0 10px; font-size: 12px; }
  .compact .play { width: 40px; height: 40px; }
  .deck.compact.live { border-color: color-mix(in srgb, var(--c) 45%, var(--amp-line)); }
  .link { background: none; border: 0; padding: 0; color: var(--c); text-decoration: underline; font-size: 13px; }
</style>
