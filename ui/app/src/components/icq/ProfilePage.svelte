<script lang="ts">
  import { onMount } from 'svelte'
  import { icq, errorText } from './api'
  import { tracks, type Manifest, type Page, type List } from './profilePage'
  import { songInfos, type SongInfo } from '../../lib/songs'
  import { player } from '../../lib/player.svelte'
  import { call } from '../../lib/engine'
  let { owner, mine }: {owner:string, mine:boolean} = $props()
  let page = $state<Page>()
  let error = $state('')
  let busy = $state(false)
  let selected = $state('')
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
    } catch(e) { error = errorText(e) }
  }
  async function expand(item:List, more=false) {
    error = ''
    if (!more) {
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
    {#if items.length}
      <h3>{group}</h3>
      {#each items as item (item.id)}
        <section>
          <button class="summary" disabled={busy} aria-expanded={selected===item.id} onclick={() => expand(item)}>
            <span>{item.name}</span><small>M3U {selected===item.id ? '▴' : '▾'}</small>
          </button>
          {#if selected===item.id}
            {#if songs.length}
              <button class="amp-btn small" onclick={() => player.playList({id:item.id,as_profile:owner}).catch(e => error = errorText(e))}>Play list</button>
              <ol>{#each songs as s}<li>{s.title} <small>{s.artist}</small></li>{/each}</ol>
            {:else if !busy && !error}<p>No available songs.</p>{/if}
            {#if busy}<p role="status">Loading songs…</p>
            {:else if offset < total}<button class="amp-btn small" onclick={() => expand(item,true)}>Show more</button>{/if}
          {/if}
        </section>
      {/each}
    {/if}
  {/each}
  {#if books.length}
    <h3>Recommendations</h3>
    <div class="shelf">
      {#each books as book (book.id)}
        <div><button class="book" onclick={() => bookAction(book.id)}>{book.title}<small>{book.author ?? ''}</small></button>
          {#if mine}<button class="amp-btn small" onclick={() => bookAction(book.id,true)}>Remove</button>{/if}
        </div>
      {/each}
    </div>
  {:else if !page.lists.length}<p>No public lists or available recommendations.</p>{/if}
{:else if !error}<p role="status">Loading profile…</p>{/if}

<style>
  section {border:1px solid #8885;border-radius:10px;padding:8px;margin:6px 0}
  .summary,.book {display:flex;justify-content:space-between;gap:10px;text-align:left;width:100%;background:none;border:0;color:inherit;font:inherit;padding:9px;cursor:pointer;overflow-wrap:anywhere}
  small {opacity:.8;display:block;flex:none}
  ol {max-height:35vh;overflow:auto;padding-left:36px}
  li {padding:6px;overflow-wrap:anywhere}
  .shelf {display:flex;gap:10px;overflow:auto;padding:10px;background:#21160e;border-bottom:9px solid #563920}
  .book {flex-direction:column;width:116px;min-height:158px;background:linear-gradient(140deg,#503629,#99573a);border-left:5px solid #341d18;color:white;font-family:Georgia,serif}
</style>