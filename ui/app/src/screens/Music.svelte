<script lang="ts" module>
  // The last song list shown, so coming back to Music shows it at once while it refreshes.
  let remembered: { songs: unknown[], total: number } | null = null
</script>

<script lang="ts">
  import ResumePlayback from '../components/ResumePlayback.svelte'
  // Music: the player on top, a compact library underneath. The small switch changes the view;
  // the full library tools live in the Library module.
  import { onMount } from 'svelte'
  import { FIRST_ROWS, SearchField, ViewSwitch, afterStage } from '@amp/kit'
  import NowPlaying from '../components/NowPlaying.svelte'
  import { call, listen } from '../lib/engine'
  import { player } from '../lib/player.svelte'
  import { skips } from '../lib/skips.svelte'
  import SkipSwitch from '../components/SkipSwitch.svelte'
  import PlayAllBar from '../components/PlayAllBar.svelte'
  import { songInfos, type SongInfo } from '../lib/songs'
  import { tileColor } from '../lib/library'

  type View = 'songs' | 'playlists' | 'podcasts' | 'queue'
  const views: { id: View, name: string, hint?: string }[] = [
    { id: 'songs', name: 'Songs' }, { id: 'playlists', name: 'Playlists' },
    { id: 'podcasts', name: 'Podcasts' }, { id: 'queue', name: 'Up next', hint: 'The play queue' },
  ]
  import { installed } from '../lib/modules.svelte'

  // The player's three mixing modes (the DJ add-on adds three Amped⚡ ones). A mode shapes how songs
  // mix: crossfade length (Hype 3 s, Steady 6 s, Chill 10 s, like v1), and with player.set_mix_style
  // (issue 126) the mix-in cues, filters and loudness. It never picks songs: playlists play in order,
  // and a smart playlist picks the next song by energy to fit this mode (issue 128). Off plays gapless.
  type Mix = 'off' | 'hype' | 'steady' | 'chill'
  const MIXES: { id: Mix, name: string, fade: number }[] = [
    { id: 'off', name: 'Off', fade: 0 }, { id: 'hype', name: 'Hype', fade: 3 },
    { id: 'steady', name: 'Steady', fade: 6 }, { id: 'chill', name: 'Chill', fade: 10 },
  ]
  const MIX_KEY = 'amp.player.mix'
  let mix: Mix = $state(readMix())
  function readMix(): Mix { try { const v = localStorage.getItem(MIX_KEY); return MIXES.some(m => m.id === v) ? v as Mix : 'off' } catch { return 'off' } }
  async function setMix(m: Mix) {
    mix = m
    try { localStorage.setItem(MIX_KEY, m) } catch { /* private mode */ }
    try { await call('player', 'set_crossfade', { seconds: MIXES.find(x => x.id === m)!.fade }) } catch { note = 'Couldn\'t change how songs mix.' }
    call('player', 'set_mix_style', { style: m }).catch(() => { /* older engines: the crossfade is enough */ })
  }
  let view: View = $state('songs')
  // Podcasts has its own add-on screen; its episodes still play in this same player.
  const shownViews = views.filter(v => v.id !== 'podcasts')
  let query = $state('')
  let note = $state('')

  interface Row { id: string, title: string, artist: string | null, art: string | null }
  let songs: Row[] = $state((remembered?.songs as Row[]) ?? [])
  let total = $state(remembered?.total ?? 0)
  let opened = $state(false)
  onMount(() => afterStage(() => (opened = true)))
  let lists: { id: string, name: string, smart: boolean }[] = $state([])
  let openList: { id: string, name: string, ids: string[], rows: SongInfo[] } | null = $state(null)
  let shows: { id: string, title: string, author: string, artwork: string }[] = $state([])
  let openShow: { id: string, title: string, artwork: string, items: { episode: { id: string, title: string, duration: string }, seconds: number }[] } | null = $state(null)
  let queueRows: SongInfo[] = $state([])

  const fail = (e: unknown) => (note = (e as Error).message)
  async function load() {
    note = ''
    const q = query.trim()
    try {
      if (view === 'songs') {
        const page = await call<{ total: number, songs: Row[] }>('library', 'songs', { query: q, offset: 0, limit: 200 })
        songs = page.songs; total = page.total
        if (!q) remembered = { songs: page.songs, total: page.total }
      } else if (view === 'playlists' && !openList) {
        lists = await call<typeof lists>('playlists', 'list', q ? { query: q } : {})
      } else if (view === 'podcasts' && !openShow) {
        shows = await call<typeof shows>('podcasts', 'list', q ? { query: q } : {})
      } else if (view === 'queue') {
        // Titles for the first 200 only: a whole 20,000-song playlist in the queue kept the Library busy.
        queueRows = await songInfos(player.queue.slice(0, 200))
      }
    } catch (e) { fail(e) }
  }
  let first = true
  // Load straight away when the screen opens; wait for a pause while typing or switching views.
  $effect(() => { view; query; player.queue; if (first) { first = false; void load(); return } const t = setTimeout(load, 160); return () => clearTimeout(t) })
  onMount(() => listen(['library.changed', 'playlists.changed', 'podcasts.changed'], () => load()))

  const playSong = (i: number) => { const ids = skips.playable(songs.map(s => s.id), songs[i]!.id); return player.playSongs(ids, Math.max(0, ids.indexOf(songs[i]!.id))).catch(fail) }
  async function showList(l: { id: string, name: string }) {
    try { const d = await call<{ song_ids: string[] }>('playlists', 'get', { id: l.id }); openList = { id: l.id, name: l.name, ids: d.song_ids, rows: await songInfos(d.song_ids.slice(0, 200)) } } catch (e) { fail(e) }
  }
  async function showShow(s: { id: string, title: string, artwork: string }) {
    try { openShow = { ...s, items: await call('podcasts', 'episodes', { id: s.id }) } } catch (e) { fail(e) }
  }
  function playEpisode(ep: { id: string, title: string }) {
    player.remember({ id: ep.id, title: ep.title, artist: openShow?.title ?? 'Podcast', art: openShow?.artwork || null, kind: 'episode' })
    call('podcasts', 'play', { episode: ep.id }).catch(fail)
  }
  function switchView(v: View) { view = v; openList = null; openShow = null; query = '' }
