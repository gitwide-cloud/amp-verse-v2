<script lang="ts">
  // The middle column of the mockup: where both songs are (with cues and the next mix),
  // the crossfader, knobs (Simple: filter and bass; Pro: full EQ and filter), the DJ⚡Ai
  // buttons (Mix now, Hold, Skip B) and the mixer: channel volumes, headphones.
  import Knob from './Knob.svelte'
  import { dj, section, time } from '../../lib/dj.svelte'
  import { call } from '../../lib/engine'
  import { sectionTone } from '../../lib/sections'
  interface Props { outputs: string[] }
  let { outputs }: Props = $props()
  const pro = $derived(dj.prefs.view === 'pro')
  const WINDOW = 40 // seconds shown around the playhead
  const lane = (deck: 'a' | 'b') => {
    const s = dj.deck(deck)
    if (!s?.song || !s.duration) return null
    const info = dj.songs[s.song]
    const from = s.seconds - WINDOW / 2
    const x = (sec: number) => ((sec - from) / WINDOW) * 100
    const cues = [{ label: 'Intro', seconds: info?.cueIn ?? 0, kind: 'intro' }, ...(info?.cues ?? [])]
      .map(c => ({ ...c, x: x(c.seconds) })).filter(c => c.x >= 0 && c.x <= 100)
    // Lanes coloured by section, like the cue pads (issue 360): each cue starts a section.
    const marks = [{ seconds: info?.cueIn ?? 0, kind: 'intro' }, ...(info?.cues ?? [])].sort((p, q) => p.seconds - q.seconds)
    const segs = marks.map((m, i) => {
      const a = Math.max(0, x(m.seconds)), b = Math.min(100, x(marks[i + 1]?.seconds ?? s.duration))
      return { left: a, width: Math.max(0, b - a), tone: sectionTone(m.kind) ?? `var(--amp-deck-${deck})` }
    }).filter(g => g.width > 0)
    return { start: Math.max(0, x(0)), end: Math.min(100, x(s.duration)), cues, segs, played: Math.max(0, Math.min(100, 50)) }
  }
  const la = $derived(lane('a'))
  const lb = $derived(lane('b'))
  // The next planned mix, on the lane of the deck that's playing now.
  const playingDeck = $derived(dj.state ? (['a', 'b'] as const).find(d => dj.state![d].playing) : undefined)
  const next = $derived(dj.plan?.running ? dj.plan.next[0] : undefined)
  const zone = $derived.by(() => {
    if (!next || !playingDeck) return null
    const s = dj.deck(playingDeck)!; const from = s.seconds - WINDOW / 2
    const left = ((next.at_seconds - from) / WINDOW) * 100, width = (next.duration / WINDOW) * 100
    if (left > 100 || left + width < 0) return null
    return { deck: playingDeck, left: Math.max(0, left), width: Math.min(100 - Math.max(0, left), width) }
  })
  const label = (deck: 'a' | 'b') => {
    const s = dj.deck(deck); if (!s?.song) return 'Empty'
    const t = section(dj.songs[s.song], s.seconds, null).split(' · ')[0]
    return (t ? t[0] + t.slice(1).toLowerCase() : 'Ready')
  }
  const mixLine = $derived.by(() => {
    if (dj.state?.transitioning || dj.mixing) return 'Mixing…'
    if (!dj.auto) return dj.plan?.running ? 'You took over. DJ⚡Ai is waiting.' : 'You\'re mixing'
    if (!next || !playingDeck) return 'DJ⚡Ai is picking the next song'
    const s = dj.deck(playingDeck)!
    const secs = next.at_seconds - s.seconds
    const bpm = s.bpm ? s.bpm * s.rate : null
    return secs <= 0 ? 'Mixing…' : `DJ⚡Ai mixes in ${bpm ? `${Math.max(1, Math.round((secs * bpm) / 240))} bars` : time(secs)}`
  })
  const db = (v: number) => `${v > 0 ? '+' : ''}${v.toFixed(0)} dB`
  const filt = (v: number) => Math.abs(v) < 0.02 ? 'Off' : v < 0 ? `Low-pass ${Math.round(-v * 100)}%` : `High-pass ${Math.round(v * 100)}%`
  const name = (o: string) => o === 'default' ? 'System default' : o === 'null' ? 'No sound' : o

  // Filter block under Mix now (issue 360). DJ⚡Ai shapes its next mixes with it (dj.ai.set_filter);
  // while you mix, it's applied to the decks straight away.
  type FType = 'off' | 'low' | 'high' | 'sweep' | 'echo'
  const FILTERS: { id: FType, name: string }[] = [{ id: 'off', name: 'Off' }, { id: 'low', name: 'Low pass' }, { id: 'high', name: 'High pass' }, { id: 'sweep', name: 'Sweep' }, { id: 'echo', name: 'Echo out' }]
  const AI_NAME: Record<FType, string> = { off: 'off', low: 'low_pass', high: 'high_pass', sweep: 'sweep', echo: 'echo_out' }
  let fdeck: 'both' | 'a' | 'b' = $state('both')
  let ftype: FType = $state('off')
  $effect(() => {
    call<{ filter: string }>('dj.ai', 'filter', {}).then(r => {
      const t = (Object.keys(AI_NAME) as FType[]).find(k => AI_NAME[k] === r.filter); if (t) ftype = t
    }).catch(() => { /* older DJ⚡Ai */ })
  })
  async function setFilter(t: FType) {
    ftype = t
    await call('dj.ai', 'set_filter', { filter: AI_NAME[t] }).catch(() => { /* older DJ⚡Ai: by hand only */ })
    if (dj.auto || t === 'sweep') return
    const decks = fdeck === 'both' ? (['a', 'b'] as const) : [fdeck]
    for (const d of decks) {
      if (t === 'echo') { if (!dj.fxOn(d, 'echo')) await dj.fx(d, 'echo') }
      else {
        if (dj.fxOn(d, 'echo')) await dj.fx(d, 'echo')
        await dj.filter(d, t === 'low' ? -0.6 : t === 'high' ? 0.6 : 0)
      }
    }
  }
  async function mixNow() {
    if (dj.auto) await dj.skip()
    else await dj.manualMix()
  }
  function volDrag(e: PointerEvent, deck: 'a' | 'b') {
    const el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId)
    const set = (y: number) => { const r = el.getBoundingClientRect(); dj.fader(deck, Math.min(1, Math.max(0, 1 - (y - r.top) / r.height))) }
    set(e.clientY)
    const move = (m: PointerEvent) => set(m.clientY)
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  function volKey(e: KeyboardEvent, deck: 'a' | 'b') {
    const v = dj.deck(deck)?.fader ?? 1, k = e.shiftKey ? 0.1 : 0.02
    if (e.key === 'ArrowUp' || e.key === 'ArrowRight') dj.fader(deck, Math.min(1, v + k))
    else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') dj.fader(deck, Math.max(0, v - k))
    else return
    e.preventDefault()
  }
  function xDrag(e: PointerEvent) {
    const el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId)
    dj.stopManualMix()
    const set = (x: number) => { const r = el.getBoundingClientRect(); let v = ((x - r.left) / r.width) * 2 - 1; if (Math.abs(v) < 0.04) v = 0; dj.crossfader(Math.max(-1, Math.min(1, v))) }
    set(e.clientX)
    const move = (m: PointerEvent) => set(m.clientX)
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  function xKey(e: KeyboardEvent) {
    const v = dj.state?.crossfader ?? 0, k = e.shiftKey ? 0.1 : 0.02
    if (e.key === 'ArrowRight') dj.crossfader(Math.min(1, v + k))
    else if (e.key === 'ArrowLeft') dj.crossfader(Math.max(-1, v - k))
    else if (e.key === '0' || e.key === 'Home') dj.crossfader(0)
    else return
    e.preventDefault()
  }
  const cross = $derived(dj.state?.crossfader ?? 0)
