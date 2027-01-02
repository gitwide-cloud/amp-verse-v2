<script lang="ts">
  import { onMount } from 'svelte'
  import { icq, errorText } from './api'
  import { tracks, type Manifest, type Page, type List } from './profilePage'
  import { songInfos, type SongInfo } from '../../lib/songs'
  import { player } from '../../lib/player.svelte'
  import { call, EngineError } from '../../lib/engine'
  let { owner, mine }: {owner:string, mine:boolean} = $props()
  let page = $state<Page>()
  let error = $state('')
  let busy = $state(false)
  let selected = $state('')
  let copying = $state(false)
  let copied = $state('')
  let receipt = $state('')
  async function copy(item: List) {
    copying = true
    error = ''
    try {
      const result = await call<{available?:number,missing?:number}>('playlists', 'copy', { id: item.id, from_profile: owner })
      receipt = result?.missing ? `Copied to Library · ${result.available} available · ${result.missing} missing` : 'Copied to Library'
      copied = item.id
    } catch (e) { error = errorText(e) }
    finally { copying = false }
  }
  let songs = $state<SongInfo[]>([])
  let offset = $state(0), total = $state(0)
  let revision = ''
  let books = $state<{id:string,title:string,author?:string}[]>([])
  let active = true
  onMount(() => { void load(); return () => { active = false } })
  async function load() {
    error = ''
    try {
      page = await icq<Page>('page',{owner})
      // Resolve only books the viewer can open. Never request the owner's reading history.
      for (const id of page.books) {
        if (!active) return
        const result = await call<{book:{title:string,author?:string}}>('bookshelf','get',{id}).catch(() => null)
        if (result?.book) books.push({id,title:result.book.title,author:result.book.author})
      }
    } catch(e) {
      if (!mine && e instanceof EngineError && e.code === 'denied') page = { lists: [], books: [] }
      else error = errorText(e)
    }
  }
  async function expand(item:List, more=false) {
    error = ''
    if (!more) {
      copied = ''
      if (selected === item.id) { selected = ''; return }
      selected = item.id
      songs = []
      total = offset = 0
    }
    busy = true
    try {
      const part = await icq<Manifest>('m3u',{owner,id:item.id,offset})
      if (more && revision !== part.revision) {
        songs = []; total = 0
        throw Error('List changed. Close and reopen this card.')
      }
      songs.push(...await songInfos(tracks(part)))
      revision = part.revision
      offset += part.count
      total = part.total
    } catch(e) { error = errorText(e) }
    finally { busy = false }
  }
  async function bookAction(id:string, remove=false) {
    try {
      if (remove) {
        await icq('recommend',{id,on:false})
        books = books.filter(b => b.id !== id)
      } else await call('bookshelf','play',{id,from_server:true})
    } catch(e) { error = errorText(e) }
  }
</script>

{#if error}<p role="alert">{error}</p>{/if}
{#if page}
  {#each ['Playlists','Crates','Stations'] as group}
    {@const items = page.lists.filter(i => (i.smart ? 'Stations' : i.kind === 'crate' ? 'Crates' : 'Playlists') === group)}
    <h3>{group}</h3>
    {#if items.length}
      {#each items as item (item.id)}
        <section>
          <button class="summary" disabled={busy || copying} aria-expanded={selected===item.id} onclick={() => expand(item)}>
            <span>{item.name}</span><small>M3U {selected===item.id ? '▴' : '▾'}</small>
          </button>
          {#if selected===item.id}
            {#if songs.length || (!busy && !error)}
              {@const label = item.smart ? 'Copy current songs to a playlist' : item.kind === 'crate' ? 'Copy crate' : 'Copy playlist'}
              <div class="actions">
                {#if songs.length}<button class="amp-btn small" onclick={() => player.playList({id:item.id,as_profile:owner}, item.smart ? 'smart' : item.kind === 'crate' ? 'crate' : 'playlist', item.name).catch(e => error = errorText(e))}>Play list</button>{/if}
                <button class="amp-btn small copy" title={label} aria-label={label} disabled={copying || copied === item.id} onclick={() => copy(item)}>
                  <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
                    <rect x="2" y="2" width="16" height="16" rx="3"/>
                    <path d="M18 6h1a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3v-1"/>
                  </svg>
                </button>
                <small role="status">{copying ? 'Copying…' : copied === item.id ? receipt : ''}</small>
              </div>
              {#if songs.length}<ol>{#each songs as s}<li>{s.title} <small>{s.artist}</small></li>{/each}</ol>
              {:else}<p>No songs are available to play. You can still copy this list.</p>{/if}
            {/if}
            {#if busy}<p role="status">Loading songs…</p>
            {:else if offset < total}<button class="amp-btn small" onclick={() => expand(item,true)}>Show more</button>{/if}
          {/if}
        </section>
      {/each}
    {:else}
      <p>No {group.toLowerCase()} shared.</p>
    {/if}
  {/each}
  <h3>Recommendations</h3>
  {#if books.length}
    <div class="shelf">
      {#each books as book (book.id)}
        <div><button class="book" onclick={() => bookAction(book.id)}>{book.title}<small>{book.author ?? ''}</small></button>
          {#if mine}<button class="amp-btn small" onclick={() => bookAction(book.id,true)}>Remove</button>{/if}
        </div>
      {/each}
    </div>
  {:else if !page.books.length}<p>No book recommendations shared.</p>
  {:else}<p>No recommendations available.</p>{/if}
{:else if error}
  <button class="amp-btn small" onclick={load}>Try again</button>
{:else}<p role="status">Loading profile…</p>{/if}

<style>
  .actions {display:flex;align-items:center;gap:8px;flex-wrap:wrap}
  .actions .copy {width:40px;height:40px;padding:0;color:var(--amp-accent)}
  section {border:1px solid var(--amp-border);border-radius:10px;padding:8px;margin:6px 0}
  .summary,.book {display:flex;justify-content:space-between;gap:10px;text-align:left;width:100%;background:none;border:0;color:inherit;font:inherit;padding:9px;cursor:pointer;overflow-wrap:anywhere}
  small {opacity:.8;display:block;flex:none}
  ol {max-height:35vh;overflow:auto;padding-left:36px}
  li {padding:6px;overflow-wrap:anywhere}
  .shelf {display:flex;gap:10px;overflow:auto;padding:10px;background:var(--amp-panel);border-bottom:9px solid color-mix(in srgb,var(--amp-accent) 32%,var(--amp-panel))}
  .book {flex-direction:column;width:116px;min-height:158px;background:linear-gradient(140deg,var(--amp-panel),color-mix(in srgb,var(--amp-accent) 38%,var(--amp-panel)));border-left:5px solid var(--amp-border);color:var(--amp-text);font-family:Georgia,serif}
</style>
