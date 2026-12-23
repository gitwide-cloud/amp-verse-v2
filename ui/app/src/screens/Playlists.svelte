<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog, HoldButton, MenuButton, Pill, SearchField, type MenuItem } from '@amp/kit'
  import { call, listen, EngineError } from '../lib/engine'
  import { songInfos, type SongInfo } from '../lib/songs'

  interface Summary { id: string, name: string, smart: boolean, folder: string }
  interface Details { playlist: Summary, song_ids: string[], filters: unknown[] }

  let lists: Summary[] = $state([])
  let query = $state('')
  let selectedId: string | null = $state(null)
  let details: Details | null = $state(null)
  let rows: SongInfo[] = $state([])
  let status: 'loading' | 'slow' | 'ready' | 'missing' | 'error' = $state('loading')
  let problem = $state('')
  let dialog: 'new' | 'rename' | 'delete' | null = $state(null)
  let nameField = $state('')
  let busy = $state(false)
  let note = $state('')

  const selected = $derived(lists.find(l => l.id === selectedId) ?? null)

  // A big smart playlist on a network drive can keep the Playlists engine busy for a while,
  // and other requests wait behind it. Try the list again a few times before giving up.
  const slow = (e: unknown) => /timed out|busy/i.test((e as Error)?.message ?? '')
  let listTries = 0
  async function loadLists() {
    try {
      lists = await call<Summary[]>('playlists', 'list', query.trim() ? { query: query.trim() } : {})
      status = 'ready'; listTries = 0
      if (!selectedId || !lists.some(l => l.id === selectedId)) selectedId = lists[0]?.id ?? null
    } catch (e) {
      if (e instanceof EngineError && e.missing) status = 'missing'
      else if (slow(e) && listTries++ < 3) { status = 'slow'; setTimeout(loadLists, 3000) }
      else { status = 'error'; problem = slow(e) ? 'Playlists are taking too long. The library may still be scanning.' : (e as Error).message }
    }
  }
  // Show songs a page at a time: looking up 20,000 titles at once kept the Library busy for minutes.
  const PAGE = 100
  let shown = $state(PAGE)
  let loadingRows = $state(false)
  async function more() {
    if (!details || loadingRows) return
    loadingRows = true
    const mine = ticket
    const next = await songInfos(details.song_ids.slice(rows.length, shown + PAGE))
    if (mine === ticket) { rows = [...rows, ...next]; shown += PAGE }
    loadingRows = false
  }
  let ticket = 0
  async function loadDetails(id: string | null) {
    const mine = ++ticket
    details = null; rows = []; shown = PAGE; note = ''
    if (!id) return
    try {
      const d = await call<Details>('playlists', 'get', { id })
      if (mine !== ticket) return
      details = d
      const infos = await songInfos(d.song_ids.slice(0, PAGE))
      if (mine === ticket) rows = infos
    } catch (e) {
      if (mine === ticket) note = slow(e) ? 'This playlist is taking too long to open. Big smart playlists on a network drive are slow until the next update.' : (e as Error).message
    }
  }

  $effect(() => { void loadDetails(selectedId) })
  $effect(() => { query; const t = setTimeout(loadLists, 200); return () => clearTimeout(t) })
  onMount(() => listen(['playlists.changed'], a => {
    void loadLists()
    if ((a.data as { id?: string }).id === selectedId) void loadDetails(selectedId)
  }))

  async function act(fn: () => Promise<unknown>, done?: string) {
    busy = true; note = ''
    try { await fn(); if (done) note = done } catch (e) { note = (e as Error).message } finally { busy = false }
  }
  const play = (shuffle = false) => selected && act(() => call('playlists', 'play', { id: selected.id, shuffle }))
  async function create() {
    const name = nameField.trim(); if (!name) return
    await act(async () => { const r = await call<{ id: string }>('playlists', 'create', { name }); selectedId = r.id; dialog = null; await loadLists() })
  }
  async function rename() {
    const name = nameField.trim(); if (!name || !selected) return
    await act(async () => { await call('playlists', 'rename', { id: selected.id, name }); dialog = null; await loadLists() })
  }
  async function remove() {
    if (!selected) return
    await act(async () => { await call('playlists', 'delete', { id: selected.id }); dialog = null; selectedId = null; await loadLists() })
  }
  const listMenu = (): MenuItem[] => [
    { label: 'Play', onselect: () => play() },
    { label: 'Shuffle', onselect: () => play(true) },
    { label: 'Rename…', divider: true, onselect: () => { nameField = selected?.name ?? ''; dialog = 'rename' } },
    { label: 'Delete playlist…', danger: true, onselect: () => (dialog = 'delete') },
  ]
  const rowMenu = (i: number): MenuItem[] => [
    { label: 'Play from here', onselect: () => act(() => call('player', 'set_queue', { ids: details!.song_ids, start: i }).then(() => call('player', 'play', { queue_index: i }))) },
    { label: 'Play next', onselect: () => act(() => call('player', 'enqueue', { ids: [details!.song_ids[i]], position: 'next' })) },
    ...(details?.playlist.smart ? [] : [
      { label: 'Move up', divider: true, onselect: () => i > 0 && act(() => call('playlists', 'move', { id: selected!.id, from: i, to: i - 1 })) },
      { label: 'Move down', onselect: () => i < rows.length - 1 && act(() => call('playlists', 'move', { id: selected!.id, from: i, to: i + 1 })) },
      { label: 'Remove from playlist', danger: true, divider: true, onselect: () => act(() => call('playlists', 'remove', { id: selected!.id, positions: [i] })) },
    ] satisfies MenuItem[]),
  ]
