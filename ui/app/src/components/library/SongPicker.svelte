<script lang="ts">
  // Library › Playlists, middle column (issue 360): pick songs to add to the open list.
  // Filters: fits the list's last song (key and tempo), a BPM range, analysed only, rating.
  // Rows can be ticked and added together, added one by one with +, or dragged onto the editor.
  import { SearchField } from '@amp/kit'
  import { call, listen } from '../../lib/engine'
  import { toRow, type SongRow } from '../../lib/library'
  import { bpmFits, camelotFits } from '../../lib/camelot'
  import Energy5 from './Energy5.svelte'
  import RatingChip from './RatingChip.svelte'
  import SongArt from './SongArt.svelte'

  type Row = SongRow & { rating?: string, filename?:string }
  let { files = false, last = null, disabled = false, onadd }: {
    files?: boolean, last?: { bpm: number | null, key: string | null } | null, disabled?: boolean, onadd: (ids: string[]) => Promise<void> | void,
  } = $props()

  let query = $state('')
  import { libraryPreview } from '../../lib/profiles'
  import { onMount } from 'svelte'
  let pool = $state<Row[]>(($libraryPreview.songs as Row[]) ?? [])
  let total = $state($libraryPreview.total ?? 0)
  let version = 0
  onMount(() => {
    let first = true
    const stop = libraryPreview.subscribe(data => {
      if (first) { first = false; return }
      if (!data.lists && !data.songs) { pool = []; total = 0; picked = new Set(); void load() }
    })
    let timer: ReturnType<typeof setTimeout>
    const changes = listen(['library.changed'], () => {
      if (pool.length && phase === 'ready') return
      clearTimeout(timer)
      timer = setTimeout(load, 500)
    })
    return () => { version++; clearTimeout(timer); changes(); stop() }
  })
  let phase: 'loading' | 'ready' | 'error' = $state('loading')
  let fits = $state(false)
  let analysedOnly = $state(false)
  let bpmOpen = $state(false)
  let bpmMin: number | null = $state(null)
  let bpmMax: number | null = $state(null)
  let keyFilter = $state('')
  let rating = $state('any')
  let picked = $state(new Set<string>())

  async function load() {
    const request = ++version
    const search = query.trim()
    phase = 'loading'
    try {
      const page = await call<{ songs: Record<string, unknown>[], total: number }>('library', 'songs', { query: query.trim() || undefined, offset: 0, limit: 400 })
      if (request !== version || search !== query.trim()) return
      pool = page.songs.map(s => ({ ...toRow(s), filename:typeof s.path === 'string' ? s.path.split(/[\\/]/).pop() : undefined, rating: typeof s.rating === 'string' ? s.rating : undefined }))
      total = page.total; phase = 'ready'
      if (!search) libraryPreview.update(data => ({ ...data, songs: pool, total }))
    } catch (e) {
      if (request !== version) return
      if ((e as {code?:string}).code === 'denied') { pool = []; total = 0 }
      phase = 'error'
    }
  }
  $effect(() => { query; const t = setTimeout(load, 200); return () => clearTimeout(t) })

  const shown = $derived(pool.filter(r =>
    (!keyFilter || r.key === keyFilter) &&
    (!fits || !last || (camelotFits(r.key, last.key) && bpmFits(r.bpm, last.bpm))) &&
    (!analysedOnly || r.analysis === 'done' || r.analysis === 'yours') &&
    (bpmMin == null || (r.bpm ?? 0) >= bpmMin) && (bpmMax == null || (r.bpm ?? 0) <= bpmMax) &&
    (rating === 'any' || (r.rating ?? 'unrated') === rating)))
  const bpmLabel = $derived(bpmMin != null || bpmMax != null ? `BPM ${bpmMin ?? '…'}–${bpmMax ?? '…'}` : 'BPM')

  function toggle(id: string) { const s = new Set(picked); if (s.has(id)) s.delete(id); else s.add(id); picked = s }
  const selected = $derived(shown.filter(r => picked.has(r.id)).map(r => r.id))
  async function addPicked() {
    const ids = selected
    if (!ids.length) return
    await onadd(ids)
    picked = new Set([...picked].filter(id => !ids.includes(id)))
  }
  function drag(e: DragEvent, r: Row) {
    const ids = picked.has(r.id) ? shown.filter(x => picked.has(x.id)).map(x => x.id) : [r.id]
    e.dataTransfer?.setData('application/x-amp-songs', JSON.stringify(ids))
    e.dataTransfer?.setData('text/plain', `${ids.length} ${ids.length === 1 ? 'song' : 'songs'}`)
    if (e.dataTransfer) e.dataTransfer.effectAllowed = 'copy'
  }
  const ok = (r: Row) => r.analysis === 'done' || r.analysis === 'yours'
