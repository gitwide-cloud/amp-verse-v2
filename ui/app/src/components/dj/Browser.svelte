<script lang="ts">
  import Energy5 from '../library/Energy5.svelte'
  // The song browser under the decks, laid out like the DJ mockup: sources on the left
  // (Fits next, Requests, the whole library, then your smart playlists, playlists or crates),
  // and the chosen source's songs on the right as a compact table with Preview and load to A or B.
  import { SearchField } from '@amp/kit'
  import type { SongRow } from '../../lib/library'
  import { call } from '../../lib/engine'
  import { dj } from '../../lib/dj.svelte'

  type Kind = 'smart' | 'playlist' | 'crate'
  interface ListSummary { id: string, name: string, smart: boolean, kind?: Kind }
  const kindOf = (l: ListSummary): Kind => l.kind ?? (l.smart ? 'smart' : 'playlist')
  const KINDS: [Kind, string][] = [['smart', 'Smart'], ['playlist', 'Playlists'], ['crate', 'Crates']]
  const PAGE = 100
  const SAVED = 'amp.dj.source'

  function saved(): { source: string, kind: Kind } {
    try { const v = JSON.parse(localStorage.getItem(SAVED) ?? '{}'); return { source: typeof v.source === 'string' ? v.source : 'fits', kind: ['smart', 'playlist', 'crate'].includes(v.kind) ? v.kind : 'smart' } }
    catch { return { source: 'fits', kind: 'smart' } }
  }
  const start = saved()
  /** 'fits' | 'req' | 'lib' | a playlist id */
  let source = $state(start.source)
  let kind: Kind = $state(start.kind)
  $effect(() => { try { localStorage.setItem(SAVED, JSON.stringify({ source, kind })) } catch { /* private mode */ } })

  let query = $state('')
  let pool: SongRow[] = $state([])
  let poolTotal = $state(0)
  let found: SongRow[] = $state([])
  let listening: string | null = $state(null)
  let timer: ReturnType<typeof setTimeout> | undefined

  async function loadPool(more = false) {
    try {
      const r = await call<{ songs: SongRow[], total: number }>('library', 'songs', { offset: more ? pool.length : 0, limit: more ? PAGE : 400 })
      pool = more ? [...pool, ...r.songs] : r.songs; poolTotal = r.total ?? pool.length
    } catch { if (!more) pool = [] }
  }
  $effect(() => { void loadPool() })

  // Lists for the left column.
  let lists: ListSummary[] = $state([])
  let listsState: 'loading' | 'ready' | 'failed' = $state('loading')
  async function loadLists() {
    listsState = 'loading'
    try { lists = await call<ListSummary[]>('playlists', 'list', {}); listsState = 'ready' } catch { lists = []; listsState = 'failed' }
  }
  $effect(() => { void loadLists() })
  const shownLists = $derived(lists.filter(l => kindOf(l) === kind))
  const chosen = $derived(lists.find(l => l.id === source))

  // The chosen list's songs.
  let listIds: string[] = $state([])
  let listSongs: SongRow[] = $state([])
  let listState: 'idle' | 'loading' | 'ready' | 'failed' = $state('idle')
  let listNote = $state('')
  const blank = (id: string, title: string, artist: string): SongRow =>
    ({ id, title, artist, bpm: null, key: null, energy: null, cues: 0, cues_yours: false, analysis: 'waiting', on: [] })
  async function rowFor(id: string): Promise<SongRow> {
    const hit = pool.find(s => s.id === id)
    if (hit) return hit
    try {
      const s = await call<{ title: string, tags: { artist?: string | null }, preparation?: { bpm?: number | null, key?: string | null } }>('library', 'song', { id })
      return { ...blank(id, s.title, s.tags.artist ?? 'Unknown artist'), bpm: s.preparation?.bpm ?? null, key: s.preparation?.key ?? null }
    } catch { return blank(id, 'Missing song', 'Not in the library any more') }
  }
  async function rowsFor(ids: string[]): Promise<SongRow[]> {
    const out: SongRow[] = new Array(ids.length); let next = 0
    const worker = async () => { while (next < ids.length) { const i = next++; out[i] = await rowFor(ids[i]) } }
    await Promise.all(Array.from({ length: Math.min(8, ids.length) }, worker))
    return out
  }
  let ticket = 0
  async function openList(id: string) {
    const mine = ++ticket
    listIds = []; listSongs = []; listNote = ''; listState = 'loading'
    try {
      const d = await call<{ song_ids: string[] }>('playlists', 'get', { id })
      if (mine !== ticket) return
      listIds = d.song_ids
      const rows = await rowsFor(d.song_ids.slice(0, PAGE))
      if (mine === ticket) { listSongs = rows; listState = 'ready' }
    } catch (e) { if (mine === ticket) { listNote = (e as Error).message || 'Couldn\'t open that list.'; listState = 'failed' } }
  }
  async function moreList() {
    const mine = ticket
    const rows = await rowsFor(listIds.slice(listSongs.length, listSongs.length + PAGE))
    if (mine === ticket) listSongs = [...listSongs, ...rows]
  }
  $effect(() => { const id = source; if (id !== 'fits' && id !== 'req' && id !== 'lib') void openList(id) })
  function pick(id: string) { source = id; query = '' }

  // Search: the whole library searches the engine, a list filters what's loaded.
  $effect(() => {
    const q = query.trim()
    clearTimeout(timer)
    if (!q) { found = []; return }
    if (source === 'fits' || source === 'req') source = 'lib'
    if (source !== 'lib') return
    timer = setTimeout(async () => { try { found = (await call<{ songs: SongRow[] }>('library', 'songs', { query: q, offset: 0, limit: 100 })).songs } catch { found = [] } }, 180)
  })

  // What's playing now: the deck that's live, else A.
  const master = $derived(dj.state ? (['a', 'b'] as const).find(d => dj.state![d].playing) ?? 'a' : 'a')
  const now = $derived(dj.state?.[master].song ? pool.find(s => s.id === dj.state![master].song) : undefined)
  const nowBpm = $derived(dj.state?.[master].bpm ? dj.state![master].bpm! * dj.state![master].rate : now?.bpm ?? null)
  // Camelot: same number, ±1, or the relative major/minor.
  function keyFit(a: string | null, b: string | null): 'yes' | 'near' | 'no' | null {
    const m = (k: string | null) => k?.match(/^(\d{1,2})([AB])$/)
    const x = m(a), y = m(b); if (!x || !y) return null
    const n1 = +x[1], n2 = +y[1], d = Math.min(Math.abs(n1 - n2), 12 - Math.abs(n1 - n2))
    if (d === 0) return 'yes'
    if (d === 1 && x[2] === y[2]) return 'yes'
    return d <= 2 ? 'near' : 'no'
  }
  const fits = $derived.by(() => {
    if (!now) return []
    const onDecks = new Set([dj.state?.a.song, dj.state?.b.song])
    return pool.filter(s => !onDecks.has(s.id) && s.bpm).map(s => {
      const tempo = nowBpm ? ((s.bpm! - nowBpm) / nowBpm) * 100 : 0
      const k = keyFit(now.key, s.key)
      const e = now.energy != null && s.energy != null ? s.energy - now.energy : null
      const score = Math.abs(tempo) * 2 + (k === 'yes' ? 0 : k === 'near' ? 3 : k === 'no' ? 8 : 4) + (e == null ? 2 : Math.abs(e) > 2 ? 4 : 0)
      return { s, tempo, k, e, score }
    }).filter(x => Math.abs(x.tempo) <= 8).sort((a, b) => a.score - b.score).slice(0, 30)
  })
  const fitNote = (f: (typeof fits)[number]) =>
    [f.k === 'yes' ? 'Key ✓' : f.k === 'near' ? 'Key close' : f.k === 'no' ? 'Key clash' : '', Math.abs(f.tempo) < 0.5 ? 'Same tempo' : `${f.tempo > 0 ? '+' : '−'}${Math.abs(f.tempo).toFixed(0)}% tempo`].filter(Boolean).join(' · ')

  const rows = $derived.by((): SongRow[] => {
    const q = query.trim().toLowerCase()
    if (source === 'lib') return q ? found : pool
    if (source === 'fits' || source === 'req') return []
    return q ? listSongs.filter(s => `${s.title} ${s.artist}`.toLowerCase().includes(q)) : listSongs
  })
  const total = $derived(source === 'lib' ? (query.trim() ? found.length : poolTotal) : source === 'fits' ? fits.length : source === 'req' ? dj.requests.length : listIds.length)
  const heading = $derived(source === 'fits' ? 'Fits next' : source === 'req' ? 'Requests' : source === 'lib' ? 'Whole library' : chosen?.name ?? 'List')

  // Row preview (issue 360): one at a time, on the headphones output, with its own little timer.
  let since = $state(0)
  let tick = $state(0)
  let pvTimer: ReturnType<typeof setInterval> | undefined
  async function preview(id: string) {
    clearInterval(pvTimer)
    if (listening === id) { await call('dj', 'stop_preview').catch(() => {}); listening = null; return }
    if (await dj.act('dj', 'preview', { song: id }, 'Couldn\'t play that on the headphones.')) {
      listening = id; since = Date.now(); tick = 0
      pvTimer = setInterval(() => { tick = Math.floor((Date.now() - since) / 1000) }, 500)
    }
  }
  $effect(() => () => clearInterval(pvTimer))
  const mmss = (n: number) => `${Math.floor(n / 60)}:${String(n % 60).padStart(2, '0')}`
  const aiOn = $derived(dj.prefs.playlist === source)
  async function useForAi() {
    if (!chosen) return
    dj.selectSource(chosen)
    if (dj.plan?.running) await dj.startAi(source, dj.prefs.style)
    else dj.say(`DJ⚡Ai will mix from ${heading}.`)
  }
  const requests = $derived(dj.requests)
  const title = (id: string) => dj.songs[id]?.title ?? pool.find(s => s.id === id)?.title ?? '…'
  const artist = (id: string) => dj.songs[id]?.artist ?? pool.find(s => s.id === id)?.artist ?? ''
  const bpm = (s: SongRow) => (s.bpm ? Math.round(s.bpm) : '–')
