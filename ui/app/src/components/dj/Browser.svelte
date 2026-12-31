<script lang="ts">
  import Energy5 from '../library/Energy5.svelte'
  import SongArt from '../library/SongArt.svelte'
  // The song browser under the decks, laid out like the DJ mockup: sources on the left
  // (Fits next, Requests, the whole library, then your smart playlists, playlists or crates),
  // and the chosen source's songs on the right as a compact table with Preview and load to A or B.
  import SongEditor from '../SongEditor.svelte'
  import { SearchField, Menu } from '@amp/kit'
  import type { SongRow } from '../../lib/library'
  import { call } from '../../lib/engine'
  import { dj, time } from '../../lib/dj.svelte'

  type Kind = 'smart' | 'playlist' | 'crate'
  import { djSourcePage, djSourceRows, type DjSource as ListSummary } from '../../lib/djSources'
  const kindOf = (l: ListSummary): Kind => l.smart ? 'smart' : l.kind ?? 'playlist'
  // compact: the phone list under the mix (issue 360 phone mockup): Fits next or Requests.
  let { compact = false, lists, listsState, retry }: {
    compact?: boolean, lists: ListSummary[], listsState: 'loading' | 'ready' | 'failed', retry: () => void
  } = $props()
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

  let menu = $state<{anchor:HTMLElement,song:SongRow}>()
  let editing = $state<SongRow>()
  let editor = $state<SongEditor>()
  function songActions(song:SongRow){
    return [{label:'Edit song',onselect:()=>choose(song)}]
  }
  function choose(song?:SongRow){
    if(editor && !editor.canClose())return
    editing=song
  }
  async function refreshSong(id:string){
    const [updated]=await djSourceRows<SongRow>([id])
    if(!updated)return
    for(const rows of [pool,found,listSongs])for(const row of rows)if(row.id===id)Object.assign(row,updated)
  }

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

  // Issue 360 mockup: Playlists holds smart and ordinary playlists; Crates its own.
  const shownLists = $derived(lists.filter(l => kind === 'crate' ? kindOf(l) === 'crate' : kindOf(l) !== 'crate'))
  let openKind = $state(false)
  const chosen = $derived(lists.find(l => l.id === source))

  // The chosen list's songs.
  let listSongs: SongRow[] = $state([])
  let listTotal = $state(0)
  let listOffset = $state(0)
  let listState: 'idle' | 'loading' | 'ready' | 'failed' = $state('idle')
  let listNote = $state('')
  let ticket = 0
  async function openList(list: ListSummary, offset = 0) {
    const mine = ++ticket
    if (!offset) { listSongs = []; listOffset = 0; listTotal = 0 }
    listNote = ''; listState = 'loading'
    try {
      const page = await djSourcePage(list, offset, PAGE)
      if (mine !== ticket) return
      const rows = await djSourceRows<SongRow>(page.song_ids)
      if (mine !== ticket) return
      listSongs = offset ? [...listSongs, ...rows] : rows
      listTotal = page.total
      listOffset = page.next_offset > offset ? page.next_offset : page.total
      listState = 'ready'
    } catch (e) {
      if (mine === ticket) { listNote = (e as Error).message || "Couldn't open that list."; listState = 'failed' }
    } finally {
      if (mine === ticket && dj.manualSource?.id === list.id) {
        dj.warming = false
        dj.manualSource = null
      }
    }
  }
  $effect(() => {
    const request = dj.manualSource
    if (compact || !request) return
    source = request.id
    query = ''
    if (listsState !== 'loading' && !lists.some(list => list.id === request.id)) {
      dj.say('This list is unavailable on this device.')
      dj.warming = false
      dj.manualSource = null
    }
  })
  $effect(() => {
    if (chosen && !compact) void openList(chosen)
    return () => { ticket++ }
  })
  function pick(id: string) {
    if (dj.manualSource && dj.manualSource.id !== id) { dj.manualSource = null; dj.warming = false }
    source = id
    query = ''
  }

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
  const total = $derived(source === 'lib' ? (query.trim() ? found.length : poolTotal) : source === 'fits' ? fits.length : source === 'req' ? dj.requests.length : listTotal)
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
  const aiOn = $derived(dj.auto && dj.prefs.playlist === source)
  async function useForAi() {
    if (!chosen) return
    if (dj.auto) {
      dj.selectSource(chosen)
      await dj.startAi(source, dj.prefs.style)
      return
    }
    try {
      await dj.openAi(source, kindOf(chosen), dj.prefs.style, chosen.owner ? { owner: chosen.owner, name: chosen.name } : null)
    } catch (e) { dj.say((e as Error).message) }
  }
  const requests = $derived(dj.requests)
  const title = (id: string) => dj.songs[id]?.title ?? pool.find(s => s.id === id)?.title ?? '…'
  const artist = (id: string) => dj.songs[id]?.artist ?? pool.find(s => s.id === id)?.artist ?? ''
  const bpm = (s: SongRow) => (s.bpm ? Math.round(s.bpm) : '–')
  // Fit with the song playing now, 0 to 100 (same scoring as Fits next).
  function fitPct(s: SongRow): number | null {
    if (!now || !s.bpm || !nowBpm) return null
    const tempo = ((s.bpm - nowBpm) / nowBpm) * 100
    const k = keyFit(now.key, s.key)
    const e = now.energy != null && s.energy != null ? s.energy - now.energy : null
    const score = Math.abs(tempo) * 2 + (k === 'yes' ? 0 : k === 'near' ? 3 : k === 'no' ? 8 : 4) + (e == null ? 2 : Math.abs(e) > 2 ? 4 : 0)
    return Math.max(0, Math.min(100, Math.round(100 - score * 2.5)))
  }
  const fitTone = (n: number) => n >= 80 ? 'var(--amp-ok)' : n >= 55 ? 'var(--amp-warn)' : 'var(--amp-danger)'
  let skipping = $state(false)
  async function skipPlanned(index: number, song: string) {
    if (skipping) return
    skipping = true
    try { await dj.skipNext(index, song) }
    finally { skipping = false }
  }
