<script lang="ts">
  // Library › Songs, right side (issue 360): the playlist you're adding to. + on a song row or a
  // drop here adds; drag the handles to reorder; ✕ removes. Changes save as you make them.
  import { onMount } from 'svelte'
  import { Menu } from '@amp/kit'
  import { call, listen } from '../../lib/engine'
  import { songInfos, type SongInfo } from '../../lib/songs'
  import { target } from '../../lib/target.svelte'
  import { dj } from '../../lib/dj.svelte'
  import SongArt from './SongArt.svelte'

  interface Summary { id: string, name: string, smart: boolean, kind?: string }
  let lists: Summary[] = $state([])
  let rows: SongInfo[] = $state([])
  let count = $state(0)
  let note = $state('')
  let busy = $state(false)
  let switching = $state(false)
  let card: HTMLButtonElement | undefined = $state()
  let naming = $state(false)
  let newName = $state('')
  let dragFrom: number | null = $state(null)
  let over: number | null = $state(null)
  let hot = $state(false)

  const editable = (l: Summary) => !l.smart && (l.kind ?? 'playlist') === 'playlist'
  const current = $derived(lists.find(l => l.id === target.id) ?? null)

  async function loadLists() {
    try {
      lists = await call<Summary[]>('playlists', 'list', {})
      if (!target.id || !lists.some(l => l.id === target.id)) target.set(lists.find(editable)?.id ?? null)
    } catch { lists = [] }
  }
  async function loadRows() {
    const id = target.id
    if (!id) { rows = []; count = 0; return }
    try {
      const d = await call<{ song_ids: string[], songs?: { id: string, title: string, artist: string | null }[] }>('playlists', 'get', { id, with_songs: 50 })
      if (id !== target.id) return
      count = d.song_ids.length
      rows = await songInfos(d.song_ids.slice(0, 50), d.songs?.map(s => ({ ...s, artist: s.artist ?? null })))
    } catch (e) { note = (e as Error).message }
  }
  onMount(() => { void loadLists(); return listen(['playlists.changed'], () => { void loadLists(); void loadRows() }) })
  $effect(() => { target.id; target.version; void loadRows() })

  async function act(fn: () => Promise<unknown>) { busy = true; note = ''; try { await fn() } catch (e) { note = (e as Error).message } finally { busy = false } }
  const remove = (i: number) => act(async () => { await call('playlists', 'remove', { id: target.id, positions: [i] }); target.version++ })
  async function create() {
    const name = newName.trim(); if (!name) return
    await act(async () => { const r = await call<{ id: string }>('playlists', 'create', { name }); naming = false; newName = ''; await loadLists(); target.set(r.id) })
  }
  function drop(e: DragEvent, to: number | null) {
    e.preventDefault(); hot = false; over = null
    const songs = e.dataTransfer?.getData('application/x-amp-songs')
    if (songs) { void act(() => target.add(JSON.parse(songs))); return }
    const from = dragFrom; dragFrom = null
    if (from == null || to == null || from === to) return
    void act(async () => { await call('playlists', 'move', { id: target.id, from, to }); target.version++ })
  }
  const toDj = () => act(async () => {
    if (!current) return
    const source = current as Parameters<typeof dj.selectSource>[0]
    await dj.openAi(source.id, source.kind ?? (source.smart ? 'smart' : 'playlist'), dj.prefs.style)
  })
</script>