</script>

<section class="browser" aria-label="Songs">
  <nav class="src" aria-label="Song sources">
    <button class="item" class:on={source === 'fits'} aria-current={source === 'fits' || undefined} onclick={() => pick('fits')}><span>Fits next</span></button>
    <button class="item" class:on={source === 'req'} aria-current={source === 'req' || undefined} onclick={() => pick('req')}><span>Requests</span>{#if requests.length}<em>{requests.length}</em>{/if}</button>
    <button class="item" class:on={source === 'lib'} aria-current={source === 'lib' || undefined} onclick={() => pick('lib')}><span>Whole library</span>{#if poolTotal}<em>{poolTotal}</em>{/if}</button>
    <div class="kinds" role="radiogroup" aria-label="Kind of list">
      {#each KINDS as [k, label]}<button role="radio" aria-checked={kind === k} class:on={kind === k} onclick={() => (kind = k)}>{label}</button>{/each}
    </div>
    <div class="lists">
      {#if listsState === 'loading'}<p class="dim">Loading…</p>
      {:else if listsState === 'failed'}<p class="dim">Couldn't load your lists. <button class="link" onclick={loadLists}>Try again</button></p>
      {:else if !shownLists.length}<p class="dim">No {kind === 'smart' ? 'smart playlists' : kind === 'crate' ? 'crates' : 'playlists'} yet.</p>
      {:else}
        {#each shownLists as l (l.id)}
          <button class="item" class:on={source === l.id} aria-current={source === l.id || undefined} onclick={() => pick(l.id)}>
            <span title={l.name}>{l.name}</span>{#if dj.prefs.playlist === l.id}<em class="ai" title="DJ⚡Ai mixes from this">AI</em>{/if}
          </button>
        {/each}
      {/if}
    </div>
  </nav>

  <div class="pane">
    <div class="bar">
      <div class="find"><SearchField bind:value={query} placeholder={source === 'lib' || source === 'fits' || source === 'req' ? 'Search your library…' : `Search ${heading}…`} label="Find a song" /></div>
      <span class="count">{heading} · {total} song{total === 1 ? '' : 's'}</span>
      {#if chosen}
        <button class="amp-btn small" class:primary={!aiOn} disabled={aiOn} onclick={useForAi}>{aiOn ? 'DJ⚡Ai mixes from this' : 'Use for DJ⚡Ai'}</button>
        <a class="amp-btn small" href="#/library/playlists">Edit list</a>
      {/if}
    </div>

    {#if source === 'req'}
      {#if !requests.length}<p class="empty">No requests. Guests send them from Remote.</p>
      {:else}
        <div class="table">
          <div class="row head req"><span>Title</span><span>Artist</span><span>From</span><span></span></div>
          <ul>
            {#each requests as r (r.id)}
              <li class="row req">
                <b title={title(r.song)}>{title(r.song)}</b><span class="soft">{artist(r.song)}</span><span class="soft">{r.from}</span>
                <span class="acts">
                  <button class="txt" onclick={() => dj.request('play_next', r.id)}>Play next</button>
                  <button class="txt" onclick={() => dj.request('mix_now', r.id)}>Mix now</button>
                  <button class="ld x" onclick={() => dj.request('remove_request', r.id)} aria-label="Remove request">✕</button>
                </span>
              </li>
            {/each}
          </ul>
        </div>
      {/if}
    {:else if source === 'fits'}
      {#if !now}<p class="empty">Play a song on a deck to see what mixes well after it.</p>
      {:else if !fits.length}<p class="empty">Nothing in your library is close in tempo yet. Analysed songs show up here.</p>
      {:else}
        <div class="table">
          <div class="row head"><span>Title</span><span>Artist</span><span>BPM</span><span>Key</span><span>Energy</span><span>Fit</span><span>Load</span></div>
          <ul>{#each fits as f (f.s.id)}{@render line(f.s, fitNote(f), f.k === 'no' || Math.abs(f.tempo) >= 3)}{/each}</ul>
        </div>
      {/if}
    {:else if source !== 'lib' && listState === 'loading'}<p class="empty">Opening {heading}…</p>
    {:else if source !== 'lib' && listState === 'failed'}<p class="empty">{listNote} <button class="link" onclick={() => openList(source)}>Try again</button></p>
    {:else if source !== 'lib' && !chosen && listsState === 'ready'}<p class="empty">That list isn't here any more. Pick another on the left.</p>
    {:else if !rows.length}
      <p class="empty">{query.trim() ? `No songs match “${query}”.` : source === 'lib' ? 'Your library is empty. Add music in Library first.' : 'This list is empty.'}</p>
    {:else}
      <div class="table">
        <div class="row head"><span>Title</span><span>Artist</span><span>BPM</span><span>Key</span><span>Energy</span><span>Status</span><span>Load</span></div>
        <ul>{#each rows as s (s.id)}{@render line(s, s.analysis === 'waiting' || s.analysis === 'running' ? 'Analysing' : s.bpm ? 'Ready' : '', false)}{/each}</ul>
        {#if source === 'lib' && !query.trim() && pool.length < poolTotal}<button class="amp-btn small more" onclick={() => loadPool(true)}>Show more ({poolTotal - pool.length} left)</button>
        {:else if source !== 'lib' && !query.trim() && listSongs.length < listIds.length}<button class="amp-btn small more" onclick={moreList}>Show more ({listIds.length - listSongs.length} left)</button>{/if}
      </div>
    {/if}
  </div>
</section>

{#snippet line(s: SongRow, status: string, warn: boolean)}
  <li class="row" class:cued={dj.state?.a.song === s.id || dj.state?.b.song === s.id}>
    <b title={s.title}>{s.title}</b>
    <span class="soft" title={s.artist}>{s.artist || 'Unknown artist'}</span>
    <span class="num">{bpm(s)}</span>
    <span class="num">{s.key ?? '–'}</span>
    <span class="num"><Energy5 value={s.energy} /></span>
    <span class="status" class:warn>{status}</span>
    <span class="acts">
      <span class="mini" class:on={listening === s.id}>
        <button class="pp" onclick={() => preview(s.id)} aria-label="{listening === s.id ? 'Stop preview of' : 'Preview'} {s.title} on headphones" title="Preview on headphones">{listening === s.id ? '■' : '▶'}</button>
        <span class="mbar" aria-hidden="true"><span style:width="{listening === s.id ? Math.min(100, (tick / 30) * 100) : 0}%"></span></span>
        <span class="mt">{listening === s.id ? mmss(tick) : 'Preview'}</span>
      </span>
      <button class="ld a" onclick={() => dj.load_('a', s.id)} aria-label="Load {s.title} on deck A">A</button>
      <button class="ld b" onclick={() => dj.load_('b', s.id)} aria-label="Load {s.title} on deck B">B</button>
      {#if dj.prefs.view === 'pro'}<select class="ld36" aria-label="Load {s.title} on deck 3 to 6" onchange={e => { const n = +e.currentTarget.value; e.currentTarget.value = ''; if (n) void dj.loadSide(n, s.id) }}>
        <option value="">3–6 ▾</option>{#each [3, 4, 5, 6] as n}<option value={n}>Deck {n}</option>{/each}</select>{/if}
    </span>
  </li>
{/snippet}

<style>
  .ld36 { height: 28px; border-radius: 7px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); color: var(--amp-text); font: 700 11px var(--amp-font); padding: 0 4px; }
  .mini { display: inline-flex; align-items: center; gap: 6px; width: 132px; height: 30px; padding: 0 8px 0 3px; border-radius: 999px; border: 1px solid var(--amp-border); background: var(--amp-raised-low); }
  .mini.on { border-color: var(--amp-accent); }
  .pp { width: 24px; height: 24px; border-radius: 50%; border: 0; background: var(--amp-text); color: var(--amp-on-text); font-size: 10px; cursor: pointer; flex: none; }
  .mini.on .pp { background: var(--amp-accent); color: var(--amp-on-accent); }
  .mbar { flex: 1; height: 3px; border-radius: 2px; background: var(--amp-raised); overflow: hidden; }
  .mbar span { display: block; height: 100%; background: var(--amp-accent); transition: width .5s linear; }
  .mt { font-size: 11px; color: var(--amp-text-muted); font-variant-numeric: tabular-nums; min-width: 40px; text-align: right; }
  .browser { display: flex; gap: 14px; padding: 14px 24px 20px; background: color-mix(in srgb, var(--amp-panel) 70%, transparent); border-top: 1px solid var(--amp-line); min-height: 280px; max-height: 46vh; box-sizing: border-box; }
  .src { flex: 0 0 230px; display: flex; flex-direction: column; gap: 4px; min-height: 0; }
  .item { display: flex; align-items: center; gap: 8px; height: 34px; padding: 0 10px; border: 1px solid transparent; border-radius: 8px; background: transparent; color: var(--amp-text-soft); font: inherit; font-size: 14px; font-weight: 600; text-align: left; cursor: pointer; }
  .item span { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .item em { font-style: normal; font-size: 12px; color: var(--amp-text-dim); }
  .item em.ai { color: var(--amp-accent); font-weight: 800; }
  .item:hover { background: var(--amp-raised-low); color: var(--amp-text); }
  .item.on { background: var(--amp-selected); color: var(--amp-text); border-color: var(--amp-accent); }
  .kinds { display: flex; gap: 4px; margin: 8px 0 4px; }
  .kinds button { flex: 1; height: 28px; padding: 0 6px; border-radius: 6px; border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text-soft); font: inherit; font-size: 12px; font-weight: 700; cursor: pointer; }
  .kinds button.on { background: var(--amp-text); color: var(--amp-bg-deep, var(--amp-bg)); border-color: var(--amp-text); }
  .lists { display: flex; flex-direction: column; gap: 2px; overflow-y: auto; min-height: 0; }
  .pane { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 8px; min-height: 0; }
  .bar { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .find { flex: 1 1 260px; max-width: 420px; }
  .count { font-size: 13px; color: var(--amp-text-dim); margin-right: auto; }
  .table { display: flex; flex-direction: column; min-height: 0; flex: 1; }
  .table ul { list-style: none; margin: 0; padding: 0; overflow-y: auto; min-height: 0; flex: 1; }
  .row { display: grid; grid-template-columns: minmax(0, 2.4fr) minmax(0, 1.6fr) 52px 44px 56px minmax(60px, .7fr) 270px; gap: 10px; align-items: center; height: 36px; padding: 0 8px; border-radius: 6px; font-size: 13px; }
  .row.req { grid-template-columns: minmax(0, 2.4fr) minmax(0, 1.6fr) minmax(0, 1fr) 220px; }
  .row:not(.head):hover { background: var(--amp-raised-low); }
  .row.cued { background: color-mix(in srgb, var(--amp-accent) 10%, transparent); }
  .head { height: 26px; font-size: 11px; font-weight: 700; letter-spacing: .04em; text-transform: uppercase; color: var(--amp-text-dim); }
  .row b, .row .soft { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .soft { color: var(--amp-text-soft); }
  .num { font-variant-numeric: tabular-nums; color: var(--amp-text-soft); }
  .status { font-size: 12px; color: var(--amp-ok, var(--amp-accent-green)); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .status.warn { color: var(--amp-warn-soft); }
  .acts { display: flex; gap: 4px; justify-content: flex-end; }
  .acts button { height: 26px; border-radius: 6px; font: inherit; font-size: 12px; font-weight: 800; cursor: pointer; }
  .pv { width: 30px; padding: 0; border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text-soft); display: grid; place-items: center; }
  .pv svg { width: 15px; height: 15px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
  .pv.on { border-color: var(--amp-accent); color: var(--amp-accent); }
  .ld { width: 36px; border: 1px solid; background: transparent; }
  .ld.a { border-color: var(--amp-deck-a); color: var(--amp-deck-a); }
  .ld.a:hover { background: var(--amp-deck-a); color: var(--amp-on-deck-a); }
  .ld.b { border-color: var(--amp-deck-b); color: var(--amp-deck-b); }
  .ld.b:hover { background: var(--amp-deck-b); color: var(--amp-on-deck-b); }
  .ld.x { border-color: var(--amp-border); color: var(--amp-text-soft); width: 30px; }
  .txt { padding: 0 10px; border: 1px solid var(--amp-border); background: transparent; color: var(--amp-text); }
  .more { align-self: flex-start; margin-top: 6px; }
  .empty, .dim { margin: 6px 2px; font-size: 13px; color: var(--amp-text-dim); }
  .link { border: 0; background: none; padding: 0; color: var(--amp-accent); font: inherit; text-decoration: underline; cursor: pointer; }
  @media (max-width: 900px) {
    .browser { flex-direction: column; max-height: none; }
    .src { flex: none; }
    .lists { max-height: 160px; }
    .row { grid-template-columns: minmax(0, 1fr) 44px 40px 210px; }
    .row > :nth-child(2), .row > :nth-child(5), .row > :nth-child(6) { display: none; }
    .row.req { grid-template-columns: minmax(0, 1fr) 200px; }
    .row.req > :nth-child(2), .row.req > :nth-child(3) { display: none; }
  }
</style>
