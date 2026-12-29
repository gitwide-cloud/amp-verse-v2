<script lang="ts">
  import { onMount } from 'svelte'
  import { Dialog } from '@amp/kit'
  import AddFolderDialog from './AddFolderDialog.svelte'
  import { call } from '../lib/engine'
  import { songInfos } from '../lib/songs'

  type Source = { type:'Song' | 'Playlist', id:string, name?:string }
  type List = { id:string, name:string, kind?:string, smart:boolean }
  let { id, entries, folders, pending, generated, error, refresh, onfiles, onclose }: {
    id:string, entries?:Source[], folders:string[], pending:boolean, generated:boolean, error:string,
    refresh:()=>Promise<void>, onfiles:()=>void, onclose:()=>void
  } = $props()

  let lists = $state<List[]>([])
  let roots = $state<string[]>([])
  let titles = $state<Record<string,string>>({})
  let source = $state('')
  let browsing = $state(false)
  let busy = $state(false)
  let problem = $state('')
  let listError = $state('')
  let folderError = $state('')
  let limit = $state(100)
  const locked = $derived(busy || !entries)
  const chosen = $derived(new Set(entries?.filter(e => e.type === 'Playlist').map(e => e.id)))
  const byId = $derived(new Map(lists.map(l => [l.id,l])))
  const station = (l:List) => l.kind === 'smart' || l.smart

  onMount(() => {
    // The search on the Crates tab can filter every playlist out of its results.
    call<List[]>('playlists','list',{}).then(result => lists = result.filter(l => l.kind !== 'crate'))
      .catch(e => listError = e.message)
    call<string[]>('library','folders',{}).then(result => roots = result)
      .catch(e => folderError = e.message)
  })
  $effect(() => {
    const ids = entries?.slice(0,limit).filter(e => e.type === 'Song').map(e => e.id) ?? []
    if (!ids.length) return
    let active = true
    songInfos(ids).then(rows => {
      if (active) titles = Object.fromEntries(rows.map(song => [song.id,song.title]))
    }).catch(() => { /* IDs still identify unavailable files. */ })
    return () => { active = false }
  })

  async function save(method:string, params:object) {
    if (locked) return
    busy = true
    problem = ''
    try {
      await call('playlists',method,{ id,...params })
      source = ''
      await refresh()
    } finally { busy = false }
  }
  function change(method:string, params:object) {
    void save(method,params).catch(e => problem = e.message)
  }
</script>

<Dialog open={!browsing} title="Crate sources" width={540} onclose={() => { if (!busy) onclose() }}>
  <p class="amp-help">{generated ? 'Update the crate to apply source changes.' : 'Choose sources, then generate the crate to save the track order.'}</p>
  <div class="bar">
    <select class="amp-field" aria-label="Choose a crate source" bind:value={source} disabled={locked}>
      <option value="">Select a source…</option>
      {#each [false,true] as smart}
        <optgroup label={smart ? 'Stations' : 'Playlists'}>
          {#each lists.filter(l => station(l) === smart) as l (l.id)}
            <option disabled={chosen.has(l.id)} value={'list:'+l.id}>{l.name}</option>
          {/each}
        </optgroup>
      {/each}
      <optgroup label="Library folders">
        {#each roots as path}
          <option disabled={folders.includes(path)} value={'folder:'+path}>{path}</option>
        {/each}
      </optgroup>
    </select>
    <button class="amp-btn primary" disabled={locked || !source} onclick={() => source.startsWith('folder:')
      ? change('crate_add_folder',{folder:source.slice(7)})
      : change('crate_add_playlist',{playlist_id:source.slice(5)})}>Add</button>
  </div>
  <div class="bar">
    <button class="amp-btn" disabled={locked} onclick={onfiles}>Choose files</button>
    <button class="amp-btn" disabled={locked} onclick={() => browsing = true}>Browse folders</button>
  </div>
  {#if listError}<p class="amp-error">Playlists and stations · {listError}</p>{/if}
  {#if folderError}<p class="amp-error">Folders · {folderError}</p>{/if}
  {#if problem}<p role="alert" class="amp-error">{problem}</p>{/if}
  <strong>Selected sources</strong>
  {#if !entries && error}
    <p role="alert" class="amp-error">{error}</p>
    <button class="amp-btn" onclick={refresh}>Try again</button>
  {:else if !entries}<small>Refreshing sources…</small>
  {:else if !entries.length && !folders.length}<small>No sources yet.</small>
  {:else}
    {#each entries.slice(0,limit) as entry,i}
      {@const list = byId.get(entry.id)}
      {@const label = entry.type === 'Song' ? titles[entry.id] ?? entry.name ?? entry.id : list?.name ?? entry.name ?? entry.id}
      <div class="row">
        <span><small>{entry.type === 'Song' ? 'File' : list && station(list) ? 'Station' : 'Playlist'}</small>{label}</span>
        <button class="amp-btn small" aria-label="Move {label} up" disabled={locked || !i} onclick={() => change('move',{from:i,to:i-1})}>↑</button>
        <button class="amp-btn small" aria-label="Remove {label}" disabled={locked} onclick={() => change('remove',{positions:[i]})}>Remove</button>
      </div>
    {/each}
    {#if entries.length > limit}<button class="amp-btn" onclick={() => limit += 100}>Show more sources</button>{/if}
    {#each folders as folder}
      <div class="row">
        <span><small>Folder</small>{folder}</span>
        <button class="amp-btn small" disabled={locked} aria-label="Remove {folder}" onclick={() => change('crate_remove_folder',{folder})}>Remove</button>
      </div>
    {/each}
  {/if}
  {#snippet actions()}
    {#if pending}<small>Changes pending</small>{/if}
    <button class="amp-btn primary" disabled={busy} onclick={onclose}>Done</button>
  {/snippet}
</Dialog>
{#if browsing}
  <AddFolderDialog open={true} title="Add a crate folder" confirm="Add folder"
    note="Choose a folder or subfolder already indexed in your music library."
    onpick={folder => save('crate_add_folder',{folder})} onclose={() => browsing = false}/>
{/if}

<style>
  .row, .bar { display:flex; align-items:center; gap:8px; flex:none }
  .bar { flex-wrap:wrap }
  .row { border-top:1px solid var(--amp-line); padding-top:10px }
  .row span, select { min-width:0; flex:1; overflow-wrap:anywhere }
  small { display:block; color:var(--amp-text-soft); margin-right:auto; align-self:center }
  p { margin:0; overflow-wrap:anywhere }
  @media (max-width:720px) { button,select { min-height:44px } }
</style>
