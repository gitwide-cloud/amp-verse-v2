<script lang="ts">
  // DJ, following the "DJ (new concept)" mockup: who mixes (DJ⚡Ai or you), the vibe,
  // tempo, Simple / Pro and 2 / 6 decks; Deck A · mix · Deck B; the song browser below.
  // On phones Deck A, the mix and Deck B are swipe pages.
  import { onMount } from 'svelte'
  import { Dialog, Pager } from '@amp/kit'
  import Deck from '../components/dj/Deck.svelte'
  import Mixer from '../components/dj/Mixer.svelte'
  import Browser from '../components/dj/Browser.svelte'
  import DeckStrips from '../components/dj/DeckStrips.svelte'
  import SongPicker from '../components/dj/SongPicker.svelte'
  import { dj, outName as djOutName, sortOutputs, type SourceKind, type Style } from '../lib/dj.svelte'
  import { call } from '../lib/engine'

  interface Summary { id: string, name: string, smart: boolean, kind?: SourceKind }
  const STYLES: { id: Style, name: string, about: string }[] = [
    { id: 'hype', name: 'Hype', about: 'Quick, punchy mixes on the drop' },
    { id: 'steady', name: 'Steady', about: 'Smooth mixes on the phrase' },
    { id: 'chill', name: 'Chill', about: 'Long, gentle fades, softer highs' },
  ]
  // Hype, Steady and Chill are the player's modes; the DJ add-on adds the three Amped⚡ modes from v1.
  // A vibe shapes how songs mix (cues, filters, loudness, tricks). It never picks the next song:
  // playlists play in order, and only a smart playlist picks by energy, following the vibe (issue 128).
  // The engine side is issue 123.
  const AMPED: { id: Style, name: string, about: string }[] = [
    { id: 'basic', name: 'Basic', about: 'Whole songs, beat-matched fades' },
    { id: 'mashup', name: 'Mashup', about: 'Vocals over a beat when stems allow' },
    { id: 'festival', name: 'Festival', about: 'Matches drops, short vocal calls' },
  ]
  let picking = $state(false)
  let target: 'a' | 'b' = $state('a')
  let padFor: number | null = $state(null)
  let width = $state(1400)
  let page = $state(0)
  let outputs: string[] = $state([])
  let outsOpen = $state(false)
  let lists: Summary[] = $state([])
  let vibe = $state(false)
  const narrow = $derived(width < 1000)
  const pro = $derived(dj.prefs.view === 'pro')
  const six = $derived(pro && dj.prefs.six)
  const master = $derived(dj.state ? (['a', 'b'] as const).find(d => dj.state![d].playing) : undefined)
  const bpm = $derived(master && dj.state![master].bpm ? (dj.state![master].bpm! * dj.state![master].rate).toFixed(1) : '–')
  const styleName = $derived([...STYLES, ...AMPED].find(s => s.id === dj.prefs.style)?.name ?? 'Steady')

  onMount(() => {
    const stop = dj.start()
    call<string[]>('dj', 'outputs').then(o => (outputs = o)).catch(() => {})
    dj.restoreOutputs()
    call<Summary[]>('playlists', 'list').then(l => {
      lists = l
      if (dj.backup) return
      const source = l.find(x => x.id === dj.prefs.playlist) ?? l.find(x => /demo/i.test(x.name)) ?? l[0]
      if (source) dj.selectSource(source)
      else dj.setPrefs({ playlist: '', sourceType: undefined })
    }).catch(() => {})
    return stop
  })
  function pick(deck: 'a' | 'b') { target = deck; picking = true }
  const outputName = (o: string) => o === 'default' ? 'System default' : o === 'null' ? 'No sound' : o
  async function mixer(auto: boolean) {
    if (auto === dj.auto) return
    if (!auto) { await dj.takeOver(); return }
    if (!dj.prefs.playlist) { vibe = true; return }
    await dj.handBack()
  }
  async function setVibe(patch: { style?: Style, playlist?: string }) {
    if (patch.playlist) {
      const source = lists.find(x => x.id === patch.playlist)
      if (!source) return
      dj.selectSource(source)
    }
    if (patch.style) dj.setPrefs({ style: patch.style })
    if (dj.plan?.running && !dj.state?.manual) await dj.startAi(dj.prefs.playlist, dj.prefs.style)
  }
