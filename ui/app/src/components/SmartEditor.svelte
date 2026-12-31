<script lang="ts" module>
  export type Sort = 'Auto' | 'Energy' | 'Bpm' | 'Key' | 'Artist' | 'Title' | 'Added' | 'Rating'
  export type Source = { type: 'All' } | { type: 'Playlist', id: string } | { type: 'Folder', path: string } | { type: 'Crate', id: string }
  export type Start = { type: 'Shuffle' } | { type: 'Song', id: string }
  export type Filter =
    | { type: 'Number', field: string, min: number, max: number }
    | { type: 'Text', field: string, terms: string, exact: boolean }
    | { type: 'Flag', field: string, value: boolean }
  type StationKind = 'sonic' | 'genre' | 'artist' | 'mood' | 'energy' | 'similar' | 'discovery' | 'custom'
  type Mood = 'calm' | 'upbeat' | 'intense' | 'mellow'
  interface Station { kind: StationKind, sources: Source[], seed?: string, terms?: string, mood?: Mood, sort: Sort, start: Start }
  export interface Smart { name: string, source: Source, filters: Filter[], sort: Sort, start: Start, station?: Station }
</script>

<script lang="ts">
  import { untrack } from 'svelte'
  import { Dialog } from '@amp/kit'
  import { call } from '../lib/engine'
  import { songInfos, type SongLabel } from '../lib/songs'

  const presets: [StationKind, string][] = [
    ['sonic', 'Genius'], ['discovery', 'Discovery'], ['similar', 'Similar'],
  ]
  type List = { id: string, name: string, smart: boolean, kind?: string }
  let options = $state<List[]>([])
  let sources = $state<Source[]>([])
  let kind = $state<StationKind>('custom')
  let terms = $state('')
  let mood = $state<Mood>('calm')
  let seed = $state('')
  let seedQuery = $state('')
  let seedLabel = $state('')
  let matches = $state<SongLabel[]>([])
  let previewError = $state('')

  let { open, initial, editId = null, lists, onclose, onsaved }: {
    open: boolean, initial: Smart | null, editId?: string | null,
    lists: List[],
    onclose: () => void, onsaved: (id: string) => void,
  } = $props()

  type Kind = 'number' | 'text' | 'flag'
  // The fields people reach for. The engine has more; they still open and save untouched.
  const FIELDS: { id: string, name: string, kind: Kind, min?: number, max?: number }[] = [
    { id: 'Energy', name: 'Energy (1–10)', kind: 'number', min: 1, max: 10 },
    { id: 'Bpm', name: 'BPM', kind: 'number', min: 0, max: 400 },
    { id: 'Duration', name: 'Length (seconds)', kind: 'number', min: 0, max: 21600 },
    { id: 'Rating', name: 'Rating (0–5)', kind: 'number', min: 0, max: 5 },
    { id: 'Artist', name: 'Artist', kind: 'text' },
    { id: 'Genre', name: 'Genre', kind: 'text' },
    { id: 'Album', name: 'Album', kind: 'text' },
    { id: 'Year', name: 'Year', kind: 'text' },
    { id: 'Camelot', name: 'Key (Camelot, like 8A)', kind: 'text' },
    { id: 'Holiday', name: 'Holiday', kind: 'text' },
    { id: 'Season', name: 'Season', kind: 'text' },
    { id: 'Clean', name: 'Clean only', kind: 'flag' },
    { id: 'AvoidExplicit', name: 'Avoid explicit', kind: 'flag' },
    { id: 'Instrumental', name: 'Instrumental', kind: 'flag' },
    { id: 'Analyzed', name: 'Has analysis', kind: 'flag' },
  ]
  const SORTS: { id: Sort, name: string }[] = [
    { id: 'Auto', name: 'Auto (energy, then BPM and key)' }, { id: 'Energy', name: 'Energy' }, { id: 'Bpm', name: 'BPM' },
    { id: 'Key', name: 'Key' }, { id: 'Artist', name: 'Artist' }, { id: 'Title', name: 'Title' },
    { id: 'Added', name: 'Recently added' }, { id: 'Rating', name: 'Rating' },
  ]
  const fieldOf = (id: string) => FIELDS.find(f => f.id === id)
  const blank = (): Smart => ({ name: '', source: { type: 'All' }, filters: [], sort: 'Auto', start: { type: 'Shuffle' } })

  let s: Smart = $state(blank())
  let genres = $state<string[]>([])
  const selectedGenres = (value: string) => value.split(/[,;]/).map(g => g.trim()).filter(Boolean)
  const genreRule = $derived(s.filters.some(f => f.field === 'Genre'))
  $effect(() => {
    if (!open || !genreRule) return
    let live = true
    genres = []
    call<string[]>('library', 'station_genres', {}).then(values => {
      if (live) genres = values
    }).catch(() => { /* Manual entry remains available if the catalog is offline. */ })
    return () => { live = false }
  })
  let folders: string[] = $state([])
  let count: number | null = $state(null)
  let firstSongs: string[] = $state([])
  let busy = $state(false)
  let problem = $state('')

  $effect(() => {
    if (!open) return
    const value = initial ? structuredClone($state.snapshot(initial)) as Smart : blank()
    const preset = value.station
    if (preset) { value.sort = preset.sort; value.start = preset.start }
    s = value
    kind = preset?.kind ?? (editId ? 'custom' : 'sonic')
    sources = preset?.sources.length ? preset.sources : [value.source]
    terms = preset?.terms ?? ''
    mood = preset?.mood ?? 'calm'
    seed = preset?.seed ?? ''
    seedQuery = ''
    seedLabel = ''
    problem = ''
    let active = true
    options = untrack(() => lists)
    call<List[]>('playlists', 'list').then(rows => { if (active) options = rows }).catch(() => {})
    call<string[]>('library', 'folders', {}).then(f => { if (active) folders = f }).catch(() => { if (active) folders = [] })
    return () => { active = false }
  })

  $effect(() => {
    const id = seed
    if (!open || !id) return
    let live = true
    songInfos([id]).then(([song]) => { if (live) seedLabel = song?.title ?? 'Selected song' }).catch(() => {})
    return () => { live = false }
  })

  $effect(() => {
    const query = seedQuery.trim()
    matches = []
    if (!open || (kind !== 'similar' && kind !== 'sonic') || !query) return
    let active = true
    const timer = setTimeout(async () => {
      try {
        const page = await call<{ songs: SongLabel[] }>('library', 'songs', { query, offset: 0, limit: 12 })
        if (active) matches = page.songs
      } catch { if (active) problem = 'Could not look up songs. Try again.' }
    }, 250)
    return () => { active = false; clearTimeout(timer) }
  })

  const needsTerms = $derived(kind === 'genre' || kind === 'artist')
  const valid = $derived(s.filters.every(f => f.type !== 'Text' || f.field !== 'Genre' || selectedGenres(f.terms).length > 0)
    && (!needsTerms || terms.split(',').some(t => t.trim())) && (kind !== 'similar' || !!seed)
    && (kind !== 'energy' || s.filters.some(f => f.field === 'Energy' && f.type === 'Number')))
  function settings() {
    const station: Station = {
      kind, sources: $state.snapshot(sources), sort: s.sort, start: $state.snapshot(s.start),
      ...(needsTerms ? { terms: terms.trim() } : {}),
      ...(kind === 'mood' ? { mood } : {}),
      ...((kind === 'similar' || kind === 'sonic') && seed ? { seed } : {}),
    }
    return { source: station.sources[0], filters: $state.snapshot(s.filters), sort: s.sort, start: station.start, station }
  }

  // Live count while editing.
  $effect(() => {
    previewError = ''
    if (!open || !valid) { count = null; firstSongs = []; return }
    const body = { ...settings(), limit: 50 }
    let active = true
    const t = setTimeout(async () => {
      try {
        const r = await call<string[] | { total: number, song_ids: string[] }>('playlists', 'smart_preview', body)
        if (!active) return
        if (Array.isArray(r)) { count = r.length; firstSongs = r } else { count = r.total; firstSongs = r.song_ids }
      } catch { if (active) { count = null; firstSongs = []; previewError = 'Could not preview this station.' } }
    }, 300)
    return () => { active = false; clearTimeout(t) }
  })

  function addFilter(id: string) {
    const f = fieldOf(id); if (!f) return
    s.filters.push(f.kind === 'number' ? { type: 'Number', field: id, min: f.min!, max: f.max! }
      : f.kind === 'text' ? { type: 'Text', field: id, terms: '', exact: id === 'Genre' } : { type: 'Flag', field: id, value: true })
  }
  function setKind(next: StationKind) {
    if (needsTerms && terms.trim()) {
      s.filters.push({ type: 'Text', field: kind === 'genre' ? 'Genre' : 'Artist', terms: terms.split(',').join(';'), exact: true })
    }
    kind = next
  }
  const sourceKey = (v: Source) => v.type === 'All' ? 'all' : v.type === 'Folder' ? 'f:' + v.path : (v.type === 'Crate' ? 'c:' : 'p:') + v.id
  const sourceName = (v: Source) => v.type === 'All' ? 'Whole library' : v.type === 'Folder' ? v.path : v.type + ' · ' + (options.find(o => o.id === v.id)?.name ?? 'Unavailable')
  function addSource(k: string) {
    const v: Source = k === 'all' ? { type: 'All' } : k.startsWith('f:') ? { type: 'Folder', path: k.slice(2) }
      : k.startsWith('c:') ? { type: 'Crate', id: k.slice(2) } : { type: 'Playlist', id: k.slice(2) }
    sources = v.type === 'All' ? [v] : [...sources.filter(x => x.type !== 'All' && sourceKey(x) !== k), v]
  }
  function removeSource(index: number) {
    sources.splice(index, 1)
    if (!sources.length) sources = [{ type: 'All' }]
  }
  const startSong = $derived(s.start.type === 'Song' ? s.start.id : '')

  async function save() {
    const name = s.name.trim(); if (!name || !valid) return
    busy = true; problem = ''
    const body = { name, ...settings() }
    try {
      if (editId) {
        await call('playlists', 'update_smart', { id: editId, ...body }); onsaved(editId)
      } else {
        const r = await call<{ id: string }>('playlists', 'create_smart', body); onsaved(r.id)
      }
    } catch (e) {
      const m = (e as Error).message
      problem = /not found/i.test(m) && !folders.length ? 'Add a music folder in Library first, then make a station.' : m
    } finally { busy = false }
  }