</script>

<main class="screen">
  <aside class="lists" aria-label="Playlists">
    <div class="tools">
      <SearchField bind:value={query} placeholder="Find a playlist" label="Find a playlist" />
      <button class="amp-btn primary" onclick={() => { nameField = ''; dialog = 'new' }}>+ New</button>
    </div>
    {#if status === 'missing'}
      <p class="calm">The Playlists engine isn't in this build.</p>
    {:else if status === 'slow'}
      <p class="calm">Still loading playlists…</p>
    {:else if status === 'error'}
      <p class="amp-error">{problem} <button class="link" onclick={() => { listTries = 0; status = 'loading'; loadLists() }}>Try again</button></p>
    {:else if status === 'ready' && lists.length === 0}
      <div class="calm"><b>No playlists yet.</b><p>Add a music folder first, then press + New.</p></div>
    {/if}
    <ul data-part="list">
      {#each lists as l (l.id)}
        <li><button class:current={l.id === selectedId} aria-current={l.id === selectedId ? 'true' : undefined} onclick={() => (selectedId = l.id)}>
          <span class="name">{l.name}</span>{#if l.smart}<Pill tone="info">Smart</Pill>{/if}
        </button></li>
      {/each}
    </ul>
  </aside>

  <section class="detail" data-part="detail" aria-label={selected?.name ?? 'Playlist'}>
    {#if selected}
      <header>
        <div class="cover" aria-hidden="true">{selected.name.slice(0, 1).toUpperCase()}</div>
        <div class="head">
          <div class="amp-label">{selected.smart ? 'SMART PLAYLIST' : 'PLAYLIST'}</div>
          <h1 class="amp-display">{selected.name}</h1>
          <div class="meta">{details ? `${details.song_ids.length.toLocaleString()} ${details.song_ids.length === 1 ? 'song' : 'songs'}` : note ? '' : 'Loading…'}</div>
        </div>
        <div class="actions">
          <button class="amp-btn primary" disabled={busy || !details?.song_ids.length} onclick={() => play()}>Play</button>
          <button class="amp-btn" disabled={busy || !details?.song_ids.length} onclick={() => play(true)}>Shuffle</button>
          <MenuButton label="Playlist options" title={selected.name} items={listMenu()} />
        </div>
      </header>
      {#if note}<p class="amp-help" role="status">{note}{#if !details} <button class="link" onclick={() => loadDetails(selectedId)}>Try again</button>{/if}</p>{/if}
      {#if details && details.song_ids.length === 0}
        <div class="calm"><b>This playlist is empty.</b><p>In Music, open a song's ☰ and pick "Add to playlist…".</p></div>
      {/if}
      <ol class="rows">
        {#each rows as r, i (i + r.id)}
          <li class:missing={r.missing}>
            <span class="n">{i + 1}</span>
            <div class="t"><div class="title">{r.title}</div><div class="artist">{r.artist}</div></div>
            <MenuButton label="Options for {r.title}" title={r.title} subtitle={r.artist} items={rowMenu(i)} size={36} tone="ghost" />
          </li>
        {/each}
      </ol>
      {#if details && rows.length < details.song_ids.length}
        <div class="more"><span>Showing {rows.length.toLocaleString()} of {details.song_ids.length.toLocaleString()}</span>
          <button class="amp-btn" disabled={loadingRows} onclick={more}>{loadingRows ? 'Loading…' : `Show ${Math.min(PAGE, details.song_ids.length - rows.length)} more`}</button></div>
      {/if}
    {:else if status === 'ready' && lists.length}
      <p class="calm">Pick a playlist.</p>
    {/if}
  </section>
</main>

<Dialog open={dialog === 'new' || dialog === 'rename'} title={dialog === 'new' ? 'New playlist' : 'Rename playlist'} onclose={() => (dialog = null)}>
  <label class="amp-help" for="pl-name">Name</label>
  <input id="pl-name" class="amp-field" bind:value={nameField} maxlength="120"
    onkeydown={e => e.key === 'Enter' && (dialog === 'new' ? create() : rename())} />
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <button class="amp-btn primary" disabled={busy || !nameField.trim()} onclick={() => (dialog === 'new' ? create() : rename())}>{dialog === 'new' ? 'Create' : 'Rename'}</button>
  {/snippet}
</Dialog>

<Dialog open={dialog === 'delete'} title="Delete playlist" onclose={() => (dialog = null)}>
  <p>Delete <b>{selected?.name}</b>? The songs stay in your library.</p>
  {#snippet actions()}
    <button class="amp-btn" onclick={() => (dialog = null)}>Cancel</button>
    <HoldButton label="Hold to delete" done="Deleted" onconfirm={remove} />
  {/snippet}
</Dialog>

<style>
  .screen { flex: 1 1 600px; min-width: 0; display: flex; flex-wrap: wrap; align-items: flex-start; gap: 18px; padding: 20px; }
  .lists { flex: 1 1 260px; max-width: 340px; display: flex; flex-direction: column; gap: 12px; }
  .tools { display: flex; gap: 8px; }
  .tools :global(label) { flex: 1; }
  ul { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 2px; }
  ul button {
    width: 100%; display: flex; align-items: center; gap: 8px; padding: 11px 12px; border: 0; border-radius: var(--amp-radius);
    background: none; color: var(--amp-text-soft); font: 600 15px var(--amp-font); text-align: left; cursor: pointer;
  }
  ul button:hover { background: var(--amp-raised-low); color: var(--amp-text); }
  ul button.current { background: var(--amp-selected); color: var(--amp-text); }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .detail { flex: 999 1 420px; min-width: 0; background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 20px; display: flex; flex-direction: column; gap: 14px; }
  header { display: flex; align-items: center; gap: 16px; flex-wrap: wrap; }
  .cover { width: 88px; height: 88px; border-radius: 14px; display: grid; place-items: center; font: 800 36px var(--amp-font-display); color: var(--amp-on-accent); background: linear-gradient(135deg, var(--amp-accent), var(--amp-accent-violet)); }
  .head { flex: 1 1 200px; min-width: 0; }
  h1 { margin: 2px 0; font-size: 28px; }
  .meta { color: var(--amp-text-muted); font-size: 13px; }
  .actions { display: flex; gap: 8px; align-items: center; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .more { display: flex; align-items: center; gap: 12px; padding: 12px 6px; font-size: 13px; color: var(--amp-text-dim); }
  .link { background: none; border: 0; padding: 0; font: inherit; color: var(--amp-accent); text-decoration: underline; cursor: pointer; }
  .rows li { display: flex; align-items: center; gap: 12px; padding: 8px 6px; border-top: 1px solid var(--amp-line); }
  .rows li.missing .title { color: var(--amp-danger); }
  .n { width: 26px; text-align: right; color: var(--amp-text-dim); font-size: 13px; font-variant-numeric: tabular-nums; }
  .t { flex: 1; min-width: 0; }
  .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .artist { font-size: 13px; color: var(--amp-text-muted); }
  .calm { color: var(--amp-text-muted); padding: 8px 4px; }
  .calm p { margin: 4px 0 0; }
</style>
