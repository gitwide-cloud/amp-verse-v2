<script lang="ts">
  import { onMount } from 'svelte'
  import { MenuButton, type MenuItem } from '@amp/kit'
  import { call } from '../lib/engine'
  import { player } from '../lib/player.svelte'
  import { roster } from '../lib/profiles'
  import { defaults,details,saveRadio,vote,radioRevision,type Detail,type Seed } from '../lib/radio.svelte'
  import { dj } from '../lib/dj.svelte'
  import { installed } from '../lib/modules.svelte'
  import Share from '../components/icq/Share.svelte'
  import RadioFeedback from '../components/RadioFeedback.svelte'
  import SmartEditor from '../components/SmartEditor.svelte'
  import PeopleLists from '../components/PeopleLists.svelte'
  import type {SongRow} from '@amp/api/library'
  type List={id:string,name:string,kind?:string,smart:boolean}
  let lists=$state.raw<List[]>([]),selected=$state(''),name=$state(''),query=$state('')
  let d=$state.raw<Detail>(),r=$state(defaults()),tab=$state('Customize'),show=$state(false),shared=$state(false)
  let seed=$state(''),type=$state<Seed['type']>('genre'),results=$state.raw<SongRow[]>([])
  let busy=$state(false),msg=$state(''),votes=$state(''),advanced=$state(false),share:Share
  let version=0
  const mine=$derived(lists.filter(l=>l.smart||l.kind==='smart'))
  const current=$derived(player.listSource?.id===selected&&!player.listSource.owner?player.now:null)
  const owner=$derived($roster.rows?.find(p=>p.me||p.this_device)?.id)
  const history=$derived.by(()=>{current?.id;try{return JSON.parse(localStorage.getItem('amp.radio.history.'+(owner||'local')+'.'+selected)||'[]') as {title:string,id:string}[]}catch{return []}})
  const station=$derived(d?.station??d?.playlist.station)
  async function run(fn:()=>Promise<void>){
    if(busy)return
    busy=true;msg=''
    try{await fn()}catch(e){msg=(e as Error).message}finally{busy=false}
  }
  async function load(){lists=await call<List[]>('playlists','list')}
  async function pick(id:string){
    const v=++version
    const detail=id?await details(id):undefined
    if(v!==version)return
    d=detail;selected=id;name=d?.playlist.name??'';r=structuredClone((detail?.station??detail?.playlist.station)?.radio??defaults())
    show=true;tab='Customize';votes='';seed='';shared=false
  }
  onMount(()=>void run(async()=>{
    await load()
    const path=location.hash.split('/')[3]
    if(path)await pick(decodeURIComponent(path))
    else if(mine.length && window.innerWidth>850)await pick(mine[0].id)
  }))
  $effect(()=>{
    radioRevision.value
    const id=selected
    if(!id)return
    let active=true
    void details(id).then(f=>{if(active)r.feedback=(f.station??f.playlist.station)?.radio?.feedback??[]}).catch(e=>{if(active)msg=e.message})
    return ()=>{active=false}
  })
  $effect(()=>{
    const q=seed.trim()
    results=[]
    if(!q||type!=='song')return
    let live=true
    const timer=setTimeout(()=>void call<{songs:SongRow[]}>('library','songs',{query:q,limit:6,offset:0}).then(p=>{if(live)results=p.songs}).catch(e=>{if(live)msg=e.message}),240)
    return ()=>{live=false;clearTimeout(timer)}
  })
  function add(value:string,label:string){
    if(!value||r.seeds.length>=24)return
    if(type==='bpm'&&!(+value>=20&&+value<=400)){msg='Enter a tempo from 20 to 400 BPM.';return}
    if(!r.seeds.some(s=>s.type===type&&s.value===value))r.seeds.push({type,value,label})
    seed='';msg=''
  }
  function save(copy=false){return run(async()=>{
    const id=await saveRadio(copy?'':selected,name.trim()+(copy?' copy':''),$state.snapshot(r),d)
    await load();await pick(id);msg='Station saved.'
  })}
  function menu():MenuItem[]{
    const list=mine.find(l=>l.id===selected)
    if(!list)return []
    return [{label:'Sources and rules',onselect:()=>advanced=true},{label:'Make a copy',onselect:()=>save(true)},
      ...(installed.has('dj')?[{label:'Manual DJ',onselect:()=>dj.openManual({...list,kind:'smart'})},{label:'DJ AI',onselect:()=>dj.openAi(list.id,'smart',dj.prefs.style)}]:[]),
      {label:'Delete station',onselect:()=>{if(confirm('Delete '+list.name+'? Your songs will stay in the library.'))void run(async()=>{
        await call('playlists','delete',{id:list.id});await load();selected='';show=false
      })}}]
  }