</script>

<Dialog {open} title={editId ? 'Edit station' : 'New station'} {onclose}>
  <div class="ed">
    <label class="amp-help" for="sm-name">Name</label>
    <input id="sm-name" class="amp-field" bind:value={s.name} maxlength="120" placeholder="Friday night" />

    <span class="amp-label">Station type</span>
    <select class="amp-field" aria-label="Station type" value={kind} onchange={e => setKind(e.currentTarget.value as StationKind)}>
      {#if !presets.some(([id]) => id === kind)}
        <option value={kind}>Saved station ({kind})</option>
      {/if}
      {#each presets as [id, label]}<option value={id}>{label}</option>{/each}
    </select>
    {#if needsTerms}
      <label class="amp-help" for="station-terms">{kind === 'genre' ? 'Genres' : 'Artists'} separated by commas</label>
      <input id="station-terms" class="amp-field" bind:value={terms} />
    {:else if kind === 'mood'}
      <select class="amp-field" aria-label="Mood" bind:value={mood}>
        <option value="calm">Calm</option><option value="upbeat">Upbeat</option>
        <option value="intense">Intense</option><option value="mellow">Mellow</option>
      </select>
    {:else if kind === 'similar' || kind === 'sonic'}
      {#if kind === 'sonic'}
        <p class="amp-help">Auto builds a fresh mix from your sources and filters using sound analysis. Choose a starting sound or let Sonic decide.</p>
        {#if seed}<button class="amp-btn small" onclick={() => { seed = ''; seedLabel = ''; seedQuery = '' }}>Clear seed</button>{/if}
      {/if}
      <label class="amp-help" for="station-song">{seed ? 'Similar to ' + (seedLabel || 'selected song') : kind === 'sonic' ? 'Starting sound (optional)' : 'Choose a song from your library'}</label>
      <input id="station-song" class="amp-field" placeholder="Search titles and artists" bind:value={seedQuery} />
      {#each matches as song (song.id)}
        <button class="amp-btn small" onclick={() => { seed = song.id; seedLabel = song.title; seedQuery = '' }}>{song.title} · {song.artist ?? 'Unknown artist'}</button>
      {/each}
    {:else if kind === 'discovery'}
      <p class="amp-help">Discover songs from the sources below.</p>
    {/if}

    <span class="amp-label">1 · Take songs from</span>
    {#each sources as item, i}
      <div class="chosen"><span>{sourceName(item)}</span>
        {#if item.type !== 'All'}<button class="amp-btn x" aria-label={'Remove ' + sourceName(item)} onclick={() => removeSource(i)}>×</button>{/if}
      </div>
    {/each}
    <select class="amp-field" aria-label="Add source" value="" onchange={e => { addSource(e.currentTarget.value); e.currentTarget.value = '' }}>
      <option value="" disabled>+ Add a source…</option>
      <option value="all">Whole library</option>
      {#each ['Playlist', 'Crate'] as group}
        <optgroup label={group}>
          {#each options.filter(l => !l.smart && l.id !== editId && (l.kind === 'crate') === (group === 'Crate')) as l (l.id)}
            <option value={(group === 'Crate' ? 'c:' : 'p:') + l.id}>{l.name}</option>
          {/each}
        </optgroup>
      {/each}
      {#if folders.length}<optgroup label="A folder">
        {#each folders as f (f)}<option value={'f:' + f}>{f}</option>{/each}
      </optgroup>{/if}
    </select>

    <span class="amp-label">2 · Keep songs that match</span>
    {#each s.filters as f, i (i)}
      <div class="rule">
        <span class="fname">{fieldOf(f.field)?.name ?? f.field}</span>
        <div class="ctl">
        {#if f.type === 'Number'}
          <input class="amp-field num" type="number" aria-label="{f.field} from" bind:value={f.min} />
          <span>to</span>
          <input class="amp-field num" type="number" aria-label="{f.field} to" bind:value={f.max} />
        {:else if f.type === 'Text'}
          {#if f.field === 'Genre'}
            {@const picked = selectedGenres(f.terms)}
            {#if genres.length}
              <select class="amp-field" aria-label="Add a genre" value="" onchange={e => {
                f.terms = [...picked, e.currentTarget.value].join(', ')
                e.currentTarget.value = ''
              }}>
                <option value="" disabled>+ Add genre…</option>
                {#each genres as genre}
                  <option disabled={picked.some(g => g.toLowerCase() === genre.toLowerCase())} value={genre}>{genre}</option>
                {/each}
              </select>
            {/if}
            <label class="amp-help">Match any genre, separated by commas
              <input class="amp-field" placeholder="House, EDM, Trance" bind:value={f.terms} />
            </label>
          {:else}
            <input class="amp-field" aria-label="{f.field} contains" placeholder="contains…" bind:value={f.terms} />
          {/if}
        {:else}
          <select class="amp-field" aria-label="{f.field}" value={f.value ? 'yes' : 'no'} onchange={e => (f.value = e.currentTarget.value === 'yes')}>
            <option value="yes">Yes</option><option value="no">No</option>
          </select>
        {/if}
        </div>
        <button class="amp-btn x" disabled={kind === 'energy' && f.field === 'Energy'} aria-label="Remove {f.field} rule" onclick={() => s.filters.splice(i, 1)}>×</button>
      </div>
    {:else}
      <p class="amp-help">No additional filters.</p>
    {/each}
    <select class="amp-field" aria-label="Add a rule" value="" onchange={e => { addFilter(e.currentTarget.value); e.currentTarget.value = '' }}>
      <option value="" disabled>+ Add a rule…</option>
      {#each FIELDS as f (f.id)}<option value={f.id} disabled={f.id === 'Genre' && genreRule}>{f.name}</option>{/each}
    </select>

    <span class="amp-label">3 · Sort</span>
    <select class="amp-field" aria-label="Sort" bind:value={s.sort}>
      {#each SORTS as o (o.id)}<option value={o.id}>{kind === 'sonic' && o.id === 'Auto' ? 'Auto (Genius Sonic)' : o.name}</option>{/each}
    </select>


    <span class="amp-label">4 · First song</span>
    <select class="amp-field" aria-label="First song" value={startSong} onchange={e => (s.start = e.currentTarget.value ? { type: 'Song', id: e.currentTarget.value } : { type: 'Shuffle' })}>
      <option value="">A random song</option>
      {#if startSong && !firstSongs.includes(startSong)}<option value={startSong}>The song you picked</option>{/if}
      {#each firstSongs as id, i (id)}<option value={id}>Song {i + 1} in the sorted list</option>{/each}
    </select>
    <p class="amp-help">Choose a first song or let the station start at random.</p>

    <p class="count" role="status">{count === null ? '' : `${count.toLocaleString()} ${count === 1 ? 'song matches' : 'songs match'}`}</p>
    {#if problem || previewError}<p class="amp-error">{problem || previewError}</p>{/if}
  </div>
  {#snippet actions()}
    <button class="amp-btn" onclick={onclose}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !valid || !s.name.trim()} onclick={save}>{editId ? 'Save' : 'Create'}</button>
  {/snippet}
</Dialog>

<style>
  .ed { display: flex; flex-direction: column; gap: 8px; min-width: min(460px, 80vw); }
  .amp-label { margin-top: 8px; }
  .amp-label small { text-transform: none; letter-spacing: 0; font-weight: 400; color: var(--amp-text-dim); margin-left: 6px; }
  .rule .ctl:has(select + label) { display: grid; min-width: 0; }
  .rule { display: grid; grid-template-columns: 1fr auto; grid-template-areas: 'name name' 'ctl x'; align-items: center; gap: 4px 6px; padding: 8px; border-radius: var(--amp-radius); background: var(--amp-raised-low); }
  .chosen { display: flex; gap: 8px; align-items: center; justify-content: space-between; overflow-wrap: anywhere; }
  .fname { grid-area: name; font-size: 13px; color: var(--amp-text-soft); }
  .ctl { grid-area: ctl; display: flex; align-items: center; gap: 6px; min-width: 0; }
  .ctl > .amp-field:not(.num) { flex: 1; min-width: 0; }
  .x { grid-area: x; }
  .num { width: 76px; }
  .x { padding: 4px 10px; }
  .count { margin: 4px 0 0; font-weight: 600; min-height: 1.2em; }
</style>
