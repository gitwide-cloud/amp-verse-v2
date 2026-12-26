<script lang="ts" module>
  export type Sort = 'Auto' | 'Energy' | 'Bpm' | 'Key' | 'Artist' | 'Title' | 'Added' | 'Rating'
  export type Source = { type: 'All' } | { type: 'Playlist', id: string } | { type: 'Folder', path: string } | { type: 'Crate', id: string }
  export type Start = { type: 'Shuffle' } | { type: 'Song', id: string }
  export type Filter =
    | { type: 'Number', field: string, min: number, max: number }
    | { type: 'Text', field: string, terms: string, exact: boolean }
    | { type: 'Flag', field: string, value: boolean }
  export interface Smart { name: string, source: Source, filters: Filter[], sort: Sort, start: Start }
</script>

<script lang="ts">
  // Smart playlist editor: source → filters → sort → first song (issue 128). Picking each next song
  // by energy is what makes it smart; it follows whichever vibe is playing, so it has none of its own.
  import { Dialog } from '@amp/kit'
  import { call, EngineError } from '../lib/engine'

  let { open, initial, editId = null, lists, onclose, onsaved }: {
    open: boolean, initial: Smart | null, editId?: string | null,
    lists: { id: string, name: string, smart: boolean }[],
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
  let folders: string[] = $state([])
  let count: number | null = $state(null)
  let firstSongs: string[] = $state([])
  let busy = $state(false)
  let problem = $state('')

  $effect(() => {
    if (!open) return
    s = initial ? structuredClone($state.snapshot(initial)) as Smart : blank()
    problem = ''
    call<string[]>('library', 'folders', {}).then(f => (folders = f)).catch(() => (folders = []))
  })

  // Live count while editing.
  $effect(() => {
    if (!open) return
    const body = { source: $state.snapshot(s.source), filters: $state.snapshot(s.filters), sort: s.sort, limit: 50 }
    const t = setTimeout(async () => {
      try {
        const r = await call<string[] | { total: number, song_ids: string[] }>('playlists', 'smart_preview', body)
        if (Array.isArray(r)) { count = r.length; firstSongs = r } else { count = r.total; firstSongs = r.song_ids }
      } catch { count = null; firstSongs = [] }
    }, 300)
    return () => clearTimeout(t)
  })

  function addFilter(id: string) {
    const f = fieldOf(id); if (!f) return
    s.filters.push(f.kind === 'number' ? { type: 'Number', field: id, min: f.min!, max: f.max! }
      : f.kind === 'text' ? { type: 'Text', field: id, terms: '', exact: false } : { type: 'Flag', field: id, value: true })
  }
  const sourceKey = $derived(s.source.type === 'Playlist' ? 'p:' + s.source.id : s.source.type === 'Folder' ? 'f:' + s.source.path : 'all')
  function setSource(k: string) {
    s.source = k.startsWith('p:') ? { type: 'Playlist', id: k.slice(2) } : k.startsWith('f:') ? { type: 'Folder', path: k.slice(2) } : { type: 'All' }
  }
  const startSong = $derived(s.start.type === 'Song' ? s.start.id : '')

  async function save() {
    const name = s.name.trim(); if (!name) return
    busy = true; problem = ''
    const body = { name, source: $state.snapshot(s.source), filters: $state.snapshot(s.filters), sort: s.sort, start: $state.snapshot(s.start) }
    try {
      if (editId) {
        try { await call('playlists', 'update_smart', { id: editId, ...body }); onsaved(editId) }
        catch (e) { if ((e instanceof EngineError && e.missing)) problem = 'Editing a smart playlist needs the latest AMP Verse on this device and your server. You can make a new one for now.'; else throw e }
      } else {
        const r = await call<{ id: string }>('playlists', 'create_smart', body); onsaved(r.id)
      }
    } catch (e) {
      const m = (e as Error).message
      problem = /not found/i.test(m) && !folders.length ? 'Add a music folder in Library first, then make a smart playlist.' : m
    } finally { busy = false }
  }
</script>

<Dialog {open} title={editId ? 'Edit smart playlist' : 'New smart playlist'} {onclose}>
  <div class="ed">
    <label class="amp-help" for="sm-name">Name</label>
    <input id="sm-name" class="amp-field" bind:value={s.name} maxlength="120" placeholder="Friday night" />

    <span class="amp-label">1 · Take songs from</span>
    <select class="amp-field" aria-label="Source" value={sourceKey} onchange={e => setSource(e.currentTarget.value)}>
      <option value="all">All my music</option>
      {#if lists.some(l => !l.smart && l.id !== editId)}<optgroup label="A playlist">
        {#each lists.filter(l => !l.smart && l.id !== editId) as l (l.id)}<option value={'p:' + l.id}>{l.name}</option>{/each}
      </optgroup>{/if}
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
          <input class="amp-field" aria-label="{f.field} contains" placeholder="contains…" bind:value={f.terms} />
        {:else}
          <select class="amp-field" aria-label="{f.field}" value={f.value ? 'yes' : 'no'} onchange={e => (f.value = e.currentTarget.value === 'yes')}>
            <option value="yes">Yes</option><option value="no">No</option>
          </select>
        {/if}
        </div>
        <button class="amp-btn x" aria-label="Remove {f.field} rule" onclick={() => s.filters.splice(i, 1)}>×</button>
      </div>
    {:else}
      <p class="amp-help">No rules: every song from the source.</p>
    {/each}
    <select class="amp-field" aria-label="Add a rule" value="" onchange={e => { addFilter(e.currentTarget.value); e.currentTarget.value = '' }}>
      <option value="" disabled>+ Add a rule…</option>
      {#each FIELDS as f (f.id)}<option value={f.id}>{f.name}</option>{/each}
    </select>

    <span class="amp-label">3 · Sort</span>
    <select class="amp-field" aria-label="Sort" bind:value={s.sort}>
      {#each SORTS as o (o.id)}<option value={o.id}>{o.name}</option>{/each}
    </select>


    <span class="amp-label">4 · First song</span>
    <select class="amp-field" aria-label="First song" value={startSong} onchange={e => (s.start = e.currentTarget.value ? { type: 'Song', id: e.currentTarget.value } : { type: 'Shuffle' })}>
      <option value="">A random song</option>
      {#if startSong && !firstSongs.includes(startSong)}<option value={startSong}>The song you picked</option>{/if}
      {#each firstSongs as id, i (id)}<option value={id}>Song {i + 1} in the sorted list</option>{/each}
    </select>
    <p class="amp-help">After the first song, each next song is picked by energy to fit the vibe that's on (Mix in Music, or DJ⚡Ai's Vibe), so changing the vibe steers it while it plays. Requests from Remote play first.</p>

    <p class="count" role="status">{count === null ? '' : `${count.toLocaleString()} ${count === 1 ? 'song matches' : 'songs match'}`}</p>
    {#if problem}<p class="amp-error">{problem}</p>{/if}
  </div>
  {#snippet actions()}
    <button class="amp-btn" onclick={onclose}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !s.name.trim()} onclick={save}>{editId ? 'Save' : 'Create'}</button>
  {/snippet}
</Dialog>

<style>
  .ed { display: flex; flex-direction: column; gap: 8px; min-width: min(460px, 80vw); }
  .amp-label { margin-top: 8px; }
  .amp-label small { text-transform: none; letter-spacing: 0; font-weight: 400; color: var(--amp-text-dim); margin-left: 6px; }
  .rule { display: grid; grid-template-columns: 1fr auto; grid-template-areas: 'name name' 'ctl x'; align-items: center; gap: 4px 6px; padding: 8px; border-radius: var(--amp-radius); background: var(--amp-raised-low); }
  .fname { grid-area: name; font-size: 13px; color: var(--amp-text-soft); }
  .ctl { grid-area: ctl; display: flex; align-items: center; gap: 6px; min-width: 0; }
  .ctl > .amp-field:not(.num) { flex: 1; min-width: 0; }
  .x { grid-area: x; }
  .num { width: 76px; }
  .x { padding: 4px 10px; }
  .count { margin: 4px 0 0; font-weight: 600; min-height: 1.2em; }
</style>