</script>

<main class="music">
  <NowPlaying />
  <ResumePlayback owner="music" />

  <section class="browser" aria-label="Your music">
    <div class="bar">
      <ViewSwitch label="Show" value={view} options={shownViews} onchange={switchView} />
      {#if view !== 'queue'}<SearchField bind:value={query} placeholder="Search {views.find(v => v.id === view)?.name.toLowerCase()}" label="Search" />{/if}
      <label class="mix" title="How songs flow into each other">Mix
        <select class="amp-field" value={mix} onchange={e => setMix(e.currentTarget.value as Mix)} aria-label="Mix mode">
          {#each MIXES as m}<option value={m.id}>{m.name}</option>{/each}
        </select>
      </label>
      <a class="more" href="#/library/{view === 'queue' ? 'songs' : view}">Open in Library ›</a>
    </div>
    {#if note}<p class="amp-error" role="status">{note}</p>{/if}

    {#if view === 'songs'}
      {#if songs.length}<PlayAllBar {query} onerror={m => (note = m)} />{/if}
      {#if !songs.length}<p class="calm">{query ? `Nothing matches “${query}”.` : 'No music yet. Add a folder in Library → Folders.'}</p>{/if}
      {#if songs.length}<div class="listhead" aria-hidden="true"><span>Song</span><span title="On = left out of Play all and Shuffle">Skip</span></div>{/if}
      <ul class="rows" data-part="list">
        {#each opened ? songs : songs.slice(0, FIRST_ROWS) as s, i (s.id)}
          <li><button class="row" class:now={player.song === s.id} onclick={() => playSong(i)}>
            <span class="tile" style:background={s.art ? `center/cover url("${s.art}")` : tileColor(s.id)}></span>
            <span class="t"><span class="title">{s.title}</span><span class="sub">{s.artist ?? 'Unknown artist'}</span></span>
            {#if player.song === s.id}<span class="eq" aria-label="Playing">▮▮▮</span>{/if}
          </button><SkipSwitch id={s.id} title={s.title} /></li>
        {/each}
      </ul>
      {#if total > songs.length}<p class="calm">Showing {songs.length} of {total}. Search to narrow it down.</p>{/if}

    {:else if view === 'playlists'}
      {#if openList}
        <div class="sub-head"><button class="amp-btn small" onclick={() => (openList = null)}>‹ Playlists</button><h2>{openList.name}</h2>
          <button class="amp-btn primary small" disabled={!openList.ids.length} onclick={() => call('playlists', 'play', { id: openList!.id }).catch(fail)}>Play</button></div>
        <ul class="rows" data-part="list">
          {#each openList.rows as r, i (i + r.id)}
            <li><button class="row" class:now={player.song === r.id} onclick={() => player.playSongs(openList!.ids, i).catch(fail)}>
              <span class="n">{i + 1}</span><span class="t"><span class="title">{r.title}</span><span class="sub">{r.artist}</span></span></button></li>
          {/each}
        </ul>
        {#if openList.ids.length > openList.rows.length}<p class="calm">…and {(openList.ids.length - openList.rows.length).toLocaleString()} more. Open it in Library → Playlists to see them all.</p>{/if}
      {:else}
        {#if !lists.length}<p class="calm">No playlists yet. Make one in Library → Playlists.</p>{/if}
        <ul class="tiles" data-part="card">
          {#each lists as l (l.id)}<li><button onclick={() => showList(l)}><span class="cover">{l.name.slice(0, 1).toUpperCase()}</span><span class="title">{l.name}</span>{#if l.smart}<span class="sub">Smart</span>{/if}</button></li>{/each}
        </ul>
      {/if}

    {:else if view === 'podcasts'}
      {#if openShow}
        <div class="sub-head"><button class="amp-btn small" onclick={() => (openShow = null)}>‹ Podcasts</button><h2>{openShow.title}</h2></div>
        <ul class="rows" data-part="list">
          {#each openShow.items as it (it.episode.id)}
            <li><button class="row" class:now={player.song === it.episode.id} onclick={() => playEpisode(it.episode)}>
              <span class="n">▶</span><span class="t"><span class="title">{it.episode.title}</span><span class="sub">{it.episode.duration}{it.seconds > 0 ? ' · resumes' : ''}</span></span></button></li>
          {/each}
        </ul>
      {:else}
        {#if !shows.length}<p class="calm">No podcasts yet. Subscribe in Library → Podcasts.</p>{/if}
        <ul class="tiles" data-part="card">
          {#each shows as s (s.id)}<li><button onclick={() => showShow(s)}>{#if s.artwork}<img src={s.artwork} alt="" />{:else}<span class="cover">{s.title.slice(0, 1)}</span>{/if}<span class="title">{s.title}</span><span class="sub">{s.author}</span></button></li>{/each}
        </ul>
      {/if}

    {:else}
      {#if !queueRows.length}<p class="calm">Nothing queued. Play a song or playlist.</p>{/if}
      <ol class="rows">
        {#each queueRows as r, i (i + r.id)}
          <li><button class="row" class:now={player.queueIndex === i} onclick={() => call('player', 'play', { queue_index: i }).catch(fail)}>
            <span class="n">{i + 1}</span><span class="t"><span class="title">{r.title}</span><span class="sub">{r.artist}</span></span></button>
            <button class="x" aria-label="Remove {r.title} from the queue" onclick={() => call('player', 'remove', { queue_index: i }).catch(fail)}>✕</button></li>
        {/each}
      </ol>
      {#if player.queue.length > queueRows.length}<p class="calm">…and {(player.queue.length - queueRows.length).toLocaleString()} more in the queue.</p>{/if}
    {/if}
  </section>
</main>

<style>
  .rows li:has(:global(.skip.on)) .t { opacity: .55; }
  .rows li :global(.skip) { margin: 0 8px; }
  .mix { display: flex; align-items: center; gap: 6px; font-size: 13px; color: var(--amp-text-muted); }
  .mix select { font-size: 13px; padding: 6px 8px; }
  .music { flex: 1 1 600px; min-width: 0; padding: 20px; display: flex; flex-direction: column; gap: 18px; }
  .browser { background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 16px; display: flex; flex-direction: column; gap: 10px; }
  .bar { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .bar :global(label) { flex: 1 1 220px; }
  .more { margin-left: auto; font-size: 13px; color: var(--amp-accent); text-decoration: none; font-weight: 700; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .listhead { display: flex; justify-content: space-between; padding: 0 10px 4px 6px; font: 700 11px var(--amp-font); letter-spacing: .08em; text-transform: uppercase; color: var(--amp-text-dim); }
  .rows li { display: flex; align-items: center; border-top: 1px solid var(--amp-line); }
  .row { flex: 1; min-width: 0; display: flex; align-items: center; gap: 12px; padding: 8px 6px; border: 0; background: none; color: var(--amp-text); text-align: left; cursor: pointer; border-radius: 8px; font: 14px var(--amp-font); }
  .row:hover { background: var(--amp-raised-low); }
  .row.now .title { color: var(--amp-accent); }
  .tile { width: 40px; height: 40px; border-radius: 7px; flex: none; }
  .n { width: 26px; text-align: right; color: var(--amp-text-dim); font-size: 13px; flex: none; }
  .t { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .sub { font-size: 12px; color: var(--amp-text-muted); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .eq { color: var(--amp-accent); font-size: 11px; letter-spacing: -2px; }
  .x { width: 32px; height: 32px; border: 0; border-radius: 8px; background: none; color: var(--amp-text-muted); cursor: pointer; }
  .tiles { list-style: none; margin: 0; padding: 0; display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 12px; }
  .tiles button { width: 100%; display: flex; flex-direction: column; gap: 6px; padding: 10px; border: 0; border-radius: var(--amp-radius); background: var(--amp-raised-low); color: var(--amp-text); text-align: left; cursor: pointer; font: 14px var(--amp-font); }
  .tiles button:hover { background: var(--amp-raised); }
  .cover, .tiles img { width: 100%; aspect-ratio: 1; border-radius: 10px; object-fit: cover; display: grid; place-items: center; font: 800 32px var(--amp-font-display); color: var(--amp-on-accent); background: linear-gradient(135deg, var(--amp-accent), var(--amp-accent-violet)); }
  .sub-head { display: flex; align-items: center; gap: 12px; }
  .sub-head h2 { flex: 1; margin: 0; font-size: 18px; }
  .calm { color: var(--amp-text-muted); margin: 6px 4px; }
  @media (max-width: 720px) { .music { padding: 12px; } .more { display: none; } }
</style>