</script>

<section class="picker" aria-label="Songs to add">
  <header>
    <h2>Songs <span>· {shown.length.toLocaleString()} {shown.length === 1 ? 'song' : 'songs'}{#if total > pool.length} of {total.toLocaleString()}{/if}</span></h2>
  </header>
  <SearchField bind:value={query} placeholder="Search songs to add" label="Search songs to add" />
  <div class="chips">
    <button class="chip" class:on={fits} aria-pressed={fits} disabled={!last} title={last ? 'Close key and tempo to the last song in the list' : 'Add a song to the list first'} onclick={() => (fits = !fits)}>✨ Fits last song</button>
    <span class="bpm">
      <button class="chip" class:on={bpmMin != null || bpmMax != null} aria-expanded={bpmOpen} onclick={() => (bpmOpen = !bpmOpen)}>{bpmLabel} ▾</button>
      {#if bpmOpen}
        <span class="range">
          <input type="number" min="40" max="220" placeholder="From" aria-label="Lowest BPM" value={bpmMin ?? ''} oninput={e => (bpmMin = e.currentTarget.value ? +e.currentTarget.value : null)} />
          <input type="number" min="40" max="220" placeholder="To" aria-label="Highest BPM" value={bpmMax ?? ''} oninput={e => (bpmMax = e.currentTarget.value ? +e.currentTarget.value : null)} />
          <button class="link" onclick={() => { bpmMin = null; bpmMax = null; bpmOpen = false }}>Clear</button>
        </span>
      {/if}
    </span>
    <button class="chip" class:on={analysedOnly} aria-pressed={analysedOnly} onclick={() => (analysedOnly = !analysedOnly)}>Analysed only</button>
    <select class="chip" aria-label="Key" bind:value={keyFilter}>
      <option value="">Key: any</option>
      {#each [...new Set(pool.map(r => r.key).filter(Boolean))].sort() as key}<option value={key}>{key}</option>{/each}
    </select>
    <select class="chip" class:on={rating !== 'any'} aria-label="Rating" bind:value={rating}>
      <option value="any">Rating: any</option><option value="all">All ages</option><option value="teen">Teen</option>
      <option value="explicit">Explicit</option><option value="adult">Adult</option><option value="unrated">Unrated</option>
    </select>
  </div>

  {#if phase === 'error'}<p class="calm">Couldn't load songs. <button class="link" onclick={load}>Try again</button></p>
  {:else if phase === 'ready' && !shown.length}<p class="calm">{pool.length ? 'No songs match these filters.' : 'No songs in the library yet.'}</p>{/if}

  <div class="table" role="table" aria-label="Songs">
    <div class="row head" role="row">
      <span role="columnheader" class="ck"></span><span role="columnheader">Track</span><span role="columnheader">BPM</span><span role="columnheader">Key</span>
      <span role="columnheader">Energy</span><span role="columnheader">Rating</span><span role="columnheader" class="c">✓</span><span role="columnheader"></span>
    </div>
    {#each shown as r (r.id)}
      <div class="row" role="row" class:sel={picked.has(r.id)} draggable="true" ondragstart={e => drag(e, r)}>
        <span role="cell" class="ck"><input type="checkbox" aria-label="Select {r.title}" checked={picked.has(r.id)} onchange={() => toggle(r.id)} /></span>
        <span role="cell" class="track"><SongArt id={r.id} title={r.title} art={r.art} size={40} /><span class="t"><b>{r.title}</b><small>{files && r.filename ? r.filename : r.artist}</small></span></span>
        <span role="cell" class="num">{r.bpm ? Math.round(r.bpm) : '–'}</span>
        <span role="cell" class="num">{r.key ?? '–'}</span>
        <span role="cell"><Energy5 value={r.energy} /></span>
        <span role="cell"><RatingChip rating={r.rating} /></span>
        <span role="cell" class="c">{#if ok(r)}<span class="okmark" title="Analysed">✓</span>{:else if r.analysis === 'failed'}<span class="bad" title="Analysis failed">!</span>{:else}<span class="dim" title="Not analysed yet">·</span>{/if}</span>
        <span role="cell"><button class="add" aria-label="Add {r.title}" disabled={disabled} onclick={() => onadd([r.id])}>+</button></span>
      </div>
    {/each}
  </div>
  <footer>
    <span>{selected.length} selected</span>
    <button class="amp-btn primary" disabled={disabled || !selected.length} onclick={addPicked}>✓ Add selected</button>
  </footer>
</section>

<style>
  .picker { container-type: inline-size; display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  footer {position:sticky;bottom:0;background:var(--amp-panel);padding:8px 0}
  header,footer { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
  h2 { margin: 0; font-size: 20px; font-weight: 800; }
  h2 span { font-size: 14px; font-weight: 500; color: var(--amp-text-muted); }
  .chips { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; }
  .chip { height: 32px; padding: 0 12px; border-radius: var(--amp-radius-pill); border: 1px solid var(--amp-border); background: var(--amp-panel); color: var(--amp-text); font: 600 13px var(--amp-font); cursor: pointer; }
  .chip.on { border-color: var(--amp-accent); color: var(--amp-accent); background: color-mix(in srgb, var(--amp-accent) 12%, transparent); }
  .chip:disabled { opacity: .45; cursor: default; }
  .bpm { position: relative; display: inline-flex; gap: 6px; align-items: center; }
  .range { display: inline-flex; gap: 6px; align-items: center; }
  .range input { width: 64px; height: 32px; padding: 0 8px; border-radius: 8px; border: 1px solid var(--amp-border); background: var(--amp-field); color: var(--amp-text); }
  .table { max-height:50dvh; display: flex; flex-direction: column; border: 1px solid var(--amp-line); border-radius: var(--amp-radius-md); overflow: hidden auto; }
  .row { flex:none; display: grid; grid-template-columns: 26px minmax(120px, 1fr) 36px 34px 46px 62px 18px 32px; align-items: center; gap: 6px; padding: 6px 8px; border-top: 1px solid var(--amp-line); font-size: 13px; }
  .row.head { border-top: 0; font: var(--amp-label); letter-spacing: var(--amp-label-spacing); color: var(--amp-text-dim); text-transform: uppercase; background: var(--amp-panel); }
  .row:not(.head):hover { background: var(--amp-raised-low); }
  .row.sel { background: color-mix(in srgb, var(--amp-accent) 10%, transparent); }
  .ck input { width: 16px; height: 16px; accent-color: var(--amp-accent); }
  .track { display: flex; align-items: center; gap: 10px; min-width: 0; }
  .t { display: flex; flex-direction: column; min-width: 0; }
  .t b, .t small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .t b { font-weight: 600; font-size: 14px; }
  .t small { color: var(--amp-text-muted); }
  .num { font-variant-numeric: tabular-nums; color: var(--amp-text-soft); }
  .c { text-align: center; }
  .okmark { color: var(--amp-ok); font-weight: 800; }
  .bad { color: var(--amp-danger); font-weight: 800; }
  .dim { color: var(--amp-text-dim); }
  .add { width: 30px; height: 30px; border-radius: 8px; border: 1px solid var(--amp-border); background: none; color: var(--amp-text); font-size: 18px; line-height: 1; cursor: pointer; }
  .add:hover:not(:disabled) { border-color: var(--amp-accent); color: var(--amp-accent); }
  .calm { color: var(--amp-text-muted); margin: 0; }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  @container (max-width: 480px) { .row { grid-template-columns: 26px minmax(0, 1fr) 36px 32px 32px; } .row > :nth-child(5), .row > :nth-child(6), .row > :nth-child(7) { display: none; } }
</style>