<section class="mini" aria-label="Adding to">
  <div class="top"><span class="amp-label">Songs go to</span>
    <button class="plus" aria-label="New playlist" onclick={() => (naming = !naming)}>+</button></div>
  {#if naming}
    <div class="newrow">
      <input class="amp-field" placeholder="New playlist name" bind:value={newName} onkeydown={e => e.key === 'Enter' && create()} />
      <button class="amp-btn primary" disabled={busy || !newName.trim()} onclick={create}>Create</button>
    </div>
  {/if}
  {#if current}
    <button class="card" bind:this={card} aria-haspopup="menu" aria-expanded={switching} onclick={() => (switching = !switching)}>
      <SongArt id={current.id} title={current.name} size={48} />
      <span class="t"><b>{current.name}</b><small>{count.toLocaleString()} {count === 1 ? 'song' : 'songs'}</small></span>
      <span class="chev" aria-hidden="true">▾</span>
    </button>
    {#if switching && card}
      <Menu anchor={card} title="Add songs to" width={280} onclose={() => (switching = false)}
        items={lists.filter(editable).map(l => ({ label: (l.id === target.id ? '✓ ' : '') + l.name, onselect: () => target.set(l.id) }))} />
    {/if}
    <ol class="rows">
      {#each rows as r, i (i + r.id)}
        <li class:over={over === i} draggable="true"
          ondragstart={e => { dragFrom = i; e.dataTransfer?.setData('text/plain', r.title) }}
          ondragover={e => { e.preventDefault(); over = i }} ondragleave={() => { if (over === i) over = null }}
          ondrop={e => drop(e, i)} ondragend={() => { dragFrom = null; over = null }}>
          <span class="grip" aria-hidden="true">⠿</span>
          <SongArt id={r.id} title={r.title} size={34} />
          <span class="t"><b>{r.title}</b><small>{r.artist}</small></span>
          <button class="x" aria-label="Remove {r.title}" disabled={busy} onclick={() => remove(i)}>✕</button>
        </li>
      {/each}
    </ol>
    {#if count > rows.length}<p class="dim">+ {(count - rows.length).toLocaleString()} more</p>{/if}
    <div class="drop" class:hot role="region" aria-label="Drop songs here"
      ondragover={e => { e.preventDefault(); hot = true }} ondragleave={() => (hot = false)} ondrop={e => drop(e, null)}>
      Drop songs here, or press + on a song
    </div>
    {#if note}<p class="amp-error" role="status">{note}</p>{/if}
    <div class="foot">
      <a class="link" href="#/library/playlists">Open in Playlists ›</a>
      {#if count}<button class="amp-btn primary" disabled={busy} onclick={toDj}>Send to DJ AI</button>{/if}
    </div>
  {:else}
    <p class="dim">No playlist to add to yet. Press + to make one.</p>
  {/if}
</section>

<style>
  .mini { display: flex; flex-direction: column; gap: 12px; }
  .top { display: flex; align-items: center; justify-content: space-between; }
  .plus { width: 30px; height: 30px; border-radius: 8px; border: 1px solid var(--amp-border); background: none; color: var(--amp-text); font-size: 18px; cursor: pointer; }
  .plus:hover { border-color: var(--amp-accent); color: var(--amp-accent); }
  .newrow { display: flex; gap: 8px; }
  .newrow input { flex: 1; min-width: 0; }
  .card { display: flex; align-items: center; gap: 12px; width: 100%; padding: 10px; border-radius: var(--amp-radius-md); border: 1px solid var(--amp-accent); background: color-mix(in srgb, var(--amp-accent) 10%, transparent); color: var(--amp-text); text-align: left; cursor: pointer; font: inherit; }
  .t { flex: 1; min-width: 0; display: flex; flex-direction: column; }
  .t b, .t small { white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .t small { color: var(--amp-text-muted); font-size: 12px; }
  .chev { color: var(--amp-text-muted); }
  .rows { list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; }
  .rows li { display: flex; align-items: center; gap: 10px; padding: 6px 4px; border-top: 1px solid var(--amp-line); font-size: 13px; }
  .rows li.over { box-shadow: inset 0 2px 0 var(--amp-accent); }
  .grip { color: var(--amp-text-dim); cursor: grab; }
  .x { border: 0; background: none; color: var(--amp-text-dim); cursor: pointer; font-size: 13px; padding: 4px 6px; border-radius: 6px; }
  .x:hover { color: var(--amp-danger); background: var(--amp-raised-low); }
  .drop { padding: 16px; border: 2px dashed var(--amp-border); border-radius: var(--amp-radius-md); text-align: center; color: var(--amp-text-muted); font-size: 13px; }
  .drop.hot { border-color: var(--amp-accent); color: var(--amp-accent); }
  .foot { display: flex; align-items: center; justify-content: space-between; gap: 8px; }
  .link { color: var(--amp-accent); text-decoration: none; font-weight: 600; font-size: 13px; }
  .dim { color: var(--amp-text-muted); margin: 0; font-size: 13px; }
</style>