</script>

<div class="dj" bind:clientWidth={width}>
  {#if dj.status === 'loading'}
    <p class="state">Starting the DJ…</p>
  {:else if dj.status === 'missing'}
    <p class="state">The DJ isn't installed in this edition.</p>
  {:else if dj.status === 'error'}
    <div class="state"><b>Couldn't reach the DJ.</b><span>{dj.problem}</span><button class="pill" onclick={() => dj.load()}>Try again</button></div>
  {:else}
    <header class="bar">
      {#if dj.aiInstalled}
        <div class="seg" role="group" aria-label="Who mixes">
          <button aria-pressed={dj.auto} class:on={dj.auto} class="ai" onclick={() => mixer(true)}>DJ⚡Ai mixes</button>
          <button aria-pressed={!dj.auto} class:on={!dj.auto} onclick={() => mixer(false)}>I mix</button>
        </div>
        <button class="pill outline" onclick={() => (vibe = true)} aria-haspopup="dialog">Vibe · {styleName} ▾</button>
      {/if}
      <span class="grow"></span>
      <span class="bpm">{bpm} <small>BPM</small></span>
      <div class="seg" role="group" aria-label="View">
        <button aria-pressed={!pro} class:on={!pro} onclick={() => dj.setPrefs({ view: 'simple' })}>Simple</button>
        <button aria-pressed={pro} class:on={pro} onclick={() => dj.setPrefs({ view: 'pro' })}>Pro</button>
      </div>
      {#if pro && !narrow}
        <div class="seg" role="group" aria-label="Decks">
          <button aria-pressed={!six} class:on={!six} onclick={() => dj.setPrefs({ six: false })}>2 decks</button>
          <button aria-pressed={six} class:on={six} onclick={() => dj.setPrefs({ six: true })}>6 decks</button>
        </div>
      {/if}
      <button class="pill outs" onclick={() => { outsOpen = true; call<string[]>('dj', 'outputs').then(o => (outputs = o)).catch(() => {}) }} title="Where the mix and your headphones play">
        <span aria-hidden="true">🔊</span> Outputs</button>
      <button class="pill rec" disabled title="Recording the mix comes with the DJ engine update">● Rec</button>
    </header>

    {#if narrow}
      <div class="tabs" role="tablist" aria-label="DJ pages">
        {#each ['Deck A', 'Mix', 'Deck B'] as name, i}
          <button role="tab" aria-selected={page === i} class:on={page === i} onclick={() => (page = i)}>{name}</button>
        {/each}
      </div>
      <Pager pages={['a', 'mix', 'b']} bind:page label="Decks and mix">
        {#snippet children(item)}
          <div class="page">
            {#if item === 'mix'}<Mixer {outputs} />{:else}<Deck deck={item as 'a' | 'b'} onload={() => pick(item as 'a' | 'b')} onpad={p => (padFor = p)} />{/if}
          </div>
        {/snippet}
      </Pager>
    {:else}
      <section class="decks" aria-label="Decks">
        <Deck deck="a" badge={six ? 'A · deck 1' : 'A'} onload={() => pick('a')} onpad={p => (padFor = p)} />
        <Mixer {outputs} />
        <Deck deck="b" badge={six ? 'B · deck 2' : 'B'} onload={() => pick('b')} onpad={p => (padFor = p)} />
      </section>
    {/if}

    {#if dj.note}<p class="note" role="status">{dj.note}</p>{/if}
    {#if six}<DeckStrips />{/if}
    <Browser />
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

<Dialog open={vibe} title="Vibe" onclose={() => (vibe = false)} width={520}>
  <label class="field"><span>Playlist DJ⚡Ai mixes</span>
    <select value={dj.prefs.playlist} onchange={e => setVibe({ playlist: e.currentTarget.value })}>
      {#if dj.backup}<option value={dj.prefs.playlist}>{dj.backup.name}</option>
      {:else if !lists.length}<option value="">No playlists yet</option>{/if}
      {#each lists as l}<option value={l.id}>{l.name}{l.smart ? ' (smart)' : ''}</option>{/each}
    </select>
  </label>
  <div class="styles" role="radiogroup" aria-label="Mixing mode">
    {#each STYLES as s}
      <button role="radio" aria-checked={dj.prefs.style === s.id} class:on={dj.prefs.style === s.id} onclick={() => setVibe({ style: s.id })}><b>{s.name}</b><small>{s.about}</small></button>
    {/each}
    <span class="amp-label adv">Amped<span class="bolt">⚡</span></span>
    {#each AMPED as s}
      <button role="radio" aria-checked={dj.prefs.style === s.id} class:on={dj.prefs.style === s.id} onclick={() => setVibe({ style: s.id })}><b>{s.name}</b><small>{s.about}</small></button>
    {/each}
  </div>
  {#if dj.prefs.style === 'mashup' || dj.prefs.style === 'festival'}
    <p class="amp-help">Uses stems when both songs have them. Without stems you hear the original vocals, with a fade when needed.</p>
  {/if}
  {#snippet actions()}
    {#if !dj.auto}<button class="amp-btn primary" disabled={!dj.prefs.playlist} onclick={async () => { vibe = false; await dj.handBack() }}>Start DJ⚡Ai</button>{/if}
    <button class="amp-btn" onclick={() => (vibe = false)}>Done</button>
  {/snippet}
</Dialog>

<style>
  .dj { flex: 1 1 100%; min-width: 0; display: flex; flex-direction: column; gap: 8px;
    background: radial-gradient(1200px 500px at 50% 30%, color-mix(in srgb, var(--amp-panel) 70%, var(--amp-bg)) 0%, var(--amp-bg-deep, var(--amp-bg)) 70%); }
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 10px; padding: 14px 24px; }
  .grow { flex: 1; }
  .seg { display: flex; background: var(--amp-panel); border-radius: 999px; padding: 4px; }
  .seg button { height: 34px; padding: 0 14px; border: 0; border-radius: 999px; font: inherit; font-weight: 700; background: transparent; color: var(--amp-text-soft); cursor: pointer; }
  .seg button.on { background: var(--amp-text); color: var(--amp-bg-deep, var(--amp-bg)); }
  .seg button.ai.on { background: var(--amp-deck-b); color: var(--amp-on-deck-b); }
  .pill { height: 34px; padding: 0 14px; border-radius: 999px; border: 0; font: inherit; font-weight: 700; cursor: pointer; background: var(--amp-raised-low); color: var(--amp-text); }
  .outline { background: none; border: 1px solid var(--amp-border); color: var(--amp-text-soft); font-weight: 600; }
  .rec { background: color-mix(in srgb, var(--amp-danger) 18%, transparent); color: var(--amp-danger-soft); }
  .rec:disabled { opacity: .6; cursor: default; }
  .bpm { font-family: var(--amp-font-display, inherit); font-weight: 700; font-size: 18px; font-variant-numeric: tabular-nums; }
  .bpm small { font-size: 12px; color: var(--amp-text-dim); font-weight: 600; }
  .out select { height: 34px; padding: 0 10px; border-radius: 999px; border: 1px solid var(--amp-border); background: none; color: var(--amp-text-soft); font: inherit; font-size: 13px; font-weight: 600; max-width: 200px; }
  .decks { display: flex; flex-wrap: nowrap; align-items: flex-start; justify-content: center; gap: 28px; padding: 8px 24px 16px; }
  .tabs { display: flex; gap: 4px; padding: 0 12px; }
  .tabs button { flex: 1; height: 36px; border-radius: 999px; border: 0; background: var(--amp-panel); color: var(--amp-text-soft); font: inherit; font-weight: 700; }
  .tabs button.on { background: var(--amp-text); color: var(--amp-bg-deep, var(--amp-bg)); }
  .page { display: flex; justify-content: center; padding: 10px 12px 16px; }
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
  @media (max-width: 720px) { .bar { padding: 10px 12px; gap: 8px; } .bpm, .rec { display: none; } }
</style>
