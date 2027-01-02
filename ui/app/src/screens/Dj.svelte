<script lang="ts">
  // DJ, following the "DJ (new concept)" mockup: who mixes (DJ⚡Ai or you), the vibe,
  // tempo, Simple / Pro and 2 / 6 decks; Deck A · mix · Deck B; the song browser below.
  // On phones Deck A, the mix and Deck B are swipe pages.
  import { onMount } from 'svelte'
  import { Dialog, Pager } from '@amp/kit'
  import Deck from '../components/dj/Deck.svelte'
  import Mixer from '../components/dj/Mixer.svelte'
  import Browser from '../components/dj/Browser.svelte'
  import SideDeck from '../components/dj/SideDeck.svelte'
  import SongPicker from '../components/dj/SongPicker.svelte'
  import MeBadge from '../components/MeBadge.svelte'
  import { dj, outName as djOutName, sortOutputs, type Style } from '../lib/dj.svelte'
  import { call, listen } from '../lib/engine'

  import { djSources, type DjSource as Summary } from '../lib/djSources'
  import MoodPicker from '../components/MoodPicker.svelte'
  import { moodSkips } from '../lib/moods'
  import { vibeFor, vibeGroups } from '../lib/vibes'
  let picking = $state(false)
  let target: 'a' | 'b' = $state('a')
  let padFor: number | null = $state(null)
  let width = $state(1400)
  let page = $state(1) // phones open on the Mixer page (issue 360 phone mockup)
  let outputs: string[] = $state([])
  let outsOpen = $state(false)
  // Keep a newly created station available while the source mirror catches up.
  const requested = dj.manualSource
  let lists: Summary[] = $state(requested ? [requested] : [])
  let trick = $state('auto')
  let changingTrick = $state(false)
  async function selectTrick(el: HTMLSelectElement) {
    changingTrick = true
    const filter = el.value
    try {
      if (await dj.act('dj.ai', 'set_filter', { filter })) trick = filter
      else el.value = trick
    } finally { changingTrick = false }
  }
  let vibe = $state(false)
  let listsState = $state<'loading' | 'ready' | 'failed'>('loading')
  let listsError = $state('')
  let pending = false
  let reload = false
  let closed = false
  let retry: ReturnType<typeof setTimeout> | undefined
  const hasSelection = $derived(!!dj.backup || lists.some(l => l.id === dj.prefs.playlist))

  async function loadLists(attempt = 0) {
    if (pending || closed) return
    clearTimeout(retry)
    pending = true
    listsState = 'loading'
    listsError = ''
    try {
      const next = await djSources()
      if (closed) return
      lists = requested && !next.some(l => l.id === requested.id) ? [requested, ...next] : next
      listsState = 'ready'
      if (!dj.backup) {
        // A just-created station may not be in the local mirror yet.
        const source = dj.prefs.playlist
          ? next.find(x => x.id === dj.prefs.playlist && !x.owner)
          : next[0]
        if (source) dj.selectSource(source)
      }
    } catch (e) {
      if (closed) return
      if (/timed out|timeout|busy/i.test((e as Error).message) && attempt < 3) {
        retry = setTimeout(() => void loadLists(attempt + 1), 3000)
      } else {
        listsError = (e as Error).message || 'Could not load your lists.'
        listsState = 'failed'
      }
    } finally {
      pending = false
      if (reload) { reload = false; void loadLists() }
    }
  }
  function clearManual() {
    if (dj.manualSource) {
      dj.manualSource = null
      dj.warming = false
    }
  }
  $effect(() => {
    if (!dj.manualSource) return
    page = 1
    if (dj.status === 'missing' || dj.status === 'error') clearManual()
  })
  let startError = $state('')
  async function beginMix() {
    startError = ''
    if (await dj.handBack()) vibe = false
    else startError = dj.note || 'The mix could not start. Try again.'
  }
  function openMixing() {
    startError = ''
    vibe = true
    void loadLists()
  }
  const narrow = $derived(width < 1000)
  const pro = $derived(dj.prefs.view === 'pro')
  // Issue 360: Pro always has decks 3–6 beside A and B (desktop only).
  const six = $derived(pro && !narrow && dj.prefs.six)
  const master = $derived(dj.reference)
  const bpm = $derived(master && dj.state![master].bpm ? (dj.state![master].bpm! * dj.state![master].rate).toFixed(1) : '–')
  const styleName = $derived(vibeFor(dj.prefs.style).name)

  onMount(() => {
    call<{filter:string}>('dj.ai','filter').then(r => {
      if (r?.filter && !changingTrick) trick = r.filter
    }).catch(() => {})
    const stop = dj.start()
    call<string[]>('dj', 'outputs').then(o => (outputs = o)).catch(() => {})
    dj.restoreOutputs()
    void loadLists()
    const unsubscribe = listen(['playlists.changed'], () => {
      if (pending) reload = true
      else void loadLists()
    })
    return () => { closed = true; clearManual(); clearTimeout(retry); unsubscribe(); stop() }
  })
  function pick(deck: 'a' | 'b') { target = deck; picking = true }
  const outputName = (o: string) => o === 'default' ? 'System default' : o === 'null' ? 'No sound' : o
  async function setVibe(patch: { style?: Style, playlist?: string }) {
    if (patch.playlist) {
      const source = lists.find(x => x.id === patch.playlist)
      if (!source) return
      dj.selectSource(source)
    }
    if (patch.style) {
      if (dj.auto && !await dj.act('dj.ai', 'set_vibe', { energy_style: patch.style, mood_skips: moodSkips() })) return
      dj.setPrefs({ style: patch.style })
      return
    }
    if (dj.plan?.running && !dj.state?.manual) await dj.startAi(dj.prefs.playlist, dj.prefs.style)
  }