</script>

{#if dj.auto && dj.plan?.next?.length}
  <details class="set-review" open>
    <summary>Upcoming mix · {dj.plan.next.length}</summary>
    <div class="set-list">
      {#each dj.plan.next as step, index}
        {@const deck = step.deck?.toUpperCase() ?? ''}
        {@const trick = step.handoff ?? (step.safe_mode ? 'Safe fade' : 'Crossfade')}
        <div class="urow">
          <span class="deck-mark" class:b={deck === 'B'}>{deck || index + 1}</span>
          <span class="ut">
            <b>{title(step.song)}</b>
            <small>Out {time(step.at_seconds)} → In {time(step.cue_seconds)}</small>
            <small>{trick} · {Math.round(step.duration * 10) / 10}s{index > 0 ? ' · Planned' : ''}{step.request ? ' · Request' : ''}</small>
          </span>
          {#if deck || index === 0}
            <button class="lb" aria-label={`Skip ${title(step.song)} in upcoming mix`} disabled={skipping || dj.plan?.hold}
              onclick={() => skipPlanned(index, step.song)}>Skip</button>
          {/if}
        </div>
      {/each}
    </div>
  </details>
{/if}

{#if compact}
<section class="upnext" aria-label="Up next">
  <div class="uhead"><b>{source === 'req' ? 'REQUESTS' : 'FITS NEXT'}</b>
    <button class="ulink" onclick={() => pick(source === 'req' ? 'fits' : 'req')}>{source === 'req' ? 'Fits next ›' : `Requests · ${requests.length} ›`}</button></div>
  {#if source === 'req'}
    {#each requests as r (r.id)}
      <div class="urow"><span class="ut"><b>{title(r.song)}</b><small>{artist(r.song)} · {r.from}</small></span>
        <button class="lb" onclick={() => dj.request('play_next', r.id)}>Next</button><button class="lb" onclick={() => dj.request('mix_now', r.id)}>Mix</button></div>
    {:else}<p class="empty">No requests. Guests send them from Remote.</p>{/each}
  {:else if !now}<p class="empty">Play a song on a deck to see what mixes well after it.</p>
  {:else}
    {#each fits.slice(0, 8) as f (f.s.id)}
      {@const fit = fitPct(f.s)}
      <div class="urow">
        <SongArt id={f.s.id} title={f.s.title} art={f.s.art} size={38} />
        <span class="ut"><b>{f.s.title}</b><small>{f.s.artist || 'Unknown artist'} · {bpm(f.s)} · {f.s.key ?? '–'}{#if fit != null} · <em style:color={fitTone(fit)}>{fit}%</em>{/if}</small></span>
        <button class="upp" class:on={listening === f.s.id} onclick={() => preview(f.s.id)} aria-label={listening === f.s.id ? 'Pause preview' : 'Play preview'}>{listening === f.s.id ? '❚❚' : '▶'}</button>
        <button class="ld big a" onclick={() => dj.load_('a', f.s.id)} aria-label="Load on deck A">A</button>
        <button class="ld big b" onclick={() => dj.load_('b', f.s.id)} aria-label="Load on deck B">B</button>
      </div>
    {:else}<p class="empty">Nothing in your library is close in tempo yet.</p>{/each}
  {/if}
</section>
{:else}
{#if menu}
  {@const song=menu.song}
  <Menu anchor={menu.anchor} title={song.title} items={songActions(song)} onclose={()=>menu=undefined}/>
{/if}
{#if editing}
  {@const song=editing}
  <aside class="song-side" aria-label="Edit DJ song">
    <div class="song-head"><strong>{song.title}</strong><button class="amp-btn small" aria-label="Close song editor" onclick={()=>choose()}>×</button></div>
    {#key song.id}
      <SongEditor bind:this={editor} row={song} more={()=>[]} saved={()=>refreshSong(song.id)}
        retry={async()=>{await call('genius','analyze',{ids:[song.id],priority:'recent'})}}/>
    {/key}
  </aside>
{/if}
<section class="browser" aria-label="Song browser">
  <nav class="src" aria-label="Song sources">
    <button class="item" class:on={source === 'fits'} aria-current={source === 'fits' || undefined} onclick={() => pick('fits')}><span>Fits next</span></button>
    <button class="item" class:on={source === 'req'} aria-current={source === 'req' || undefined} onclick={() => pick('req')}><span>Requests</span>{#if requests.length}<em>{requests.length}</em>{/if}</button>
    <button class="item" class:on={source === 'lib'} aria-current={source === 'lib' || undefined} onclick={() => pick('lib')}><span>Whole library</span></button>
    {#each [['playlist', 'Playlists'], ['crate', 'Crates']] as const as [k, label]}
      <button class="item" aria-expanded={openKind && (kind === k || (k === 'playlist' && kind === 'smart'))} onclick={() => { const same = kind === k || (k === 'playlist' && kind === 'smart'); kind = k; openKind = !(same && openKind) }}><span>{label}</span></button>
      {#if openKind && (kind === k || (k === 'playlist' && kind === 'smart'))}
        <div class="lists">
          {#if listsState === 'loading'}<p class="dim">Loading…</p>
          {:else if listsState === 'failed'}<p class="dim">Couldn't load. <button class="link" onclick={retry}>Try again</button></p>
          {:else if !shownLists.length}<p class="dim">No {k === 'crate' ? 'crates' : 'playlists'} yet.</p>
          {:else}
            {#each shownLists as l (l.id)}
              <button class="item sub" class:on={source === l.id} aria-current={source === l.id || undefined} onclick={() => pick(l.id)}>
                <span title={l.name}>{l.name}</span>{#if dj.auto && dj.prefs.playlist === l.id}<em class="ai" title="DJ⚡Ai mixes from this">AI</em>{/if}
              </button>
            {/each}
          {/if}
        </div>
      {/if}
    {/each}
  </nav>

  <div class="pane">
    {#if source !== 'fits' && source !== 'req'}
      <div class="bar">
        <div class="find"><SearchField bind:value={query} placeholder={source === 'lib' ? 'Search your library…' : `Search ${heading}…`} label="Find a song" /></div>
        <span class="count">{heading} · {total} song{total === 1 ? '' : 's'}</span>
        {#if chosen}
          <button class="amp-btn small" class:primary={!aiOn} disabled={aiOn} onclick={useForAi}>{aiOn ? 'DJ⚡Ai mixes from this' : 'Use for DJ⚡Ai'}</button>
        {/if}
      </div>
    {/if}
    {#if source === 'req'}
      {#if !requests.length}<p class="empty">No requests. Guests send them from Remote.</p>
      {:else}
        <div class="row head req"><span>Title</span><span>Artist</span><span>From</span><span></span></div>
        {#each requests as r (r.id)}
          <div class="row req">
            <b title={title(r.song)}>{title(r.song)}</b><span class="soft">{artist(r.song)}</span><span class="soft">{r.from}</span>
            <span class="acts">
              <button class="lb" onclick={() => dj.request('play_next', r.id)}>Play next</button>
              <button class="lb" onclick={() => dj.request('mix_now', r.id)}>Mix now</button>
              <button class="lb" onclick={() => dj.request('remove_request', r.id)} aria-label="Remove request">✕</button>
            </span>
          </div>
        {/each}
      {/if}
    {:else if source === 'fits' && !now}<p class="empty">Play a song on a deck to see what mixes well after it.</p>
    {:else if source === 'fits' && !fits.length}<p class="empty">Nothing in your library is close in tempo yet. Analysed songs show up here.</p>
    {:else if source !== 'lib' && source !== 'fits' && listState === 'loading'}<p class="empty">Opening {heading}…</p>
    {:else if source !== 'lib' && source !== 'fits' && listState === 'failed'}<p class="empty">{listNote} <button class="link" onclick={() => chosen && openList(chosen)}>Try again</button></p>
    {:else if source !== 'lib' && source !== 'fits' && !chosen && listsState === 'ready'}<p class="empty">That list isn't here any more. Pick another on the left.</p>
    {:else if chosen && !rows.length && listOffset < listTotal}
      <button class="amp-btn small more" onclick={() => chosen && openList(chosen, listOffset)}>Show more ({listTotal - listOffset} left)</button>
    {:else if source !== 'fits' && !rows.length}
      <p class="empty">{query.trim() ? `No songs match “${query}”.` : source === 'lib' ? 'Your library is empty. Add music in Library first.' : 'This list is empty.'}</p>
    {:else}
      <div class="row head" class:pro={dj.prefs.view === 'pro'}><span></span><span>Title</span><span>Artist</span><span>BPM</span><span>Key</span><span>Energy</span><span>Fit</span><span>{dj.prefs.view === 'pro' ? 'Load to deck' : 'Load'}</span><span>Preview</span><span></span></div>
      {#if source === 'fits'}{#each fits as f (f.s.id)}{@render line(f.s, fitNote(f))}{/each}
      {:else}{#each rows as s, i (`${i}:${s.id}`)}{@render line(s, '')}{/each}{/if}
      {#if source === 'lib' && !query.trim() && pool.length < poolTotal}<button class="amp-btn small more" onclick={() => loadPool(true)}>Show more ({poolTotal - pool.length} left)</button>
      {:else if source !== 'lib' && source !== 'fits' && !query.trim() && listOffset < listTotal}<button class="amp-btn small more" onclick={() => chosen && openList(chosen, listOffset)}>Show more ({listTotal - listOffset} left)</button>{/if}
    {/if}
  </div>
</section>

{/if}

{#snippet line(s: SongRow, note: string)}
  {@const fit = fitPct(s)}
  <div class="row" class:pro={dj.prefs.view === 'pro'} class:cued={dj.state?.a.song === s.id || dj.state?.b.song === s.id}>
    <SongArt id={s.id} title={s.title} art={s.art} size={28} />
    <b><button class="song-menu" title={s.title} aria-haspopup="menu" onclick={e=>menu={anchor:e.currentTarget,song:s}} oncontextmenu={e=>{e.preventDefault();menu={anchor:e.currentTarget,song:s}}}>{s.title} ⋯</button></b>
    <span class="soft" title={s.artist}>{s.artist || 'Unknown artist'}</span>
    <span>{bpm(s)}</span>
    <span>{s.key ?? '–'}</span>
    <span><Energy5 value={s.energy} /></span>
    <span class="fit" title={note || undefined} style:color={fit == null ? 'var(--amp-text-3)' : fitTone(fit)}>{fit == null ? '–' : `${fit}%`}</span>
    <span class="acts">
      <button class="ld a" onclick={() => dj.load_('a', s.id)} aria-label="Load {s.title} on deck A">A</button>
      <button class="ld b" onclick={() => dj.load_('b', s.id)} aria-label="Load {s.title} on deck B">B</button>
      {#if dj.prefs.view === 'pro'}<label class="lb36"><select aria-label="Load on deck 3, 4, 5 or 6" onchange={e => { const n = +e.currentTarget.value; e.currentTarget.value = ''; if (n) void dj.loadSide(n, s.id) }}>
        <option value="">3–6 ▾</option>{#each [3, 4, 5, 6] as n}<option value={n}>Deck {n}</option>{/each}</select></label>{/if}
    </span>
    <span class="pv" class:on={listening === s.id}>
      <button class="pp" onclick={() => preview(s.id)} aria-label={listening === s.id ? 'Pause preview' : 'Play preview'}>{listening === s.id ? '❚❚' : '▶'}</button>
      <span class="mbar" aria-hidden="true"><span style:width="{listening === s.id ? Math.min(100, (tick / 30) * 100) : 0}%"></span></span>
      <span class="mt">{listening === s.id ? mmss(tick) : '0:30'}</span>
    </span>
    <span class="hp" class:on={listening === s.id} title="Previews play on your headphones output" aria-hidden="true">
      <svg viewBox="0 0 24 24"><path d="M4 15v-3a8 8 0 0 1 16 0v3M4 15h3v5H5a1 1 0 0 1-1-1zM20 15h-3v5h2a1 1 0 0 0 1-1z" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" /></svg>
    </span>
  </div>
{/snippet}

<style>
  .song-menu{background:none;color:inherit;border:0;width:100%;padding:6px 0;text-align:left;font:inherit;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;cursor:pointer}
  .song-menu:hover{color:var(--amp-accent)}
  .song-side{position:fixed;right:12px;top:70px;bottom:calc(90px + env(safe-area-inset-bottom));width:min(440px,92vw);overflow:auto;z-index:55;padding:16px;background:var(--amp-panel);border:1px solid var(--amp-line);border-radius:16px;box-shadow:0 15px 45px var(--amp-scrim)}
  .song-head{display:flex;align-items:center;justify-content:space-between;gap:8px;overflow-wrap:anywhere}
  .song-head strong{min-width:0}

  .set-review { background: var(--amp-panel); border: 1px solid var(--amp-line); border-radius: 14px; padding: 0 12px; margin-bottom: 10px; }
  .set-review summary { cursor: pointer; padding: 12px 0; font-size: 14px; font-weight: 700; }
  .set-list { max-height: 30vh; overflow-y: auto; }
  .deck-mark { color: var(--amp-accent); font-weight: 800; width: 24px; text-align: center; }
  .deck-mark.b { color: var(--amp-deck-b); }
  .set-list button { min-height: 44px; }
  /* Issue 360 DJ mockup: the song browser card under the decks. */
  .upnext { display: flex; flex-direction: column; gap: 4px; }
  .uhead { display: flex; align-items: center; gap: 8px; }
  .uhead b { font-size: 12px; letter-spacing: 1.2px; color: var(--amp-text-muted); margin-right: auto; }
  .ulink { border: 0; background: none; padding: 0; font: inherit; font-size: 13px; color: var(--amp-accent-soft, var(--amp-accent)); cursor: pointer; }
  .urow { display: flex; align-items: center; gap: 10px; padding: 7px 0; border-bottom: 1px solid var(--amp-raised-low); }
  .ut { flex: 1; display: flex; flex-direction: column; min-width: 0; }
  .ut b { font-size: 14px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ut small { font-size: 12px; color: var(--amp-text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .ut em { font-style: normal; font-weight: 700; }
  .upp { width: 32px; height: 32px; border-radius: 50%; border: 0; background: var(--amp-raised); color: var(--amp-text); font-size: 11px; font-weight: 800; flex: none; cursor: pointer; padding: 0; }
  .upp.on { background: var(--amp-accent); color: var(--amp-on-accent); }
  .ld.big { width: 32px; height: 32px; border-radius: 7px; flex: none; }
  .browser { display: flex; border-radius: 16px; border: 1px solid var(--amp-line); background: var(--amp-panel); overflow: hidden; min-height: 180px; max-height: 46vh; }
  .src { flex: 0 0 160px; padding: 8px; display: flex; flex-direction: column; gap: 2px; border-right: 1px solid var(--amp-line); overflow: auto; box-sizing: border-box; }
  .item { display: flex; align-items: center; padding: 7px 10px; border-radius: 8px; border: 0; background: transparent; color: var(--amp-text-soft); font: inherit; font-size: 13px; font-weight: 600; text-align: left; cursor: pointer; }
  .item span { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .item em { font-style: normal; font-weight: 800; color: var(--amp-accent); }
  .item.on { background: var(--amp-selected); color: var(--amp-accent); }
  .item:not(.on):hover { background: var(--amp-raised-low); }
  .item.sub { padding-left: 18px; font-size: 12px; }
  .lists { display: flex; flex-direction: column; gap: 2px; }
  .dim { margin: 4px 10px; font-size: 12px; color: var(--amp-text-3); }
  .pane { flex: 1; min-width: 0; overflow: auto; }
  .bar { display: flex; align-items: center; gap: 10px; padding: 8px 14px; border-bottom: 1px solid var(--amp-line); }
  .find { flex: 0 1 320px; }
  .count { font-size: 12px; color: var(--amp-text-muted); }
  .row { display: grid; grid-template-columns: 30px minmax(150px, 2fr) minmax(100px, 1.2fr) 44px 40px 80px 50px 70px 150px 30px; gap: 10px; align-items: center; padding: 6px 14px; font-size: 13px; border-bottom: 1px solid var(--amp-raised-low); min-width: 820px; }
  .row.pro { grid-template-columns: 30px minmax(150px, 2fr) minmax(100px, 1.2fr) 44px 40px 80px 50px 130px 150px 30px; min-width: 880px; }
  .row.req { grid-template-columns: minmax(150px, 2fr) minmax(100px, 1.2fr) minmax(80px, 1fr) auto; min-width: 0; }
  .row.head { padding: 8px 14px; font-size: 12px; color: var(--amp-text-muted); border-bottom: 1px solid var(--amp-line); }
  .row b { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .row.cued b { color: var(--amp-accent); }
  .soft { color: var(--amp-text-2); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .fit { font-weight: 700; }
  .acts { display: flex; gap: 4px; }
  .ld { width: 28px; height: 26px; border-radius: 6px; border: 0; color: var(--amp-on-accent); font: inherit; font-weight: 800; cursor: pointer; padding: 0; }
  .ld.a { background: var(--amp-deck-a); }
  .ld.b { background: var(--amp-deck-b); }
  .lb, .lb36 select { height: 26px; padding: 0 8px; border-radius: 6px; border: 1px solid var(--amp-edge); background: transparent; color: var(--amp-text); font: inherit; font-size: 12px; font-weight: 700; cursor: pointer; }
  .lb36 select { appearance: none; }
  .lb36 select option { background: var(--amp-panel); }
  .pv { display: flex; align-items: center; gap: 6px; }
  .pp { width: 26px; height: 26px; border-radius: 50%; border: 0; background: var(--amp-raised); color: var(--amp-text); font-size: 10px; font-weight: 800; flex: none; cursor: pointer; padding: 0; }
  .pv.on .pp { background: var(--amp-accent); color: var(--amp-on-accent); }
  .mbar { flex: 1; height: 4px; border-radius: 2px; background: var(--amp-raised); overflow: hidden; }
  .mbar span { display: block; height: 4px; border-radius: 2px; background: var(--amp-accent); transition: width .5s linear; }
  .mt { font-size: 11px; color: var(--amp-text-3); width: 30px; font-variant-numeric: tabular-nums; }
  .pv.on .mt { color: var(--amp-accent); }
  .hp { width: 28px; height: 28px; display: grid; place-items: center; color: var(--amp-text-soft); }
  .hp.on { color: var(--amp-accent); }
  .hp svg { width: 16px; height: 16px; }
  .empty { margin: 0; padding: 18px 14px; font-size: 13px; color: var(--amp-text-muted); }
  .more { margin: 10px 14px; }
  .link { background: none; border: 0; padding: 0; color: var(--amp-accent); text-decoration: underline; font: inherit; cursor: pointer; }
  @media (max-width: 999px) {
    .bar { flex-wrap: wrap; }
    .pane { flex: auto; max-height: 60vh; }
    .pane .row.head:not(.req) { display: none; }
    .pane .row:not(.req) { min-width: 0; grid-template-columns: minmax(0,1fr) auto; gap: 4px; }
    .pane .row:not(.req) > :global(*:not(b):not(.soft):not(.acts)) { display: none; }
    .pane .row .acts { grid-column: 2; grid-row: 1 / span 2; }
    .pane .row .soft { grid-column: 1; }
    .pane .row .ld { width: 40px; height: 40px; }
    .browser { flex-direction: column; max-height: none; } .src { flex: none; flex-direction: row; flex-wrap: wrap; border-right: 0; border-bottom: 1px solid var(--amp-line); } }
</style>