</script>

<div class="mix" aria-label="Mix">
  <div class="overview">
    {#each [['a', la], ['b', lb]] as const as [deck, l]}
      <div class="lane" style:--c="var(--amp-deck-{deck})" aria-label="Deck {deck.toUpperCase()} position">
        {#if l}
          <span class="track" style:left="{l.start}%" style:width="{l.end - l.start}%"></span>
          {#each l.segs as g}<span class="seg" style:left="{g.left}%" style:width="{g.width}%" style:--t={g.tone}></span>{/each}
          <span class="played" style:left="{l.start}%" style:width="{Math.max(0, 50 - l.start)}%"></span>
          {#each l.cues as c}<span class="cue" style:left="{c.x}%" title={c.label}></span>{/each}
        {:else}<span class="empty">Deck {deck.toUpperCase()} is empty</span>{/if}
        {#if zone?.deck === deck}<span class="zone" style:left="{zone.left}%" style:width="{zone.width}%"></span>{/if}
      </div>
    {/each}
    <span class="head" aria-hidden="true"></span>
    <div class="line">
      <span class="a">A · {label('a')}</span>
      <span>{mixLine}</span>
      <span class="b">B · {label('b')}</span>
    </div>
  </div>

  <div data-part="crossfader" class="cross">
    <span class="a">A</span>
    <div class="xtrack" role="slider" tabindex="0" aria-label="Crossfader" aria-valuemin={-1} aria-valuemax={1} aria-valuenow={Number(cross.toFixed(2))}
      aria-valuetext={Math.abs(cross) < 0.02 ? 'Centre' : cross < 0 ? `Towards A ${Math.round(-cross * 100)}%` : `Towards B ${Math.round(cross * 100)}%`}
      onpointerdown={xDrag} onkeydown={xKey} ondblclick={() => dj.crossfader(0)}>
      <span class="thumb" style:left="calc({(cross + 1) * 50}% - 18px)"></span>
    </div>
    <span class="b">B</span>
  </div>

  <div class="knobs">
    {#if pro}
      <Knob deck="a" label="Low" min={-24} max={12} home={0} step={0.5} value={dj.deck('a')?.eq[0] ?? 0} show={db} oninput={v => dj.eq('a', 0, v)} />
      <Knob deck="a" label="Mid" min={-24} max={12} home={0} step={0.5} value={dj.deck('a')?.eq[1] ?? 0} show={db} oninput={v => dj.eq('a', 1, v)} />
      <Knob deck="a" label="High" min={-24} max={12} home={0} step={0.5} value={dj.deck('a')?.eq[2] ?? 0} show={db} oninput={v => dj.eq('a', 2, v)} />
      <Knob deck="a" label="Filter" min={-1} max={1} home={0} step={0.01} value={dj.sweep.a} show={filt} oninput={v => dj.filter('a', Math.abs(v) < 0.03 ? 0 : v)} />
      <Knob deck="b" label="Filter" min={-1} max={1} home={0} step={0.01} value={dj.sweep.b} show={filt} oninput={v => dj.filter('b', Math.abs(v) < 0.03 ? 0 : v)} />
      <Knob deck="b" label="High" min={-24} max={12} home={0} step={0.5} value={dj.deck('b')?.eq[2] ?? 0} show={db} oninput={v => dj.eq('b', 2, v)} />
      <Knob deck="b" label="Mid" min={-24} max={12} home={0} step={0.5} value={dj.deck('b')?.eq[1] ?? 0} show={db} oninput={v => dj.eq('b', 1, v)} />
      <Knob deck="b" label="Low" min={-24} max={12} home={0} step={0.5} value={dj.deck('b')?.eq[0] ?? 0} show={db} oninput={v => dj.eq('b', 0, v)} />
    {:else}
      <Knob deck="a" label="Filter" min={-1} max={1} home={0} step={0.01} value={dj.sweep.a} show={filt} oninput={v => dj.filter('a', Math.abs(v) < 0.03 ? 0 : v)} />
      <Knob deck="a" label="Bass" min={-24} max={12} home={0} step={0.5} value={dj.deck('a')?.eq[0] ?? 0} show={db} oninput={v => dj.eq('a', 0, v)} />
      <Knob deck="b" label="Bass" min={-24} max={12} home={0} step={0.5} value={dj.deck('b')?.eq[0] ?? 0} show={db} oninput={v => dj.eq('b', 0, v)} />
      <Knob deck="b" label="Filter" min={-1} max={1} home={0} step={0.01} value={dj.sweep.b} show={filt} oninput={v => dj.filter('b', Math.abs(v) < 0.03 ? 0 : v)} />
    {/if}
  </div>

  {#if dj.auto}
    <div class="actions">
      <button class="now" onclick={mixNow}>Mix now</button>
      <button disabled title="Holding the mix comes with the DJ⚡Ai update">Hold</button>
      <button disabled title="Swapping the next song comes with the DJ⚡Ai update">Skip {playingDeck === 'b' ? 'A' : 'B'}</button>
    </div>
  {:else}
    <div class="actions">
      <button class="now" disabled={dj.mixing} onclick={mixNow}>{dj.mixing ? 'Mixing…' : 'Mix now'}</button>
      <div class="note">{dj.plan?.running ? 'You took over. ' : 'You\'re mixing. '}DJ⚡Ai keeps requests for you.</div>
    </div>
  {/if}

  <div class="filterbox" aria-label="Filter">
    <div class="fhead"><span class="amp-label">Filter</span>
      <select aria-label="Filter on" bind:value={fdeck}><option value="both">Both decks</option><option value="a">Deck A</option><option value="b">Deck B</option></select></div>
    <div class="fopts" role="radiogroup" aria-label="Filter type">
      {#each FILTERS as f}<button role="radio" aria-checked={ftype === f.id} class:on={ftype === f.id} onclick={() => setFilter(f.id)}>{f.name}</button>{/each}
    </div>
    <p class="fnote">DJ⚡Ai uses this filter in its next mix.{#if !dj.auto}{' '}While you mix it's set on {fdeck === 'both' ? 'both decks' : `deck ${fdeck.toUpperCase()}`} now (Sweep is for DJ⚡Ai's blends).{/if} Turn the Filter knobs to set it by hand.</p>
  </div>

  {#if pro}
    <div class="sidefaders" aria-label="Decks 3 to 6">
      {#each [3, 5, 4, 6] as n}
        {@const x = dj.side(n)}
        <div class="sf" style:--c={n === 3 ? 'var(--amp-accent-violet)' : n === 4 ? 'var(--amp-accent-green)' : n === 5 ? 'var(--amp-danger)' : 'var(--amp-info)'}>
          <span class="sn">{n}</span>
          <input type="range" min="0" max="1" step="0.01" value={x?.deck.fader ?? 1} disabled={!x?.deck.song} aria-label="Deck {n} volume" style:--pct="{(x?.deck.fader ?? 1) * 100}%" oninput={e => dj.sideFader(n, +e.currentTarget.value)} />
          <button disabled={!x?.deck.song} aria-label="Cue deck {n}" onclick={() => dj.sideCue(n)}>CUE</button>
        </div>
      {/each}
    </div>
  {/if}

  <div data-part="mixer" class="mixer" aria-label="Mixer">
    {#each ['a', 'b'] as const as deck, i}
      {@const s = dj.deck(deck)}
      <div class="ch" style:order={i === 0 ? 0 : 2} style:--c="var(--amp-deck-{deck})" style:--on="var(--amp-on-deck-{deck})">
        <span class="chname">DECK {deck.toUpperCase()}</span>
        <div class="vol" role="slider" tabindex="0" aria-label="Deck {deck.toUpperCase()} volume" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((s?.fader ?? 1) * 100)}
          onpointerdown={e => volDrag(e, deck)} onkeydown={e => volKey(e, deck)}>
          <span class="fill" style:height="{(s?.fader ?? 1) * 100}%"></span>
          <span class="cap" style:bottom="calc({(s?.fader ?? 1) * 100}% - 9px)"></span>
        </div>
        <button class="hp" disabled title="Listening to a deck on headphones comes with the DJ engine update">
          <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 14v-2a8 8 0 0 1 16 0v2M4 14h3v6H5a1 1 0 0 1-1-1zM20 14h-3v6h2a1 1 0 0 0 1-1z" fill="none" stroke="currentColor" stroke-width="2" /></svg> CUE</button>
      </div>
    {/each}
    <div class="master" style:order="1">
      <span class="chname">HEADPHONES</span>
      <p class="mnote">Listen to songs before they play with Preview in the browser below.</p>
      <label class="dev">
        <span class="sr">Headphones output</span>
        <select value={dj.phonesOut} onchange={e => dj.setPhones(e.currentTarget.value)}>{#each outputs.length ? outputs : ['default'] as o}<option value={o}>Headphones: {name(o)}</option>{/each}</select>
      </label>
    </div>
  </div>
</div>

<style>
  .mix { flex: 1 1 380px; max-width: 520px; margin-top: 40px; display: flex; flex-direction: column; gap: 14px; min-width: 0; }
  .overview { position: relative; background: color-mix(in srgb, var(--amp-panel) 85%, transparent); border: 1px solid var(--amp-line); border-radius: 20px; padding: 16px; display: flex; flex-direction: column; gap: 10px; }
  .lane { position: relative; height: 52px; }
  .track { position: absolute; top: 14px; height: 24px; border-radius: 4px; background: color-mix(in srgb, var(--c) 22%, transparent); }
  .seg { position: absolute; top: 14px; height: 24px; background: color-mix(in srgb, var(--t) 70%, transparent); }
  .played { position: absolute; top: 14px; height: 24px; border-radius: 4px 0 0 4px; background: rgb(0 0 0 / .55); }
  .cue { position: absolute; top: 4px; bottom: 4px; width: 2px; margin-left: -1px; background: var(--c); }
  .zone { position: absolute; top: -4px; bottom: -4px; border-radius: 10px; border: 1px dashed color-mix(in srgb, var(--amp-text) 60%, transparent); background: color-mix(in srgb, var(--amp-text) 5%, transparent); animation: glow 1.6s ease-in-out infinite alternate; }
  @keyframes glow { from { opacity: .55 } to { opacity: 1 } }
  @media (prefers-reduced-motion: reduce) { .zone { animation: none; } }
  .empty { position: absolute; inset: 0; display: grid; place-items: center; font-size: 12px; color: var(--amp-text-dim); }
  .head { position: absolute; left: 50%; top: 12px; height: 124px; width: 2px; background: var(--amp-text); }
  .line { display: flex; justify-content: space-between; align-items: center; gap: 8px; font-size: 13px; color: var(--amp-text-soft); }
  .a { color: var(--amp-deck-a); font-weight: 700; }
  .b { color: var(--amp-deck-b); font-weight: 700; }
  .cross { display: flex; align-items: center; gap: 12px; }
  .cross > span { font-weight: 800; }
  .xtrack { position: relative; flex: 1; height: 14px; border-radius: 7px; background: linear-gradient(90deg, color-mix(in srgb, var(--amp-deck-a) 35%, transparent), color-mix(in srgb, var(--amp-deck-b) 35%, transparent)); cursor: pointer; touch-action: none; }
  .xtrack:focus-visible { outline: 2px solid var(--amp-accent); outline-offset: 4px; }
  .thumb { position: absolute; top: -11px; width: 36px; height: 36px; border-radius: 10px; background: var(--amp-text); box-shadow: 0 4px 14px rgb(0 0 0 / .5); }
  .filterbox { display: flex; flex-direction: column; gap: 8px; padding: 12px; border-radius: 16px; border: 1px solid var(--amp-line); background: color-mix(in srgb, var(--amp-panel) 85%, transparent); }
  .fhead { display: flex; align-items: center; justify-content: space-between; }
  .fhead select { height: 30px; border-radius: 8px; border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); font: 600 13px var(--amp-font); padding: 0 8px; }
  .fopts { display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 6px; }
  .fopts button { height: 34px; border-radius: 9px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text-soft); font: 700 12px var(--amp-font); cursor: pointer; }
  .fopts button.on { border-color: var(--amp-accent); color: var(--amp-accent); background: color-mix(in srgb, var(--amp-accent) 12%, transparent); }
  .fnote { margin: 0; font-size: 12px; color: var(--amp-text-dim); }
  .sidefaders { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; padding: 10px; border-radius: 16px; border: 1px solid var(--amp-line); background: color-mix(in srgb, var(--amp-panel) 85%, transparent); }
  .sf { display: flex; flex-direction: column; align-items: center; gap: 6px; }
  .sn { width: 22px; height: 22px; border-radius: 6px; display: grid; place-items: center; background: var(--c); color: var(--amp-bg-deep); font: 800 12px var(--amp-font); }
  .sf input { writing-mode: vertical-lr; direction: rtl; width: 8px; height: 80px; appearance: none; border-radius: 4px; background: linear-gradient(to top, var(--c) var(--pct), var(--amp-raised) var(--pct)); }
  .sf input::-webkit-slider-thumb { appearance: none; width: 26px; height: 10px; border-radius: 3px; background: var(--amp-text); }
  .sf button { height: 24px; padding: 0 8px; border-radius: 6px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: 800 10px var(--amp-font); cursor: pointer; }
  .sf button:disabled, .sf input:disabled { opacity: .45; }
  .knobs { display: flex; justify-content: center; gap: 0; flex-wrap: wrap; }
  .actions { display: flex; gap: 8px; }
  .actions button { flex: 1; height: 48px; border-radius: 14px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: inherit; font-weight: 700; cursor: pointer; }
  .actions button:disabled { opacity: .45; cursor: default; }
  .actions .now { flex: 2; border: 0; background: var(--amp-accent); color: var(--amp-on-accent); font-weight: 800; font-size: 15px; }
  .note { flex: 2; display: flex; align-items: center; justify-content: center; padding: 0 10px; border-radius: 14px; border: 1px dashed var(--amp-border); color: var(--amp-text-soft); font-size: 13px; text-align: center; }
  .mixer { background: color-mix(in srgb, var(--amp-panel) 85%, transparent); border: 1px solid var(--amp-line); border-radius: 20px; padding: 14px 16px; display: flex; justify-content: space-between; gap: 12px; }
  .ch { display: flex; flex-direction: column; align-items: center; gap: 8px; width: 110px; }
  .chname { font-size: 11px; font-weight: 800; letter-spacing: 1px; color: var(--c, var(--amp-text-soft)); }
  .vol { position: relative; width: 10px; height: 132px; border-radius: 5px; background: var(--amp-raised); cursor: ns-resize; touch-action: none; }
  .vol:focus-visible { outline: 2px solid var(--c); outline-offset: 6px; }
  .fill { position: absolute; left: 0; right: 0; bottom: 0; border-radius: 5px; background: color-mix(in srgb, var(--c) 35%, transparent); }
  .cap { position: absolute; left: -13px; width: 36px; height: 18px; border-radius: 5px; background: var(--amp-text); box-shadow: 0 3px 8px rgb(0 0 0 / .5); }
  .hp { display: flex; align-items: center; gap: 6px; height: 36px; padding: 0 14px; border-radius: 10px; border: 1px solid var(--amp-border); background: none; color: var(--c); font: inherit; font-weight: 800; font-size: 13px; }
  .hp:disabled { opacity: .45; }
  .hp svg { width: 16px; height: 16px; }
  .master { flex: 1; display: flex; flex-direction: column; align-items: center; gap: 10px; padding: 0 8px; border-left: 1px solid var(--amp-line); border-right: 1px solid var(--amp-line); }
  .mnote { margin: 0; font-size: 12px; color: var(--amp-text-dim); text-align: center; }
  select { font: inherit; font-size: 12px; font-weight: 700; padding: 6px 10px; border-radius: 999px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); max-width: 190px; }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
</style>
