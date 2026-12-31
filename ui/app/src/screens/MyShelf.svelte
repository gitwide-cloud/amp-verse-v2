<script lang="ts">
  import type { SongRow } from '@amp/api/library'
  import { roster } from '../lib/profiles'
  import { player } from '../lib/player.svelte'
  import { installed } from '../lib/modules.svelte'
  import { likes } from '../lib/likes.svelte'
  import { recent, historyRevision } from '../lib/shelf.svelte'
  import { sendStation } from '../lib/songStation'
  import { djSourceRows } from '../lib/djSources'
  import { call, listen } from '../lib/engine'
  import { coverBackground } from '../lib/shelfCovers'
  import SongArt from '../components/library/SongArt.svelte'

  type Book = {id:string,title:string,author:string|null,cover:string|null,position:number,duration:number,last_played:number|null,finished:boolean,locked:boolean}
  type Pref = {liked?:boolean,hidden?:boolean,stars?:number}
  type Item = {key:string,id:string,title:string,by:string|null,time:number,book?:Book,song?:SongRow}
  const owner = $derived($roster.rows?.find(p=>p.me || p.this_device)?.id)
  const storage = $derived('amp.shelf.' + (owner || 'local'))
  const enabled = $derived(installed.has('bookshelf'))
  let prefs = $state<Record<string,Pref>>({})
  let books = $state.raw<Book[]>([])
  let songs = $state.raw<SongRow[]>([])
  let tab = $state('Overview'), query = $state(''), error = $state(''), open = $state('')
  const history = $derived.by(()=>{ historyRevision.value; return new Map(recent(owner).map(p=>[p.id,p.time])) })
  function fail(e:unknown){ error = (e as Error).message || 'Could not update My Shelf.' }
  $effect(()=>{
    const key = storage
    prefs = {}
    open = ''
    try { prefs = JSON.parse(localStorage.getItem(key) || '{}') || {} } catch(e){fail(e)}
    books = []
    if (!enabled) return
    let version = 0
    async function refresh(){
      const v = ++version
      try {
        const result = await call<Book[]>('bookshelf','list',{})
        if(v===version) books = result.filter(b=>!b.locked)
      } catch(e){if(v===version) fail(e)}
    }
    void refresh()
    const stop = listen(['bookshelf.changed'],refresh)
    return ()=>{version++;stop()}
  })
  const songKeys = $derived(JSON.stringify([...new Set([...history.keys(), ...likes.favorites, ...Object.keys(prefs).filter(k=>k.startsWith('s:')).map(k=>k.slice(2))])]))
  $effect(()=>{
    const ids = JSON.parse(songKeys) as string[]
    let live = true
    songs = []
    void (async()=>{
      for(let i=0;live && i<ids.length;i+=100){
        const rows = await djSourceRows<SongRow>(ids.slice(i,i+100))
        if(live) songs = [...songs,...rows]
      }
    })().catch(fail)
    return ()=>{live=false}
  })
  function update(item:Item,change:Pref){
    const next = {...prefs,[item.key]:{...prefs[item.key],...change}}
    try {localStorage.setItem(storage,JSON.stringify(next));prefs=next;open=''} catch(e){fail(e)}
  }
  const items = $derived<Item[]>([
    ...books.map(book=>({key:'b:'+book.id,id:book.id,title:book.title,by:book.author,time:(book.last_played||0)*1000,book})),
    ...songs.map(song=>({key:'s:'+song.id,id:song.id,title:song.title,by:song.artist,time:history.get(song.id)||0,song}))
  ].filter(i=>(i.title+' '+(i.by||'')).toLowerCase().includes(query.trim().toLowerCase())).sort((a,b)=>b.time-a.time))
  const reading = $derived(items.filter(i=>i.book && i.book.position>0 && !i.book.finished && !prefs[i.key]?.hidden))
  const played = $derived(items.filter(i=>i.time))
  const seed = $derived(played.find(i=>i.song))
  function liked(i:Item){return i.book ? !!prefs[i.key]?.liked : likes.has(i.id)}
  const favorites = $derived(items.filter(liked))
  function play(i:Item){error='';void (i.book ? call('bookshelf','play',{id:i.id}) : player.playSongs([i.id],0,false)).catch(fail)}
  async function finish(b:Book){
    try {
      await call('bookshelf','set_finished',{id:b.id,finished:!b.finished})
      books=books.map(x=>x.id===b.id?{...x,finished:!b.finished}:x)
      open=''
    } catch(e){fail(e)}
  }