</script>

{#snippet tricks()}
  <label class="pill nd">Tricks
    <select aria-label="Tricks" value={trick} disabled={changingTrick || dj.starting} onchange={e => selectTrick(e.currentTarget)}>
      <option value="auto">Auto</option>
      <option value="off">Off</option>
      <option value="sweep">Sweep</option>
      <option value="echo_out">Echo out</option>
      <option value="low_pass">Low pass</option>
      <option value="high_pass">High pass</option>
    </select>
  </label>
{/snippet}

<div class="dj" class:pro bind:clientWidth={width}>
  {#if dj.status === 'loading'}
    <p class="state">Starting the DJ…</p>
  {:else if dj.status === 'missing'}
    <p class="state">The DJ isn't installed in this edition.</p>
  {:else if dj.status === 'error'}
    <div class="state"><b>Couldn't reach the DJ.</b><span>{dj.problem}</span><button class="pill" onclick={() => dj.load()}>Try again</button></div>
  {:else}
    {#if narrow}
      <div class="ptop"><button class="pill small" onclick={() => { outsOpen = true; call<string[]>('dj', 'outputs').then(o => (outputs = o)).catch(() => {}) }}>Outputs</button>
        <span class="pill small static">{bpm} BPM</span><MeBadge size={34} /></div>
    {/if}
    <header class="bar">
      <h1><img src="/amp-dj.png" alt="AMP DJ" width="150" height="50" /></h1>
      {#if dj.aiInstalled}
        <div class="seg" role="radiogroup" aria-label="Who mixes">
          <button role="radio" aria-checked={dj.auto} class:on={dj.auto} aria-haspopup="dialog" onclick={openMixing}>DJ⚡Ai mixes</button>
          <button role="radio" aria-checked={!dj.auto} class:on={!dj.auto} onclick={() => dj.takeOver()}>I mix</button>
        </div>
        {#if !narrow}<button class="pill" onclick={openMixing} aria-haspopup="dialog">Vibe · {styleName} ▾</button>{@render tricks()}{/if}
      {/if}
      {#if !narrow}
      <span class="pill static">{bpm} BPM</span>
      <div class="seg" role="radiogroup" aria-label="View">
        <button role="radio" aria-checked={!pro} class:on={!pro} onclick={() => dj.setPrefs({ view: 'simple' })}>Simple</button>
        <button role="radio" aria-checked={pro} class:on={pro} onclick={() => dj.setPrefs({ view: 'pro' })}>Pro</button>
      </div>
      {#if pro && !narrow}
        <label class="pill nd"><span class="sr">Decks</span>
          <select value={dj.prefs.six ? '6' : '2'} onchange={e => dj.setPrefs({ six: e.currentTarget.value === '6' })}><option value="6">6 decks</option><option value="2">2 decks</option></select> ▾</label>
      {/if}
      <span class="grow"></span>
      <button class="pill" onclick={() => { outsOpen = true; call<string[]>('dj', 'outputs').then(o => (outputs = o)).catch(() => {}) }} title="Where the mix and your headphones play">Outputs</button>
      <button class="pill" disabled title="Recording the mix comes with the DJ engine update"><span class="dot">●</span> Rec</button>
      <MeBadge size={pro ? 30 : 32} />
      {/if}
    </header>
    {#each ['a', 'b'] as const as deck}
      {#if dj.deck(deck)?.reconnecting}
        <p class="note" role="status">Deck {deck.toUpperCase()} · Reconnecting to the music server…</p>
      {/if}
    {/each}
    {#if narrow && dj.auto}
      <div class="phone">
        <div class="choices"><button class="pill" onclick={openMixing} aria-haspopup="dialog">Vibe · {styleName} ▾</button>{@render tricks()}</div>
        <div class="two"><Deck deck="a" compact onload={() => pick('a')} onpad={p => (padFor = p)} /><Deck deck="b" compact onload={() => pick('b')} onpad={p => (padFor = p)} /></div>
        <Mixer {outputs} phone />
        <Browser compact {lists} {listsState} retry={() => loadLists()} />
      </div>
    {:else if narrow}
      <nav class="tabs" aria-label="Swipe pages">
        {#each ['Deck A', 'Mixer', 'Deck B'] as name, i}
          <button aria-current={page === i ? 'page' : undefined} class:on={page === i} class:a={i === 0} class:b={i === 2} onclick={() => (page = i)}>{name}</button>
        {/each}
      </nav>
      <div class="pages">
        <span class="edge l" aria-hidden="true"></span><span class="edge r" aria-hidden="true"></span>
        <Pager pages={['a', 'mix', 'b']} bind:page label="Decks and mixer">
          {#snippet children(item)}
            <div class="page">
              {#if item === 'mix'}<Mixer {outputs} phone />{:else}<Deck deck={item as 'a' | 'b'} onload={() => pick(item as 'a' | 'b')} onpad={p => (padFor = p)} />{/if}
            </div>
          {/snippet}
        </Pager>
      </div>
      <p class="dots" aria-hidden="true"><span>‹ Deck A</span><i class:on={page === 0}></i><i class:on={page === 1}></i><i class:on={page === 2}></i><span>Deck B ›</span></p>
    {:else}
      <section class="decks" class:six aria-label="Decks">
        {#if six}<div class="sidecol"><b>DECKS 3 · 5</b><SideDeck slot={3} /><SideDeck slot={5} /></div>{/if}
        <Deck deck="a" onload={() => pick('a')} onpad={p => (padFor = p)} />
        <Mixer {outputs} />
        <Deck deck="b" onload={() => pick('b')} onpad={p => (padFor = p)} />
        {#if six}<div class="sidecol r"><b>DECKS 4 · 6</b><SideDeck slot={4} /><SideDeck slot={6} /></div>{/if}
      </section>
    {/if}

    {#if dj.note}<p class="note" role="status">{dj.note}</p>{/if}
    {#if !narrow || !dj.auto}<Browser {lists} {listsState} retry={() => loadLists()} />{/if}
  {/if}
</div>

<SongPicker open={picking} bind:deck={target} onclose={() => (picking = false)} />

<SongPicker open={padFor !== null} pad={padFor ?? 0} deck={target} onclose={() => (padFor = null)} />

<Dialog open={outsOpen} title="Outputs" onclose={() => (outsOpen = false)} width={440}>
  <label class="route"><span class="amp-label">The mix (what everyone hears)</span>
    <select class="amp-field" value={dj.mainOut} onchange={e => dj.setMain(e.currentTarget.value)}>
      {#each outputs.length ? sortOutputs(outputs) : ['default'] as o}<option value={o}>{djOutName(o)}</option>{/each}
    </select></label>
  <label class="route"><span class="amp-label">Headphones (preview and cue)</span>
    <select class="amp-field" value={dj.phonesOut} onchange={e => dj.setPhones(e.currentTarget.value)}>
      {#each outputs.length ? sortOutputs(outputs) : ['default'] as o}<option value={o}>{djOutName(o)}</option>{/each}
    </select></label>
  <p class="amp-help">Automatic follows what's connected: earbuds, the car, a USB controller. Pick a device to stay on it.</p>
  <p class="amp-help">Preview and the cue buttons play on the headphones output, so you can listen ahead without the room hearing it. Use two different outputs for that, such as the speaker and your earbuds, or a USB DJ controller's two outputs.</p>
  {#if outputs.length <= 1}<p class="amp-help">Only one output is showing. Plug in or connect headphones, then reopen this.</p>{/if}
  {#snippet actions()}<button class="amp-btn primary" onclick={() => (outsOpen = false)}>Done</button>{/snippet}
</Dialog>

<Dialog open={vibe} title="DJ⚡Ai mixing" onclose={() => { if (!dj.starting) vibe = false }} width={520}>
  {#if startError}<p class="amp-error" role="alert">{startError}</p>{/if}
  {#if dj.starting}<progress aria-label="DJ warming up"></progress>{/if}
  <label class="field"><span>Station, playlist or crate</span>
    <select disabled={dj.starting || (!lists.length && !dj.backup)} value={hasSelection ? dj.prefs.playlist : ''} onchange={e => setVibe({ playlist: e.currentTarget.value })}>
      {#if dj.backup && !lists.some(s => s.id === dj.prefs.playlist)}<option value={dj.prefs.playlist}>{dj.backup.name}</option>
      {:else if !lists.length}<option value="">{listsState === 'loading' ? 'Loading your lists…' : listsState === 'failed' ? 'Lists unavailable' : 'No stations, playlists or crates yet'}</option>{/if}
      {#if lists.length && !hasSelection}<option value="">Choose a source</option>{/if}
      {#each lists as l}<option value={l.id}>{l.name} · {l.kind === 'crate' ? 'Crate' : l.smart || l.kind === 'smart' ? 'Station' : 'Playlist'}</option>{/each}
    </select>
  </label>
  {#if listsError}<span class="amp-error" role="alert">{listsError}</span>{/if}
  {#if listsState !== 'loading' && (!lists.length || listsError)}
    <button class="amp-btn small" onclick={() => loadLists()}>{listsError ? 'Try again' : 'Refresh lists'}</button>
  {/if}
  <div class="styles" role="radiogroup" aria-label="Mixing mode">
    {#each vibeGroups as group, index}
      {#if index}<span class="amp-label adv">{group.name}<span class="bolt">⚡</span></span>{/if}
      {#each group.vibes as s}
        <button role="radio" disabled={dj.starting} aria-checked={dj.prefs.style === s.id} class:on={dj.prefs.style === s.id} onclick={() => setVibe({ style: s.id })}><b>{s.name}</b><small>{s.about}</small></button>
      {/each}
    {/each}
  </div>
  <MoodPicker onchange={() => setVibe({ style: dj.prefs.style })} />
  {#if vibeFor(dj.prefs.style).stems}
    <p class="amp-help">Uses stems when both songs have them. Without stems you hear the original vocals, with a fade when needed.</p>
  {/if}
  {#snippet actions()}
    {#if !dj.auto || dj.starting}<button class="amp-btn primary" disabled={!hasSelection || dj.starting} onclick={beginMix}>{dj.starting ? 'DJ warming up…' : 'Start DJ⚡Ai'}</button>{/if}
    <button class="amp-btn" disabled={dj.starting} onclick={() => (vibe = false)}>Done</button>
  {/snippet}
</Dialog>

<style>
  /* Issue 360 DJ mockup: Simple and Pro. */
  .dj { flex: 1 1 100%; min-width: 0; display: flex; flex-direction: column; gap: 14px; padding: 14px 20px 16px; box-sizing: border-box; background: var(--amp-bg); }
  .dj.pro { gap: 12px; padding: 12px 16px 14px; }
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }
  .pro .bar { gap: 8px; }
  .bar h1 { margin: 0 10px 0 0; font-size: 40px; font-weight: 800; line-height: 1; }
  .bar h1 img { display: block; width: 3.75em; height: auto; filter: drop-shadow(0 1px 2px var(--amp-scrim)); }
  .pro .bar h1 { margin-right: 8px; font-size: 34px; }
  .grow { flex: 1; }
  .seg { display: flex; padding: 3px; border-radius: 9px; border: 1px solid var(--amp-edge); }
  .seg button { height: 34px; padding: 0 14px; border-radius: 6px; border: 0; font: inherit; font-weight: 600; background: transparent; color: var(--amp-text-soft); cursor: pointer; }
  .pro .seg button { height: 32px; padding: 0 12px; }
  .seg button.on { background: var(--amp-accent); color: var(--amp-on-accent); font-weight: 800; }
  .pill { height: 40px; padding: 0 14px; border-radius: 8px; border: 1px solid var(--amp-edge); background: transparent; color: var(--amp-text); font: inherit; font-weight: 600; cursor: pointer; display: inline-flex; align-items: center; gap: 4px; box-sizing: border-box; }
  .pro .pill { height: 38px; padding: 0 12px; }
  .pill.static { font-weight: 700; cursor: default; font-variant-numeric: tabular-nums; }
  .pill:disabled { cursor: default; }
  .pill .dot { color: var(--amp-danger-soft, var(--amp-danger)); }
  .pill.nd select { appearance: none; border: 0; background: transparent; color: inherit; font: inherit; font-weight: 600; cursor: pointer; padding: 0; }
  .pill.nd select option { background: var(--amp-panel); }
  .decks { display: grid; grid-template-columns: minmax(300px, 1fr) minmax(380px, 1.25fr) minmax(300px, 1fr); gap: 14px; align-items: stretch; }
  .pro .decks { grid-template-columns: minmax(250px, 1fr) minmax(360px, 1.3fr) minmax(250px, 1fr); gap: 10px; }
  .pro .decks.six { grid-template-columns: 172px minmax(250px, 1fr) minmax(360px, 1.3fr) minmax(250px, 1fr) 172px; }
  .sidecol { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .sidecol > b { font-size: 11px; letter-spacing: 1.2px; color: var(--amp-text-muted); }
  .sidecol.r > b { text-align: right; }
  /* Phones (issue 360 phone mockups). */
  .ptop { display: flex; justify-content: flex-end; align-items: center; gap: 10px; margin-top: -4px; }
  .pill.small { height: 30px; padding: 0 10px; font-size: 13px; font-weight: 700; }
  .choices { display: flex; gap: 6px; flex-wrap: wrap; }
  .choices .pill { flex: 1 0 auto; padding: 0 8px; }
  .phone { display: flex; flex-direction: column; gap: 10px; }
  .two { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
  .tabs { display: flex; gap: 6px; }
  .tabs button { flex: 1; height: 30px; border-radius: 8px; border: 1px solid var(--amp-line); background: transparent; color: var(--amp-text-soft); font: inherit; font-size: 12px; font-weight: 800; }
  .tabs button.a { color: var(--amp-deck-a); }
  .tabs button.b { color: var(--amp-deck-b); }
  .tabs button.on { background: var(--amp-accent); border-color: var(--amp-accent); color: var(--amp-on-accent); }
  .pages { position: relative; margin: 0 -12px; }
  .edge { position: absolute; top: 12px; bottom: 12px; width: 12px; z-index: 1; pointer-events: none; }
  .edge.l { left: -2px; border-radius: 0 10px 10px 0; background: linear-gradient(90deg, var(--amp-deck-a), color-mix(in srgb, var(--amp-deck-a) 18%, var(--amp-bg))); }
  .edge.r { right: -2px; border-radius: 10px 0 0 10px; background: linear-gradient(270deg, var(--amp-deck-b), color-mix(in srgb, var(--amp-deck-b) 18%, var(--amp-bg))); }
  .dots { display: flex; align-items: center; justify-content: center; gap: 6px; margin: 0; font-size: 12px; color: var(--amp-text-muted); }
  .dots i { width: 6px; height: 6px; border-radius: 3px; background: var(--amp-edge-strong); }
  .dots i.on { width: 18px; background: var(--amp-accent); }
  .page { display: flex; flex-direction: column; padding: 0 16px; }
  .page :global(.mix) { margin-top: 0; }
  .note { margin: 0 24px; padding: 10px 12px; border-radius: var(--amp-radius); background: color-mix(in srgb, var(--amp-warn) 14%, transparent); color: var(--amp-warn-soft); font-size: 13px; }
  .state { display: flex; flex-direction: column; gap: 8px; align-items: flex-start; padding: 40px 24px; color: var(--amp-text-soft); }
  .field { display: flex; flex-direction: column; gap: 6px; font-size: 13px; color: var(--amp-text-soft); }
  .field select { font: inherit; font-size: 14px; padding: 8px 10px; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  .styles { display: grid; grid-template-columns: repeat(3, 1fr); gap: 6px; margin-top: 14px; }
  .styles button { display: flex; flex-direction: column; align-items: flex-start; gap: 2px; padding: 10px; text-align: left; border-radius: var(--amp-radius-sm); border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: inherit; cursor: pointer; }
  .styles button.on { border-color: var(--amp-accent); background: var(--amp-selected); }
  .styles small { font-size: 11px; color: var(--amp-text-dim); }
  .styles .adv { grid-column: 1 / -1; margin-top: 6px; }
  .styles .bolt { color: var(--amp-gold); }
  .sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); }
  .outs { display: inline-flex; align-items: center; gap: 6px; }
  .route { display: flex; flex-direction: column; gap: 6px; }
  .route select { width: 100%; }
  @media (max-width: 720px) {
    .dj { padding: 4px 14px 10px; gap: 10px; }
    .bar { gap: 10px; }
    .bar h1, .pro .bar h1 { font-size: clamp(24px, 7.5vw, 32px); margin-right: auto; }
    .bar .seg button { height: 32px; padding: 0 12px; font-size: 13px; }
  }
</style>
