<script lang="ts">
  // The middle column of the mockup: where both songs are (with cues and the next mix),
  // the crossfader, knobs (Simple: filter and bass; Pro: full EQ and filter), the DJ⚡Ai
  // buttons (Mix now, Hold, Skip B) and the mixer: channel volumes, headphones.
  import Knob from './Knob.svelte'
  import { dj, section, time } from '../../lib/dj.svelte'
  import { call } from '../../lib/engine'
  import { spectrum, neon } from '../../lib/sections'
  interface Props { outputs: string[], phone?: boolean }
  // phone: the issue 360 phone layouts (DJ⚡Ai mixes: lanes and buttons; I mix: the full mixer page).
  let { outputs, phone = false }: Props = $props()
  // On phones "I mix" shows the Pro mixer page; DJ⚡Ai mixes shows the small mix card.
  const pro = $derived(phone ? !dj.auto : dj.prefs.view === 'pro')
  const mini = $derived(phone && dj.auto)
  // Overview window (issue 360 mockups): Simple shows 40 s with the playhead in the middle;
  // Pro shows 32 bars of the playing song with the playhead at 40 % and bar numbers on top.
  const playingD = $derived(dj.state ? (['a', 'b'] as const).find(d => dj.state![d].playing) ?? 'a' : 'a')
  const refBpm = $derived.by(() => { const s = dj.deck(playingD); return s?.bpm ? s.bpm * s.rate : null })
  const WINDOW = $derived(pro && refBpm ? (32 * 240) / refBpm : pro ? 60 : 40)
  const HEAD = $derived(pro ? 0.4 : 0.5)
  const lane = (deck: 'a' | 'b') => {
    const s = dj.deck(deck)
    if (!s?.song || !s.duration) return null
    const info = dj.songs[s.song]
    const from = s.seconds - WINDOW * HEAD
    const x = (sec: number) => ((sec - from) / WINDOW) * 100
    const cues = [{ label: 'Intro', seconds: info?.cueIn ?? 0, kind: 'intro' }, ...(info?.cues ?? [])]
      .map(c => ({ ...c, x: x(c.seconds) })).filter(c => c.x >= 0 && c.x <= 100)
    // Lanes coloured by section, like the cue pads (issue 360): each cue starts a section.
    const peaks = dj.waveFor(deck, s.song)
    const marks = spectrum(info?.sections ?? [], s.duration, dj.energy[s.song])
    const segs = marks.map((m, i) => {
      const a = Math.max(0, x(m.seconds)), b = Math.min(100, x(marks[i + 1]?.seconds ?? s.duration))
      return { left: a, width: Math.max(0, b - a), tone: m.tone }
    }).filter(g => g.width > 0)
    // Pro waveform: 110 bars across the window, peak height, section colour, played part dimmed.

    const toneAt = (sec: number) => { let t = 'var(--amp-info)'; for (const m of marks) if (m.seconds <= sec) t = m.tone; return t }
    const N = phone ? 60 : 110
    const bars = Array.from({ length: N }, (_, i) => {
      const sec = from + ((i + 0.5) / N) * WINDOW
      if (sec < 0 || sec > s.duration) return { h: 0, c: 'transparent', light: 1, glow: 0 }
      const p = peaks?.length ? peaks[Math.min(peaks.length - 1, Math.floor((sec / s.duration) * peaks.length))] : 0.5
      const c = toneAt(sec)
      return { ...neon(dj.energy[s.song!], sec / s.duration), h: Math.round(12 + p * 88), c: sec < s.seconds ? `color-mix(in srgb, ${c} 40%, var(--amp-raised))` : c }
    })
    const flags = cues.map(c => ({ x: c.x, label: c.kind === 'intro' && c.label === 'Intro' ? deck.toUpperCase() : String((info?.cues ?? []).find(q => q.seconds === c.seconds)?.number ?? '') }))
    return { start: Math.max(0, x(0)), end: Math.min(100, x(s.duration)), cues, segs, bars, flags, played: Math.max(0, HEAD * 100 - Math.max(0, x(0))) }
  }
  const la = $derived(lane('a'))
  const lb = $derived(lane('b'))
  // The next planned mix, on the lane of the deck that's playing now.
  const playingDeck = $derived(dj.state ? (['a', 'b'] as const).find(d => dj.state![d].playing) : undefined)
  const next = $derived(dj.plan?.running ? dj.plan.next[0] : undefined)
  const zone = $derived.by(() => {
    if (!next || !playingDeck) return null
    const s = dj.deck(playingDeck)!; const from = s.seconds - WINDOW * HEAD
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
  // Pro channel strips: a filter type per deck sets what that deck's Filter knob does.
  type DType = 'low' | 'high' | 'sweep' | 'echo' | 'off'
  const loadType = (d: 'a' | 'b'): DType => { try { return (localStorage.getItem(`amp.dj.ftype.${d}`) as DType) || 'low' } catch { return 'low' } }
  let dtype = $state<Record<'a' | 'b', DType>>({ a: loadType('a'), b: loadType('b') })
  let famt = $state<Record<'a' | 'b', number>>({ a: 0, b: 0 })
  function setDType(d: 'a' | 'b', t: DType) {
    dtype[d] = t
    try { localStorage.setItem(`amp.dj.ftype.${d}`, t) } catch { /* private mode */ }
    void call('dj.ai', 'set_filter', { filter: AI_NAME[t] }).catch(() => {})
    applyKnob(d, famt[d])
  }
  function applyKnob(d: 'a' | 'b', v: number) {
    famt[d] = v
    const t = dtype[d]
    if (t === 'off') { void dj.filter(d, 0); return }
    if (t === 'echo') { const on = v > 0.05; if (on !== dj.fxOn(d, 'echo')) void dj.fx(d, 'echo'); return }
    const amt = Math.abs(v) < 0.03 ? 0 : v
    void dj.filter(d, t === 'low' ? -Math.abs(amt) : t === 'high' ? Math.abs(amt) : amt)
  }
  const fknob = (d: 'a' | 'b') => dtype[d] === 'sweep' ? dj.sweep[d] : dtype[d] === 'echo' ? famt[d] : Math.abs(dj.sweep[d])
  // Meter fill (issue 360): green to 60 %, yellow to 85 %, red above, from the engine's level.
  const meter = (level: number) => { const l = Math.round(Math.min(1, level) * 100)
    return `linear-gradient(to top, var(--amp-ok) 0 ${Math.min(l, 60)}%, var(--amp-warn) ${Math.min(l, 60)}% ${Math.min(l, 85)}%, var(--amp-danger) ${Math.min(l, 85)}% ${l}%, var(--amp-raised) ${l}%)` }
  const ruler = $derived.by(() => {
    const s = dj.deck(playingD); if (!refBpm || !s) return ['1', '5', '9', '13', '17', '21', '25', '29', '33']
    const first = Math.max(0, Math.floor(((s.seconds - WINDOW * HEAD) * refBpm) / 240))
    return Array.from({ length: 9 }, (_, i) => String(first + 1 + i * 4))
  })
  async function hold() { if (dj.auto) await dj.hold(!dj.plan?.hold) }
  async function skipNext() { if (dj.auto) await dj.skipNext() }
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
  function subDrag(e: PointerEvent, n: number) {
    if (!dj.side(n)?.deck.song) return
    const el = e.currentTarget as HTMLElement; el.setPointerCapture(e.pointerId)
    const set = (y: number) => { const r = el.getBoundingClientRect(); void dj.sideFader(n, Math.min(1, Math.max(0, 1 - (y - r.top) / r.height))) }
    set(e.clientY)
    const move = (m: PointerEvent) => set(m.clientY)
    const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up) }
    el.addEventListener('pointermove', move); el.addEventListener('pointerup', up)
  }
  function subKey(e: KeyboardEvent, n: number, v: number) {
    const k = e.shiftKey ? 0.1 : 0.02
    if (e.key === 'ArrowUp' || e.key === 'ArrowRight') void dj.sideFader(n, Math.min(1, v + k))
    else if (e.key === 'ArrowDown' || e.key === 'ArrowLeft') void dj.sideFader(n, Math.max(0, v - k))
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

{#snippet lanes()}
  <div class="overview" class:pro aria-label="Where both songs are">
    {#if pro}
      {#if !phone}<div class="ruler" aria-hidden="true">{#each ruler as r}<span>{r}</span>{/each}</div>{/if}
      {#each [['a', la], ['b', lb]] as const as [deck, l]}
        <div class="wave" style:--c="var(--amp-deck-{deck})" aria-label="Deck {deck.toUpperCase()} waveform">
          {#if l}
            {#each l.bars as b}<span style:height="{b.h}%" style:background={b.c} style:color={b.c} style:filter="saturate(1.45) brightness({b.light ?? 1})" style:box-shadow="0 0 {b.glow ?? 0}px currentColor"></span>{/each}
            {#each l.flags as f}{#if f.label}<em class="flag" style:left="{f.x}%">{f.label}</em>{/if}{/each}
          {:else}<i>Deck {deck.toUpperCase()} is empty</i>{/if}
        </div>
      {/each}
      {#if zone}<span class="zone" style:left="{zone.left}%" style:width="{zone.width}%"></span>{/if}
      <span class="head" style:left="40%" aria-hidden="true"></span>
    {:else}
      {#each [['a', la], ['b', lb]] as const as [deck, l]}
        <div class="lane" style:--c="var(--amp-deck-{deck})" aria-label="Deck {deck.toUpperCase()} position">
          {#if l}
            <span class="blocks" style:left="{l.start}%" style:width="{l.end - l.start}%">
              {#each l.segs as g}<span style:left="{((g.left - l.start) / Math.max(0.01, l.end - l.start)) * 100}%" style:width="{(g.width / Math.max(0.01, l.end - l.start)) * 100}%" style:background={g.tone}></span>{/each}
            </span>
            <span class="played" style:left="{l.start}%" style:width="{l.played}%"></span>
            {#each l.cues as c}<span class="mark" style:left="{c.x}%" title={c.label}></span>{/each}
          {:else}<i>Deck {deck.toUpperCase()} is empty</i>{/if}
          {#if zone?.deck === deck}<span class="zone" style:left="{zone.left}%" style:width="{zone.width}%"></span>{/if}
        </div>
      {/each}
      <span class="head" aria-hidden="true"></span>
    {/if}
    <div class="line">
      <span class="a">A · {label('a').toUpperCase()}</span>
      <span>{dj.plan?.hold ? 'DJ⚡Ai is holding this song' : mixLine}</span>
      <span class="b">B · {label('b').toUpperCase()}{!pro && !dj.deck('b')?.playing && dj.deck('b')?.song ? ' · cued' : ''}</span>
    </div>
  </div>
{/snippet}

{#snippet buttons()}
  <div class="acts">
    <button class="ghost" class:on={dj.plan?.hold} aria-pressed={!!dj.plan?.hold} disabled={!dj.auto} title={dj.auto ? 'Stay on this song' : 'Hold is for when DJ⚡Ai mixes'} onclick={hold}>Hold</button>
    <button class="now" disabled={dj.mixing} onclick={mixNow}>{dj.mixing ? 'Mixing…' : 'Mix now'}</button>
    <button class="ghost" disabled={!dj.auto} title={dj.auto ? 'Skip the song lined up next' : 'Skip is for when DJ⚡Ai mixes'} onclick={skipNext}>Skip</button>
  </div>
{/snippet}

{#snippet xfader(big: boolean)}
  <div data-part="crossfader" class="cross" class:big>
    {#if big}<span class="vu" style:background={meter(dj.deck('a')?.level ?? 0)} aria-hidden="true"></span>{/if}
    <span class="a">A</span>
    <div class="xtrack" role="slider" tabindex="0" aria-label="Crossfader" aria-valuemin={-1} aria-valuemax={1} aria-valuenow={Number(cross.toFixed(2))}
      aria-valuetext={Math.abs(cross) < 0.02 ? 'Centre' : cross < 0 ? `Towards A ${Math.round(-cross * 100)}%` : `Towards B ${Math.round(cross * 100)}%`}
      onpointerdown={xDrag} onkeydown={xKey} ondblclick={() => dj.crossfader(0)}>
      <span class="thumb" style:left="calc({(cross + 1) * 50}% - var(--tw) / 2)"></span>
    </div>
    <span class="b">B</span>
    {#if big}<span class="vu" style:background={meter(dj.deck('b')?.level ?? 0)} aria-hidden="true"></span>{/if}
  </div>
{/snippet}

<div class="mix" class:pro class:phone class:mini aria-label="Mixer">
  {#if mini}
    <div class="card ov">
      {@render lanes()}
      {@render xfader(false)}
      {@render buttons()}
    </div>
  {:else}
  {#if !phone}<div class="card ov">{@render lanes()}</div>{/if}
  {#if pro}
    <div class="card strip">
      {#if phone}{@render lanes()}{/if}
      <div data-part="mixer" class="chans">
        {#each ['a', 'b'] as const as deck, i}
          {@const s = dj.deck(deck)}
          <div class="ch" class:flip={i === 1} style:order={i === 0 ? 0 : 2} style:--c="var(--amp-deck-{deck})">
            <div class="knobcol">
              <span class="chb">{deck.toUpperCase()}</span>
              <Knob {deck} size={phone ? 38 : 36} label="Hi" min={-24} max={12} home={0} step={0.5} value={s?.eq[2] ?? 0} show={db} oninput={v => dj.eq(deck, 2, v)} />
              <Knob {deck} size={phone ? 38 : 36} label="Mid" min={-24} max={12} home={0} step={0.5} value={s?.eq[1] ?? 0} show={db} oninput={v => dj.eq(deck, 1, v)} />
              <Knob {deck} size={phone ? 38 : 36} label="Low" min={-24} max={12} home={0} step={0.5} value={s?.eq[0] ?? 0} show={db} oninput={v => dj.eq(deck, 0, v)} />
              <Knob {deck} size={phone ? 38 : 36} label="Filter" min={dtype[deck] === 'sweep' ? -1 : 0} max={1} home={0} step={0.01} value={fknob(deck)} show={filt} oninput={v => applyKnob(deck, v)} />
              <label class="ftype">FILTER TYPE
                <select aria-label="Filter type, deck {deck.toUpperCase()}" value={dtype[deck]} onchange={e => setDType(deck, e.currentTarget.value as DType)}>
                  <option value="low">Low pass</option><option value="high">High pass</option><option value="sweep">Sweep</option><option value="echo">Echo out</option><option value="off">Off</option>
                </select></label>
            </div>
            <div class="fadecol">
              <span class="meter" style:background={meter(s?.level ?? 0)} aria-hidden="true"></span>
              <div class="vcol">
                <div class="vol" role="slider" tabindex="0" aria-label="Deck {deck.toUpperCase()} volume" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((s?.fader ?? 1) * 100)}
                  onpointerdown={e => volDrag(e, deck)} onkeydown={e => volKey(e, deck)}>
                  <span class="cap" style:top="calc({1 - (s?.fader ?? 1)} * (100% - 20px))"></span>
                </div>
                <button class="hp" class:on={dj.listening === deck} aria-pressed={dj.listening === deck} disabled={!s?.song} aria-label="Headphones cue deck {deck.toUpperCase()}" onclick={() => dj.listen(deck)}>CUE</button>
              </div>
            </div>
          </div>
        {/each}
        <div class="scale" style:order="1" aria-hidden="true"><span>+6</span><span>0</span><span>−6</span><span>−12</span><span>−24</span></div>
      </div>
      {@render xfader(false)}
      {@render buttons()}
      {#if !phone}<div class="subs">
        <b>DECKS 3 · 5 · 4 · 6</b>
        <div class="subgrid">
          {#each [3, 5, 4, 6] as n}
            {@const x = dj.side(n)}
            {@const f = x?.deck.fader ?? 1}
            <div class="sub" class:dim={!x?.deck.song} style:--c={n === 3 ? 'var(--amp-accent-violet)' : n === 4 ? 'var(--amp-accent-green)' : n === 5 ? 'var(--amp-danger)' : 'var(--amp-warn)'}>
              <div class="sv" role="slider" tabindex="0" aria-label="Deck {n} volume" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(f * 100)} aria-disabled={!x?.deck.song}
                onpointerdown={e => subDrag(e, n)} onkeydown={e => subKey(e, n, f)}>
                <span class="sfill" style:height="{f * 100}%"></span>
                <span class="scap" style:bottom="calc({f * 100}% - 8px)"><span></span></span>
              </div>
              <span class="sn">{n}</span>
              <button class="hp small" disabled={!x?.deck.song} aria-label="Headphones cue deck {n}" onclick={() => dj.sideCue(n)}>CUE</button>
            </div>
          {/each}
        </div>
      </div>{/if}
    </div>
  {:else}
    <div class="card strip simple">
      <div class="knobs">
        <Knob deck="a" label="Filter" min={-1} max={1} home={0} step={0.01} value={dj.sweep.a} show={filt} oninput={v => dj.filter('a', Math.abs(v) < 0.03 ? 0 : v)} />
        <Knob deck="a" label="Bass" min={-24} max={12} home={0} step={0.5} value={dj.deck('a')?.eq[0] ?? 0} show={db} oninput={v => dj.eq('a', 0, v)} />
        <Knob deck="b" label="Bass" min={-24} max={12} home={0} step={0.5} value={dj.deck('b')?.eq[0] ?? 0} show={db} oninput={v => dj.eq('b', 0, v)} />
        <Knob deck="b" label="Filter" min={-1} max={1} home={0} step={0.01} value={dj.sweep.b} show={filt} oninput={v => dj.filter('b', Math.abs(v) < 0.03 ? 0 : v)} />
      </div>
      {@render xfader(true)}
      {@render buttons()}
      <div class="filterbox" aria-label="Filter">
        <div class="fhead"><b>Filter</b>
          <select aria-label="Filter on" bind:value={fdeck}><option value="both">Both decks</option><option value="a">Deck A</option><option value="b">Deck B</option></select></div>
        <div class="fopts" role="radiogroup" aria-label="Filter type">
          {#each FILTERS as f}<button role="radio" aria-checked={ftype === f.id} class:on={ftype === f.id} onclick={() => setFilter(f.id)}>{f.name}</button>{/each}
        </div>
        <span class="fnote">DJ⚡Ai uses this filter in its next mix. Turn the Filter knobs to set it by hand.</span>
      </div>
    </div>
  {/if}
  {/if}
</div>

<style>
  /* Issue 360 DJ mockup, middle column. */
  /* Phones (issue 360 phone mockups). */
  .mini .ov { padding: 10px 12px; display: flex; flex-direction: column; gap: 6px; }
  .mini .overview { gap: 6px; }
  .mini .lane { height: 26px; }
  .mini .blocks, .mini .played { top: 5px; height: 16px; border-radius: 3px; }
  .mini .lane .zone { top: 0; bottom: 0; border-radius: 6px; }
  .mini .overview:not(.pro) .head { top: 8px; height: 60px; }
  .mini .mark { display: none; }
  .phone .line { font-size: 11px; }
  .phone .acts { display: grid; grid-template-columns: 1fr 1.4fr 1fr; gap: 8px; margin-top: 4px; }
  .phone .acts button { height: 44px; border-radius: 10px; padding: 0; }
  .phone .acts .now { font-size: 15px; padding: 0; }
  .phone.pro .strip { padding: 10px 12px; }
  .phone .wave { height: 34px; }
  .phone .overview.pro { gap: 3px; }
  .phone .overview.pro .head { top: -2px; bottom: 18px; }
  .phone .overview.pro > .zone { top: 30px; bottom: 18px; }
  .phone .chans { grid-template-columns: 1fr 34px 1fr; flex: 1; }
  .phone .ch { gap: 8px; }
  .phone .knobcol { gap: 4px; }
  .phone .chb { width: 28px; height: 20px; font-size: 12px; }
  .phone .ftype { font-size: 0; }
  .phone .ftype select { width: 76px; font-size: 11px; padding: 0 2px; }
  .phone .vol { min-height: 260px; }
  .phone .hp { width: 40px; }
  .phone .cross { --tw: 36px; }
  .phone .thumb { top: -12px; height: 30px; }
  .mix { display: flex; flex-direction: column; gap: 12px; min-width: 0; }
  .mix.pro { gap: 10px; }
  button { font: inherit; cursor: pointer; }
  button:disabled { cursor: default; }
  .card { border-radius: 16px; border: 1px solid var(--amp-line); background: var(--amp-panel); box-sizing: border-box; }
  .ov { padding: 16px; }
  .pro .ov { padding: 8px 12px 10px; }
  .overview { position: relative; display: flex; flex-direction: column; gap: 10px; }
  .overview.pro { gap: 4px; }
  .lane { position: relative; height: 52px; overflow: hidden; }
  .lane i, .wave i { position: absolute; inset: 0; display: grid; place-items: center; font-size: 12px; color: var(--amp-text-3); font-style: normal; }
  .blocks { position: absolute; top: 14px; height: 24px; border-radius: 4px; overflow: hidden; }
  .blocks > span { position: absolute; top: 0; bottom: 0; }
  .played { position: absolute; top: 14px; height: 24px; border-radius: 4px 0 0 4px; background: color-mix(in srgb, var(--amp-on-accent) 55%, transparent); }
  .mark { position: absolute; top: 4px; bottom: 4px; width: 2px; margin-left: -1px; background: var(--c); }
  .lane .zone { position: absolute; top: -4px; bottom: -4px; border-radius: 10px; border: 1px dashed color-mix(in srgb, var(--amp-text) 60%, transparent); background: color-mix(in srgb, var(--amp-text) 5%, transparent); }
  .overview:not(.pro) .head { position: absolute; left: 50%; top: 4px; height: 108px; width: 2px; background: var(--amp-text); }
  .ruler { display: flex; justify-content: space-between; font-size: 10px; color: var(--amp-text-3); font-weight: 700; }
  .wave { position: relative; height: 62px; display: flex; align-items: center; gap: 1px; }
  .wave > span { flex: 1; border-radius: 1px; min-height: 0; }
  .flag { position: absolute; top: -2px; width: 16px; height: 14px; margin-left: -8px; border-radius: 3px; background: var(--c); color: var(--amp-on-accent); font-size: 10px; font-weight: 800; font-style: normal; display: grid; place-items: center; }
  .overview.pro > .zone { position: absolute; top: 14px; bottom: 22px; border-radius: 6px; border: 1px dashed color-mix(in srgb, var(--amp-text) 55%, transparent); background: color-mix(in srgb, var(--amp-text) 6%, transparent); }
  .overview.pro .head { position: absolute; top: 14px; bottom: 22px; width: 2px; background: var(--amp-text); }
  .line { display: flex; justify-content: space-between; gap: 8px; font-size: 13px; color: var(--amp-text-2); }
  .pro .line { font-size: 12px; }
  .line .a { color: var(--amp-deck-a); font-weight: 700; }
  .line .b { color: var(--amp-deck-b); font-weight: 700; }
  .strip { flex: 1; padding: 14px 16px; display: flex; flex-direction: column; gap: 14px; }
  .pro .strip { padding: 12px; gap: 10px; }
  .knobs { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; justify-items: center; }
  .cross { display: flex; align-items: center; gap: 10px; --tw: 32px; }
  .cross.big { gap: 12px; --tw: 36px; }
  .cross .a { font-weight: 800; color: var(--amp-deck-a); }
  .cross .b { font-weight: 800; color: var(--amp-deck-b); }
  .vu { width: 10px; height: 64px; border-radius: 5px; flex: none; opacity: .85; }
  .xtrack { flex: 1; height: 6px; border-radius: 3px; background: var(--amp-raised); position: relative; cursor: ew-resize; touch-action: none; }
  .thumb { position: absolute; top: -11px; width: var(--tw); height: 28px; border-radius: 5px; background: var(--amp-text-soft); }
  .big .thumb { top: -12px; height: 30px; border-radius: 6px; }
  .acts { display: flex; gap: 8px; justify-content: center; }
  .acts button { height: 40px; padding: 0 16px; border-radius: 8px; font-weight: 700; }
  .pro .acts button { height: 38px; padding: 0 14px; }
  .ghost { border: 1px solid var(--amp-edge-strong); background: transparent; color: var(--amp-text); }
  .ghost.on { border-color: var(--amp-accent); color: var(--amp-accent); }
  .ghost:disabled { opacity: .5; }
  .acts .now { border: 0; background: var(--amp-accent); color: var(--amp-on-accent); font-weight: 800; padding: 0 22px; }
  .filterbox { border-top: 1px solid var(--amp-line); padding-top: 12px; display: flex; flex-direction: column; gap: 8px; }
  .fhead { display: flex; align-items: center; gap: 8px; }
  .fhead b { font-size: 14px; margin-right: auto; }
  .fhead select { height: 30px; padding: 0 10px; border-radius: 6px; border: 1px solid var(--amp-edge); background: transparent; color: var(--amp-text); font: inherit; font-size: 13px; font-weight: 600; }
  .fopts { display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); gap: 4px; padding: 3px; border-radius: 9px; border: 1px solid var(--amp-edge); }
  .fopts button { height: 32px; border-radius: 6px; border: 0; background: transparent; color: var(--amp-text-soft); font-size: 13px; font-weight: 600; white-space: nowrap; padding: 0 2px; }
  .fopts button.on { background: var(--amp-accent); color: var(--amp-on-accent); font-weight: 800; }
  .fnote { font-size: 12px; color: var(--amp-text-muted); }
  .chans { display: grid; grid-template-columns: 1fr 44px 1fr; gap: 6px; }
  .ch { display: flex; gap: 10px; align-items: stretch; }
  .ch.flip { flex-direction: row-reverse; }
  .knobcol { display: flex; flex-direction: column; gap: 6px; align-items: center; }
  .chb { width: 30px; height: 22px; border-radius: 5px; background: var(--c); color: var(--amp-on-accent); font-weight: 800; display: grid; place-items: center; }
  .knobcol :global(.label) { font-size: 11px; color: var(--amp-text-2); }
  .ftype { display: flex; flex-direction: column; gap: 2px; font-size: 10px; color: var(--amp-text-muted); font-weight: 700; }
  .ftype select { height: 28px; border-radius: 6px; border: 1px solid var(--amp-accent); background: var(--amp-well); color: var(--amp-text); font: inherit; font-size: 12px; font-weight: 700; padding: 0 4px; }
  .fadecol { display: flex; gap: 6px; align-items: stretch; }
  .ch.flip .fadecol { flex-direction: row-reverse; }
  .meter { width: 8px; border-radius: 4px; }
  .vcol { display: flex; flex-direction: column; align-items: center; gap: 6px; }
  .vol { position: relative; flex: 1; width: 6px; min-height: 190px; border-radius: 3px; background: var(--amp-raised); cursor: ns-resize; touch-action: none; }
  .vol .cap { position: absolute; left: -12px; width: 30px; height: 20px; border-radius: 4px; background: var(--amp-text-2); border-top: 2px solid var(--amp-text); box-sizing: border-box; }
  .hp { width: 34px; height: 28px; border-radius: 6px; border: 1px solid var(--amp-edge-strong); background: transparent; color: var(--amp-edge-strong); font-size: 11px; font-weight: 800; padding: 0; }
  .hp:not(:disabled) { color: var(--amp-text-2); }
  .hp.on { border-color: var(--amp-accent); color: var(--amp-accent); }
  .hp.small { height: 24px; font-size: 10px; }
  .scale { display: flex; flex-direction: column; justify-content: space-between; align-items: center; padding: 28px 0 40px; font-size: 10px; color: var(--amp-text-3); font-weight: 700; }
  .subs { flex: 1; border-top: 1px solid var(--amp-line); padding-top: 10px; display: flex; flex-direction: column; gap: 6px; }
  .subs > b { font-size: 11px; letter-spacing: 1.2px; color: var(--amp-text-muted); text-align: center; }
  .subgrid { flex: 1; display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; }
  .sub { display: flex; flex-direction: column; align-items: center; gap: 6px; }
  .sub.dim { opacity: .5; }
  .sv { position: relative; flex: 1; min-height: 110px; width: 18px; border-radius: 3px; background: var(--amp-raised); display: flex; flex-direction: column; justify-content: flex-end; cursor: ns-resize; touch-action: none; }
  .sfill { display: block; border-radius: 0 0 3px 3px; background: linear-gradient(to top, color-mix(in srgb, var(--c) 70%, black), var(--c)); }
  .scap { position: absolute; left: -8px; right: -8px; height: 16px; border-radius: 3px; background: var(--amp-edge-strong); border: 1px solid var(--amp-text-3); display: grid; place-items: center; box-sizing: border-box; }
  .scap span { width: 70%; height: 3px; border-radius: 2px; background: var(--c); }
  .sn { width: 24px; height: 22px; border-radius: 6px; background: var(--c); color: var(--amp-on-accent); font-weight: 800; font-size: 12px; display: grid; place-items: center; }
</style>