</script>
<div class="radio">
  {#if msg}<p role="status">{msg}</p>{/if}
  <div class="workspace" class:open={show&&!shared}>
    <aside>
      <h1>📻 Stations</h1>
      <button class="amp-btn primary" disabled={busy} onclick={()=>run(()=>pick(''))}>＋ Create station</button>
      <input class="amp-field" type="search" placeholder="Search stations…" aria-label="Search stations" bind:value={query}/>
      <nav><button aria-pressed={!shared} onclick={()=>{shared=false;show=false}}>Mine</button><button aria-pressed={shared} onclick={()=>shared=true}>ICQ</button></nav>
      {#if !shared}
        {#each mine.filter(l=>l.name.toLowerCase().includes(query.toLowerCase())) as l}
          <button class="entry" disabled={busy} aria-pressed={selected===l.id} onclick={()=>run(()=>pick(l.id))}><span>◉</span>{l.name}</button>
        {:else}<p>{busy?'Loading…':'No matching stations.'}</p>{/each}
      {/if}
    </aside>
    {#if shared}
      <section><PeopleLists stations crates={false} localIds={mine.map(l=>l.id)} {query} oncopy={()=>void load()}>{#snippet children()}{/snippet}</PeopleLists></section>
    {:else if show}
      <section>
        <button class="back amp-btn" onclick={()=>show=false}>← Stations</button>
        <div class="line">
          <div class="cover">◉</div>
          <div><h2>{name||'New station'}</h2>
            {#if selected}
              <div class="line"><button class="amp-btn primary" onclick={()=>run(()=>player.playList({id:selected,shuffle:false},'smart',name))}>▶ Play station</button>
              <Share hidden bind:this={share} kind="list" id={selected} title={d?.playlist.name??name} radio={station?.radio}/>
              <button class="amp-btn" onclick={()=>share.choose()}>Share</button>
              <MenuButton label="Station options" title={name} items={menu}/></div>
            {/if}
          </div>
        </div>
        <nav>{#each ['Now playing','Customize','History'] as t}<button aria-pressed={tab===t} onclick={()=>tab=t}>{t}</button>{/each}</nav>
        {#if tab==='Customize'}
          <input class="amp-field" aria-label="Station name" placeholder="Station name" bind:value={name}/>
          <h3>Station seeds</h3>
          <div class="line">
            {#each r.seeds as s,i}<button class="amp-btn small" onclick={()=>r.seeds.splice(i,1)}>{s.label} ×</button>{/each}
            <select class="amp-field" aria-label="Seed type" bind:value={type} onchange={()=>seed=''}><option value="genre">Genre</option><option value="artist">Artist</option><option value="song">Song</option><option value="bpm">BPM</option></select>
            <input class="amp-field seed" aria-label="Add seed" placeholder={'Add '+type+'…'} bind:value={seed} onkeydown={e=>{if(e.key==='Enter'&&type!=='song')add(seed.trim(),seed.trim()+(type==='bpm'?' BPM':''))}}/>
            {#if type!=='song'}<button class="amp-btn" disabled={!seed.trim()} onclick={()=>add(seed.trim(),seed.trim()+(type==='bpm'?' BPM':''))}>Add</button>{/if}
          </div>
          {#each results as s}<button class="amp-btn" onclick={()=>add(s.id,s.title)}>＋ {s.title} · {s.artist||''}</button>{/each}
          <label>Discovery · {r.discovery}%<span>Familiar<input type="range" min="0" max="100" bind:value={r.discovery}/>Explore</span></label>
          <label>Energy · {r.energy}<span>Chill<input type="range" min="1" max="10" bind:value={r.energy}/>High</span></label>
          <div class="line">
            <label>Mood <select class="amp-field" bind:value={r.mood}>{#each ['any','upbeat','calm','mellow','intense'] as m}<option value={m}>{m}</option>{/each}</select></label>
            <label>Variety <select class="amp-field" bind:value={r.variety}>{#each ['focused','balanced','wide'] as v}<option value={v}>{v}</option>{/each}</select></label>
          </div>
          <label><input type="checkbox" bind:checked={r.avoid}/> Avoid repeats</label>
          <h3>Station feedback</h3>
          <div class="line">
            {#each ['Liked','Disliked'] as v}<button class="amp-btn" onclick={()=>votes=v}>{v} tracks</button>{/each}
            <button class="amp-btn primary" disabled={busy||!name.trim()} onclick={()=>save()}>Save changes</button>
          </div>
          {#if votes}
            {#each r.feedback.filter(v=>v.like===(votes==='Liked')) as v}
              <div class="line">{v.title}<button class="amp-btn" onclick={()=>run(()=>vote(selected,v.id,v.title,null))}>Undo</button></div>
            {:else}<p>No {votes.toLowerCase()} tracks yet.</p>{/each}
          {/if}
        {:else if tab==='History'}
          {#each history as h}<div class="line">{h.title}<RadioFeedback id={selected} song={h.id} title={h.title}/></div>{:else}<p>No tracks played on this device yet.</p>{/each}
        {:else if current}
          <h2>{current.title}</h2><p>{current.artist}</p><RadioFeedback id={selected} song={current.id} title={current.title}/>
        {:else}<p>Play this station to leave feedback.</p>{/if}
      </section>
    {/if}
  </div>
</div>
{#if advanced && d}
  <SmartEditor open={advanced} editId={selected} initial={{name,station,source:station?.sources[0]??{type:'All'},filters:d.filters??[],sort:station?.sort??'Auto',start:station?.start??{type:'Shuffle'}}} {lists} onclose={()=>advanced=false} onsaved={id=>{advanced=false;void run(async()=>{await load();await pick(id)})}}/>
{/if}
<style>
  .radio{container-type:inline-size;padding:14px}.workspace{display:grid;grid-template-columns:minmax(255px,32%) minmax(0,1fr);gap:28px}
  aside,section{display:flex;flex-direction:column;gap:14px;min-width:0}aside{padding-right:16px;border-right:1px solid var(--amp-line)}
  h1,h2,h3,p{margin:4px 0;overflow-wrap:anywhere}.line,nav,label span{display:flex;align-items:center;gap:10px;flex-wrap:wrap}
  nav{border:1px solid var(--amp-line);border-radius:24px;gap:2px;flex-wrap:nowrap}
  button{cursor:pointer;color:inherit;font-weight:600}
  nav button,.entry{background:none;border:1px solid transparent;border-radius:22px;padding:10px;flex:1;min-height:42px}
  nav [aria-pressed=true]{background:var(--amp-accent);color:var(--amp-on-accent)}
  .entry{text-align:left;flex:none;border-radius:10px;overflow-wrap:anywhere}.entry span{color:var(--amp-ok);margin-right:12px;font-size:22px}
  .entry[aria-pressed=true]{border-color:var(--amp-accent);background:var(--amp-selected)}
  .cover{background:radial-gradient(ellipse at bottom,var(--amp-deck-a),var(--amp-deck-b) 60%,var(--amp-bg));color:var(--amp-ok);border-radius:14px;font-size:48px;padding:22px}
  input{accent-color:var(--amp-accent);min-width:0}input[type=range],.seed{flex:1}.seed{min-width:100px}select.amp-field{width:auto;text-transform:capitalize}
  label span{margin-top:8px}label{font-weight:600}.back{display:none}
  @container(max-width:780px){.workspace{display:block}.open aside{display:none}.back{display:block;align-self:start}aside{border:0;padding:0}nav button{padding:6px;font-size:13px}.cover{padding:8px;font-size:27px}.line{gap:6px}}
</style>
