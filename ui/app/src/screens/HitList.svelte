<script lang="ts">
  import {onMount} from 'svelte'
  import {call,listen} from '../lib/engine'
  import {roster} from '../lib/profiles'
  import {recent} from '../lib/shelf.svelte'
  import {likes} from '../lib/likes.svelte'
  import {type Wish,type Row,identity,youtube,find,resolve,wanted} from '../lib/hits'
  const owner=$derived($roster.rows?.find(p=>p.me||p.this_device)?.id)
  const storage=$derived('amp.wishlist.'+(owner||'local'))
  let saved=$state<Wish[]>([]),dismissed=$state<string[]>([]),missing=$state<Wish[]>([]),picks=$state<Wish[]>([])
  let tab=$state('Missing tracks'),query=$state(''),artist=$state(''),title=$state(''),version=$state(''),note=$state(''),busy=$state(false),editing=$state(false)
  const match=(w:Wish)=>[w.artist,w.title,w.playlist].join(' ').toLowerCase().includes(query.trim().toLowerCase())
  const isVersion=(w:Wish)=>/\b(remix|edit|live|extended|acoustic|clean|instrumental|remaster(?:ed)?)\b/i.test(w.title)
  const gaps=$derived([...missing,...saved.filter(w=>!isVersion(w))])
  const visible=$derived((tab==='Missing tracks'?gaps:saved.filter(isVersion)).filter(match))
  const suggestions=$derived(picks.filter(w=>match(w)&&![...saved,...missing].some(x=>identity(x)===identity(w))&&!dismissed.includes(identity(w))))
  function write(items:Wish[],hidden=dismissed){
    localStorage.setItem(storage,JSON.stringify({items,hidden}))
    saved=items;dismissed=hidden
  }
  function fail(e:unknown){note=(e as Error).message}
  async function run(fn:()=>Promise<void>){
    if(busy)return
    busy=true;note=''
    try{await fn()}catch(e){fail(e)}finally{busy=false}
  }
  let generation=0
  async function refresh(){
    const v=++generation
    try{
      const rows=await wanted()
      if(v!==generation)return
      missing=rows
      picks=[]
      for(const w of [...saved,...rows]){
        if(v!==generation)return
        const result=await resolve(w)
        if(v!==generation)return
        if(!result){
          if(w.key)missing=missing.filter(x=>x.key!==w.key)
          else write(saved.filter(x=>identity(x)!==identity(w)))
          note='Matched '+w.title+' in your library.'
        }
      }
    }catch(e){if(v===generation)fail(e)}
  }
  $effect(()=>{
    const key=storage
    saved=[];dismissed=[];picks=[];note=''
    try{const data=JSON.parse(localStorage.getItem(key)||'{}');saved=data.items||[];dismissed=data.hidden||[]}catch(e){fail(e)}
    void refresh()
    let timer:ReturnType<typeof setTimeout>
    const stop=listen(['library.changed','playlists.changed'],()=>{clearTimeout(timer);timer=setTimeout(refresh,1200)})
    return ()=>{stop();clearTimeout(timer);generation++}
  })
  onMount(()=>{
    const id=location.hash.split('/')[3]
    if(id)void run(async()=>{
      const row=(await call<{songs:Row[]}>('library','songs_by_ids',{ids:[decodeURIComponent(id)]})).songs[0]
      if(!row)throw Error('Song unavailable')
      title=row.title;artist=row.artist||'';version='Extended mix';editing=true;tab='Alternate versions'
    })
  })
  async function add(w:Wish){
    const key=storage
    if((await find(w)).length){note='Already in your library.';return}
    if(storage!==key)return
    if([...missing,...saved].some(x=>identity(x)===identity(w))){note='Already on your Hit List.';return}
    write([w,...saved]);tab=isVersion(w)?'Alternate versions':'Missing tracks';editing=false;query='';note='Saved to Hit List.'
  }
  async function recommend(){
    const key=storage
    const ids=recent(owner).map(x=>x.id)
    const songs=ids.length?(await call<{songs:Row[]}>('library','songs_by_ids',{ids})).songs:(await call<{songs:Row[]}>('library','songs',{limit:60,offset:0})).songs
    const seed=songs.find(s=>s.artist&&likes.has(s.id))||songs.find(s=>s.artist)
    if(!seed)throw Error('Play a song with an artist first.')
    const res=await fetch('https://itunes.apple.com/search?entity=song&limit=25&term='+encodeURIComponent(seed.artist),{credentials:'omit',referrerPolicy:'no-referrer',signal:AbortSignal.timeout(12000)})
    if(!res.ok)throw Error('Catalog unavailable. Try again later.')
    const next:Wish[]=[]
    for(const t of (await res.json()).results){
      if(storage!==key)return
      if(!t.trackName||t.artistName!==seed.artist||!/^https:\/\/music\.apple\.com\//.test(t.trackViewUrl))continue
      const w={artist:seed.artist,title:String(t.trackName),preview:String(t.trackViewUrl),reason:(likes.has(seed.id)?'You favorited ':'Same artist as ')+seed.title+'.'}
      if(![...next,...missing,...saved].some(x=>identity(x)===identity(w))&&!dismissed.includes(identity(w))&&!(await find(w)).length)next.push(w)
      if(next.length===6)break
    }
    if(key===storage){picks=next;if(!next.length)note='No new matches for '+seed.artist+'.'}
  }
</script>
<div class="hit">
<section>
  <header><h2>🔥 Hit List</h2><span>{gaps.length} missing track{gaps.length===1?'':'s'}</span><button class="amp-btn" onclick={()=>{editing=!editing;tab='Alternate versions'}}>+ Add version</button></header>
  <nav>{#each ['Missing tracks','Alternate versions','Genius Picks'] as label}<button class="amp-btn small" class:primary={tab===label} onclick={()=>tab=label}>{label}</button>{/each}</nav>
  <input class="amp-field" type="search" placeholder="Search by track, artist or version…" bind:value={query}/>
  {#if note||busy}<p role="status">{busy?'Checking…':note}</p>{/if}
  {#if tab==='Alternate versions'&&editing}
    <form onsubmit={e=>{e.preventDefault();void run(()=>add({artist:artist.trim(),title:title.trim()+(version.trim()?' ('+version.trim()+')':'')}))}}>
      <input class="amp-field" required pattern=".*\S.*" placeholder="Artist" bind:value={artist}/>
      <input class="amp-field" required pattern=".*\S.*" placeholder="Title" bind:value={title}/>
      <input class="amp-field" placeholder="Version e.g. Clean edit" bind:value={version}/>
      <button disabled={busy} class="amp-btn primary">Add to Hit List</button>
    </form>
  {/if}
  {#if tab!=='Genius Picks'}
    <h3>{tab==='Missing tracks'?'Missing from your playlists and crates':'Versions you’re looking for'}</h3>
    {#each visible as w}
      <article><div><strong>{w.title}</strong><small>{w.artist}{w.playlist?' · '+w.playlist:''}</small></div>
        <a class="amp-btn small" href={youtube(w)} target="_blank" rel="noopener noreferrer" aria-label={'Search YouTube for '+w.title}>☁↓ YouTube ↗</a>
        <button disabled={busy} class="amp-btn small" onclick={()=>run(async()=>{note=await resolve(w);if(!note){if(!w.playlist)write(saved.filter(x=>identity(x)!==identity(w)));await refresh();note||='Found in Library.'}})}>Find match</button>
        {#if !w.playlist}<button class="amp-btn small" aria-label="Remove wish" onclick={()=>run(async()=>write(saved.filter(x=>identity(x)!==identity(w))))}>×</button>{/if}
      </article>
    {:else}<p class="amp-help">{query?'No matches.':tab==='Missing tracks'?'No missing tracks reported.':'Add a version to look for.'}</p>{/each}
  {/if}
</section>
<aside class:active={tab==='Genius Picks'}>
  <header><h2>Genius Picks</h2><button class="amp-btn small" disabled={busy} onclick={()=>run(recommend)}>Refresh</button></header>
  <p class="amp-help">Refresh searches Apple’s music catalog using one artist from your listening history or library.</p>
  {#each suggestions as w}
    <article><div><strong>{w.title}</strong><small>{w.artist}</small><small>{w.reason}</small></div>
      <a class="amp-btn small" target="_blank" rel="noopener noreferrer" href={w.preview}>Preview ↗</a>
      <button class="amp-btn small" disabled={busy} onclick={()=>run(()=>add(w))}>🔥 Add to Hit List</button>
      <button aria-label="Dismiss" class="amp-btn small" onclick={()=>run(async()=>write(saved,[...dismissed,identity(w)]))}>×</button>
    </article>
  {/each}
</aside>
</div>
<style>
.hit{display:grid;grid-template-columns:minmax(0,1.7fr) minmax(300px,1fr);gap:20px;padding:12px clamp(12px,2vw,28px) 100px;overflow:auto;min-height:0;flex:1;align-items:start}
header,nav,article,form{display:flex;align-items:center;flex-wrap:wrap;gap:8px;margin-bottom:14px}
h2{margin:0 auto 0 0}aside{padding:16px;border:1px solid var(--amp-line);border-radius:16px;background:var(--amp-panel)}
article{border-bottom:1px solid var(--amp-line);padding:10px 0}article div{flex:1 1 140px;overflow-wrap:anywhere}aside article div{flex-basis:100%}
small{display:block;margin-top:4px;color:var(--amp-text-muted)}a{text-decoration:none;color:var(--amp-accent)}input{width:100%;min-width:0}form{margin-top:12px}nav button{border-radius:30px}
@media(max-width:900px){.hit{display:block}aside:not(.active){display:none}nav{flex-wrap:nowrap;gap:4px;overflow:auto}nav button{white-space:nowrap;font-size:12px;padding:6px 8px}}
</style>