</script>

{#snippet heart(i:Item)}
  <button class:gold={liked(i)} aria-pressed={liked(i)} aria-label={'Favorite '+i.title} onclick={()=>i.book?update(i,{liked:!liked(i)}):likes.toggle(i.id).catch(fail)}>{liked(i)?'♥':'♡'}</button>
{/snippet}
{#snippet art(i:Item)}
  {#if i.book}<span class="cover" style:background={coverBackground(i.book)}>{i.book.cover?'':i.title}</span>
  {:else}<SongArt id={i.id} title={i.title} art={i.song?.art ?? null}/>{/if}
{/snippet}
{#snippet menu(i:Item)}
  <div class="menu">
    {#if i.book}
      {@const b=i.book}
      <button onclick={()=>finish(b)}>{b.finished?'Mark unfinished':'Mark finished'}</button>
      <button onclick={()=>update(i,{hidden:!prefs[i.key]?.hidden})}>{prefs[i.key]?.hidden?'Restore to reading':'Remove from reading'}</button>
    {/if}
    <div>Rate {i.book?'book':'song'}
      {#each [1,2,3,4,5] as n}<button class:gold={(prefs[i.key]?.stars||0)>=n} aria-label={n+' stars for '+i.title} onclick={()=>update(i,{stars:prefs[i.key]?.stars===n?0:n})}>★</button>{/each}
    </div>
  </div>
{/snippet}
{#snippet rows(list:Item[], prefix='main')}
  <div class="panel">
    {#each list as i (i.key)}
      <div class="line">
        <button class="start" onclick={()=>play(i)}>{@render art(i)}<b>{i.title}<small>{i.by} · {i.book?'Book':'Song'}</small></b></button>
        {#if i.time}<small>{new Date(i.time).toLocaleDateString(undefined,{month:'short',day:'numeric'})}</small>{/if}
        {@render heart(i)}
        <button class="gold" aria-label={'Rate '+i.title} onclick={()=>open=open===prefix+i.key?'':prefix+i.key}>{prefs[i.key]?.stars||'Rate'} ★</button>
        <button aria-label={'Options for '+i.title} onclick={()=>open=open===prefix+i.key?'':prefix+i.key}>•••</button>
      </div>
      {#if open===prefix+i.key}{@render menu(i)}{/if}
    {:else}<p>{query?'No matches.':'Nothing here yet.'}</p>{/each}
  </div>
{/snippet}
<div class="page">
  <div class="grid">
    <section>
      <header><h1>My Shelf</h1><input type="search" class="amp-field" placeholder="Search my shelf" aria-label="Search my shelf" bind:value={query}/></header>
      <nav>{#each ['Overview','History','Favorites','Books','Ratings'] as t}<button aria-pressed={tab===t} onclick={()=>{tab=t;open=''}}>{t}</button>{/each}</nav>
      {#if error}<p role="alert">{error}</p>{/if}
      {#if tab==='Overview'}
        {#if enabled}
          <h2>Continue reading</h2>
          <div class="rail">
            {#each reading.slice(0,6) as i}
              {@const pct=Math.min(100,Math.round(100*i.book!.position/(i.book!.duration||Infinity)))}
              <article class="panel">
                <button class="resume" onclick={()=>play(i)}>{@render art(i)}<b>{i.title}<small>{i.by}</small></b></button>
                <progress value={pct} max="100" aria-label={i.title}></progress>
                <div class="line"><button class="gold" onclick={()=>play(i)}>▶ {pct}%</button>{@render heart(i)}<button aria-label={'Reading options for '+i.title} onclick={()=>open=open==='read'+i.key?'':'read'+i.key}>•••</button></div>
              </article>
            {:else}<a href="#/bookshelf">Open Bookshelf to start reading ›</a>{/each}
          </div>
          {#each reading as i}{#if open==='read'+i.key}{@render menu(i)}{/if}{/each}
        {/if}
        <h2>Recently played</h2>{@render rows(played.slice(0,4))}
        <h2>Favorites</h2>{@render rows(favorites.slice(0,4),'fav')}
      {:else if tab==='History'}{@render rows(played)}
      {:else if tab==='Books'}<p>Removing a book from reading keeps your progress. Restore it here.</p>{@render rows(items.filter(i=>i.book))}
      {:else if tab==='Favorites'}{@render rows(favorites)}
      {:else}{@render rows(items.filter(i=>prefs[i.key]?.stars).sort((a,b)=>(prefs[b.key].stars||0)-(prefs[a.key].stars||0)))}{/if}
    </section>
    <aside class="panel">
      <h2>Genius Insights</h2>
      {#if seed}
        {@const song=seed}
        <h3>Because you played {song.title}</h3>
        <button class="amp-btn primary" onclick={()=>sendStation(song,'Player').catch(fail)}>Create & play similar station</button>
        {#each played.filter(i=>i.time<Date.now()-7*86400000).slice(0,1) as i}
          <h3>Worth revisiting</h3>
          <button class="start" onclick={()=>play(i)}>{@render art(i)}<b>{i.title}<small>{i.by}</small></b>▶</button>
        {/each}
      {:else}<p>Play a song for a station suggestion.</p>{/if}
      <a href="#/library/stations">Your stations ›</a>
    </aside>
  </div>
</div>

<style>
  .page{container-type:inline-size;padding:14px clamp(10px,2vw,24px) 32px}
  .grid{display:grid;grid-template-columns:minmax(0,1fr) 330px;gap:20px;align-items:start}
  header,nav,.rail,.line,.start,.resume,.menu{display:flex;align-items:center;gap:8px}
  header{justify-content:space-between}input{max-width:50%}
  nav,.rail{overflow-x:auto;padding:8px 0;scrollbar-width:thin}
  h1,h2,h3{margin:12px 0;font-weight:750}h1{font-size:24px}h2{font-size:19px}h3{font-size:16px}
  .panel,.menu{border:1px solid var(--amp-line);border-radius:12px;background:var(--amp-bg);padding:0 10px}
  aside.panel{padding:10px 14px 20px}aside h3{border-top:1px solid var(--amp-line);padding-top:16px}
  button{border:0;background:none;color:inherit;font:inherit;cursor:pointer;min-height:38px;padding:4px;font-weight:600}
  nav button,.menu button{font-size:14px}nav button{border:1px solid var(--amp-line);border-radius:30px;padding:5px 14px}
  nav button[aria-pressed=true]{background:var(--amp-accent);color:var(--amp-on-accent)}
  button:hover,a,.gold{color:var(--amp-accent)}
  a{display:block;margin:12px 0}
  .line{justify-content:space-between;font-size:14px}.line+.line{border-top:1px solid var(--amp-line)}
  .start,b{flex:1;min-width:0;text-align:left}b,small{overflow:hidden;white-space:nowrap;text-overflow:ellipsis}
  small,p{color:var(--amp-text-soft);font-weight:400;display:block}
  .cover{display:block;width:32px;height:42px;overflow:hidden;font-size:9px;border-radius:4px;color:white;flex:none}
  article{flex:0 0 calc(33.333% - 28px);min-width:110px}
  .resume{width:100%;padding:8px 0}.resume .cover{width:42%;height:120px;font:600 14px Georgia;padding:8px;box-sizing:border-box}
  .resume b{white-space:normal;overflow-wrap:anywhere}
  progress{width:100%;height:6px;accent-color:var(--amp-accent)}
  .menu{flex-wrap:wrap;padding:6px;background:var(--amp-panel)}
  @container(max-width:900px){.grid{grid-template-columns:minmax(0,1fr)}nav button{font-size:12px;padding:4px 8px}.line,nav{gap:3px}}
  @container(max-width:580px){.resume b{display:none}.resume .cover{width:100%;height:145px}article.panel{padding:0 4px;min-width:115px}.line button{min-width:28px;white-space:nowrap;padding:2px;font-size:13px}.line>small{font-size:11px}}
</style>
