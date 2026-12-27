<script lang="ts">
  // A heart and a ☰ menu for one song, used by Now playing and Up next: like it, add it to a
  // playlist or crate (or a new one), or load it on a DJ deck.
  import { onMount } from 'svelte'
  import { Dialog, MenuButton, type MenuItem } from '@amp/kit'
  import { call } from '../lib/engine'
  import { likes } from '../lib/likes.svelte'
  import { installed } from '../lib/modules.svelte'

  let { id, title, artist = '', size = 40, onsay }: { id: string, title: string, artist?: string, size?: 36 | 40 | 44, onsay?: (m: string) => void } = $props()

  interface Summary { id: string, name: string, smart: boolean, kind?: 'playlist' | 'smart' | 'crate' }
  let picking = $state(false)
  let lists: Summary[] = $state([])
  let fresh = $state('')
  let kind: 'playlist' | 'crate' = $state('playlist')
  let busy = $state(false)
  let note = $state('')
  const say = (m: string) => { note = m; onsay?.(m) }

  onMount(() => { void likes.load() })
  const liked = $derived(likes.has(id))
  async function heart() {
    try { say((await likes.toggle(id)) ? `Liked ${title}` : `Removed ${title} from Likes`) }
    catch (e) { say((e as Error).message || 'Couldn\'t change Likes.') }
  }

  async function openPicker() {
    picking = true; note = ''; fresh = ''
    try { lists = (await call<Summary[]>('playlists', 'list', {})).filter(l => !l.smart && l.kind !== 'smart') } catch { lists = [] }
  }
  async function addTo(l: Summary) {
    busy = true
    try { await call('playlists', 'add', { id: l.id, song_ids: [id] }); picking = false; say(`Added to ${l.name}`) }
    catch (e) { note = (e as Error).message } finally { busy = false }
  }
  async function addToNew() {
    const name = fresh.trim(); if (!name) return
    busy = true
    try {
      const r = await call<{ id: string }>('playlists', kind === 'crate' ? 'create_crate' : 'create', { name })
      await call('playlists', 'add', { id: r.id, song_ids: [id] })
      picking = false; say(`Made ${kind === 'crate' ? 'crate' : 'playlist'} ${name} with ${title}`)
    } catch (e) { note = (e as Error).message } finally { busy = false }
  }
  async function deck(d: 'a' | 'b') {
    try { await call('dj', 'load', { deck: d, song: id }); say(`Loaded on deck ${d.toUpperCase()}`) }
    catch (e) { say((e as Error).message || 'Couldn\'t load it on the deck.') }
  }
  import { sendStation, type Destination } from '../lib/songStation'
  let seed = $state<{ id: string, title: string } | null>(null)
  async function station(target: Destination) {
    if (!seed || busy) return
    busy = true
    note = ''
    try { await sendStation(seed, target); seed = null }
    catch (e) { say((e as Error).message) }
    finally { busy = false }
  }
  const hasDj = $derived(installed.has('dj'))
  const items = (): MenuItem[] => [
    { label: liked ? 'Unlike' : 'Like', onselect: heart },
    { label: 'Add to playlist or crate…', divider: true, onselect: openPicker },
    { label: 'Make Genius station…', onselect: () => { note = ''; seed = { id, title } } },
    ...(hasDj ? [
      { label: 'Load on DJ deck A', divider: true, onselect: () => deck('a') },
      { label: 'Load on DJ deck B', onselect: () => deck('b') },
    ] : []),
  ]
  const playlists = $derived(lists.filter(l => (l.kind ?? 'playlist') === 'playlist'))
  const crates = $derived(lists.filter(l => l.kind === 'crate'))
</script>

<span class="acts">
  <button class="heart" class:on={liked} aria-pressed={liked} aria-label={liked ? `Unlike ${title}` : `Like ${title}`} title={liked ? 'Liked' : 'Like'} onclick={heart}
    style:width="{size}px" style:height="{size}px">
    <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 20.5s-7.5-4.6-9.3-9.2C1.4 8 3.4 4.5 6.9 4.5c2 0 3.6 1.1 5.1 3 1.5-1.9 3.1-3 5.1-3 3.5 0 5.5 3.5 4.2 6.8-1.8 4.6-9.3 9.2-9.3 9.2z" /></svg>
  </button>
  <MenuButton label="Options for {title}" {title} subtitle={artist} {items} {size} />
</span>

<Dialog open={!!seed} title="Make Genius station" onclose={() => seed = null}>
  <p>Genius finds songs that sound like {seed?.title}. Your station is saved in Playlists.</p>
  {#if note}<p role="alert">{note}</p>{/if}
  <button class="amp-btn" disabled={busy} onclick={() => station('Player')}>Play in Player</button>
  {#if hasDj}
    <button class="amp-btn" disabled={busy} onclick={() => station('DJ')}>Send to DJ</button>
    <button class="amp-btn primary" disabled={busy} onclick={() => station('DJ AI')}>Send to DJ AI</button>
  {/if}
</Dialog>

<Dialog open={picking} title="Add {title} to…" onclose={() => (picking = false)}>
  {#if note}<p class="amp-help" role="status">{note}</p>{/if}
  {#if playlists.length}
    <div class="amp-label">Playlists</div>
    <ul class="pick">{#each playlists as l (l.id)}<li><button disabled={busy} onclick={() => addTo(l)}>{l.name}</button></li>{/each}</ul>
  {/if}
  {#if crates.length}
    <div class="amp-label">Crates</div>
    <ul class="pick">{#each crates as l (l.id)}<li><button disabled={busy} onclick={() => addTo(l)}>{l.name}</button></li>{/each}</ul>
  {/if}
  <div class="amp-label">New</div>
  <div class="newrow">
    <select class="amp-field" bind:value={kind} aria-label="Kind of new list"><option value="playlist">Playlist</option><option value="crate">Crate</option></select>
    <input class="amp-field" placeholder="Name" bind:value={fresh} onkeydown={e => e.key === 'Enter' && addToNew()} aria-label="New list name" />
    <button class="amp-btn primary" disabled={busy || !fresh.trim()} onclick={addToNew}>Create and add</button>
  </div>
</Dialog>

<style>
  .acts { display: inline-flex; align-items: center; gap: 4px; flex: none; }
  .heart { display: grid; place-items: center; padding: 0; border: 0; border-radius: 999px; background: transparent; color: var(--amp-text-soft); cursor: pointer; }
  .heart svg { width: 22px; height: 22px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linejoin: round; }
  .heart.on { color: var(--amp-danger); }
  .heart.on svg { fill: currentColor; }
  .heart:hover { background: var(--amp-raised-low); }
  .pick { list-style: none; margin: 0 0 10px; padding: 0; max-height: 240px; overflow-y: auto; }
  .pick button { width: 100%; text-align: left; padding: 10px 12px; border: 0; border-radius: 8px; background: transparent; color: var(--amp-text); font: inherit; cursor: pointer; }
  .pick button:hover { background: var(--amp-raised-low); }
  .newrow { display: flex; gap: 8px; flex-wrap: wrap; }
  .newrow input { flex: 1 1 160px; }
</style>
