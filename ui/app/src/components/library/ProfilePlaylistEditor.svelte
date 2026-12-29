<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog } from '@amp/kit'
  import { call } from '../../lib/engine'
  import { songInfos, type SongInfo } from '../../lib/songs'
  import SongVersions from './SongVersions.svelte'
  let picking = $state<number|null>(null)
  import SongPicker from './SongPicker.svelte'

  let { id, profile, close, saved }: { id: string, profile: string, close: () => void, saved: () => void } = $props()
  let revision = $state('')
  let name = $state('')
  let original = $state('')
  let busy = $state(true)
  let adding = $state(false)
  let note = $state('')
  let rows = $state<SongInfo[]>([])
  let count = $state(60)
  let alive = true
  onMount(() => { void load(); return () => { alive = false } })
  async function load() {
    busy = true
    note = ''
    revision = ''
    try {
      const result = await call<{ name: string, revision: string, song_ids: string[] }>('playlists','get',{ id, as_profile: profile, profile_edit: true })
      if (!alive) return
      const labels = await songInfos(result.song_ids.filter(Boolean))
      let next = 0
      rows = result.song_ids.map(song => song ? labels[next++] : { id: '', title: 'Unavailable on server', artist: '' })
      name = original = result.name
      revision = result.revision
    } catch (e) { note = (e as Error).message }
    finally { busy = false }
  }
  async function change(method: string, params: Record<string,unknown>) {
    if (!revision || busy) return
    busy = true
    try {
      await call('playlists',method,{ id, as_profile: profile, profile_edit: true, revision, ...params })
      if (!alive) return
      saved()
      adding = false
      await load()
    } catch (e) { note = (e as Error).message; busy = false }
  }
</script>

<Dialog open={picking === null} title="Edit playlist" onclose={close}>
  {#if busy}<p role="status">Syncing playlist…</p>{/if}
  {#if note}<p role="alert">{note}</p><button class="amp-btn" onclick={load} disabled={busy}>Reload</button>{/if}
  {#if revision}
    <div class="line"><input aria-label="Playlist name" class="amp-field" bind:value={name} disabled={busy}/>
      <button class="amp-btn" disabled={busy || !name.trim() || name === original} onclick={() => change('rename', { name })}>Rename</button>
    </div>
    <button class="amp-btn" disabled={busy || original !== name} onclick={() => adding = !adding}>{adding ? 'Back to playlist' : '+ Add songs'}</button>
    {#if adding}
      <p>Choose songs from the linked server.</p>
      <SongPicker disabled={busy || original !== name} onadd={ids => change('add', { ids })}/>
    {:else}
      {#each rows.slice(0,count) as song, index}
        <div class="line">
          <button class="version" disabled={busy || original !== name || !song.id} onclick={() => picking=index}>{index+1}. {song.title}<small>{song.artist}{song.id ? ' · Versions ›' : ''}</small></button>
          <button class="amp-btn" aria-label="Move {song.title} up" disabled={busy || original !== name || !index} onclick={() => change('move', { from:index, to:index-1 })}>↑</button>
          <button class="amp-btn" aria-label="Move {song.title} down" disabled={busy || original !== name || index + 1 === rows.length} onclick={() => change('move', { from:index, to:index+1 })}>↓</button>
          <button class="amp-btn" aria-label="Remove {song.title}" disabled={busy || original !== name} onclick={() => change('remove', { index })}>×</button>
        </div>
      {:else}<p>No songs yet.</p>{/each}
      {#if count < rows.length}<button class="amp-btn" onclick={() => count += 60}>Show more</button>{/if}
    {/if}
  {/if}
</Dialog>

{#if picking !== null && rows[picking]}
  <SongVersions current={rows[picking]} close={() => picking = null} choose={song => {
    const index = picking
    picking = null
    void change('replace_song',{position:index,song_id:song})
  }}/>
{/if}
<style>
  .version { background:none; color:inherit; border:0; text-align:left; cursor:pointer; font:inherit; }
  .line{display:flex;align-items:center;gap:5px;margin-block:10px}
  .version,input{flex:1;min-width:0;overflow-wrap:anywhere}
  small{display:block;opacity:.75}
  button{min-width:36px}
</style>
