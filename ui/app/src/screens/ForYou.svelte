<script lang="ts">
  import { onMount } from 'svelte'
  import type { PlaybackMemory } from '@amp/api/player'
  import type { SongRow } from '@amp/api/library'
  import { call, listen } from '../lib/engine'
  import { player, clock } from '../lib/player.svelte'
  import { dj } from '../lib/dj.svelte'
  import { installed } from '../lib/modules.svelte'
  import { sendStation } from '../lib/songStation'
  import { readMemory, resumeSaved } from '../lib/resume'
  import { libSearch } from '../lib/lib-search.svelte'
  import { libraryPreview, roster } from '../lib/profiles'
  import { djSourceRows, type DjSource } from '../lib/djSources'
  import PlaylistRow from '../components/library/PlaylistRow.svelte'
  import SongArt from '../components/library/SongArt.svelte'

  type Shared = DjSource & { can_copy?: boolean, count?: number, visibility?: string }
  let saved = $state.raw<PlaybackMemory | null>(null)
  let lists = $state.raw<DjSource[]>(($libraryPreview.lists as DjSource[]) ?? [])
  let shared = $state.raw<Shared[]>([])
  let queue = $state.raw<SongRow[]>([])
  let busy = $state(''), error = $state(''), loading = $state(true)
  let query = $state('')
  const stations = $derived(lists.filter(l => l.smart || l.kind === 'smart'))
  const shelf = $derived(lists.filter(l => !l.smart && l.kind !== 'smart'))
  const offset = $derived((player.queueIndex ?? -1) + 1)
  const upcoming = $derived(player.queue.slice(offset, offset + 6))
  const current = $derived(player.listSource)
  const resumeName = $derived(lists.find(l => l.id === saved?.list_id)?.name ?? (current?.id === saved?.list_id ? current?.name : null) ?? 'Music queue')
  const mixes = $derived([{kind:'sonic', name:'Genius Mix'}, {kind:'discovery', name:'Discovery'}, ...(player.now?.kind === 'song' ? [{kind:'similar', name:'More like ' + player.now.title}] : [])])
  function fail(e: unknown) { error = (e as Error).message || 'Could not load music.' }
  async function run(name: string, action: () => Promise<unknown>) {
    if (busy) return
    busy = name
    error = ''
    try { await action() } catch (e) { fail(e) } finally { busy = '' }
  }
  let version = 0
  async function load() {
    const v = ++version
    try {
      const result = await call<DjSource[]>('playlists','list')
      if (v === version) lists = result
    } catch(e) { if (v === version) fail(e) }
    finally { if (v === version) loading = false }
  }
  onMount(() => {
    const stop = libraryPreview.subscribe(data => {
      if (!data.lists && !data.songs) { lists = []; saved = null }
      void load()
      const v = version
      void readMemory('music').then(m => { if (v === version) saved = m })
    })
    const unlisten = listen(['playlists.changed'], load)
    return () => { version++; stop(); unlisten() }
  })
  $effect(() => {
    const ids = upcoming
    let active = true
    queue = []
    if (ids.length) void djSourceRows<SongRow>(ids).then(rows => { if (active) queue = rows }).catch(fail)
    return () => { active = false }
  })
  const peopleKey = $derived(JSON.stringify(($roster.rows ?? []).map(({id,name,me,this_device})=>({id,name,me,this_device}))))
  $effect(() => {
    const people: {id:string,name:string,me?:boolean,this_device?:boolean}[] = JSON.parse(peopleKey)
    shared = []
    let active = true
    if (people.some(p => p.me || p.this_device)) {
      for (const p of people.filter(p => !p.me && !p.this_device).slice(0, 6)) {
        void call<Shared[]>('remote','share_items',{from_profile:p.id,refresh:false,wait:false}).then(items => {
          if (active) shared = [...shared, ...items.filter(i => i.can_copy && i.visibility !== 'private' && ['playlist','smart','crate'].includes(i.kind ?? ''))
            .map(i => ({...i,owner:p.id, name:p.name + ' · ' + i.name}))]
        }).catch(() => {})
      }
    }
    return () => { active = false }
  })
  async function mix(kind:string) {
    const source = { type:'All' }, start = {type:'Shuffle'}
    const station = {kind, sources:[source], sort:'Auto', start, ...(kind === 'similar' ? {seed:player.now?.id} : {})}
    const result = await call<string[] | {song_ids:string[]}>('playlists','smart_preview',{station,source,filters:[],sort:'Auto',start,limit:30})
    const ids = Array.isArray(result) ? result : result.song_ids
    if (!ids.length) throw Error('No matching songs yet. Check your music in Genius.')
    await player.playSongs(ids,0,false)
  }
  async function send() {
    if (current && player.song && current.songs.has(player.song)) await dj.openManual({...current,smart:current.kind === 'smart'})
    else if (player.now?.kind === 'song') await sendStation(player.now,'DJ')
    else location.hash = '/dj'
  }
</script>

{#snippet heading(title:string, link:string, count?:number)}
  <div class="heading"><h2>{title}{count ? ' · ' + count : ''}</h2><a href={link} aria-label={'View all ' + title}>View all ›</a></div>
{/snippet}
{#snippet row(l:DjSource)}
  {@const kind = l.smart ? 'smart' : l.kind ?? 'playlist'}
  {@const path = '#/library/' + (kind === 'smart' ? 'stations' : kind === 'crate' ? 'crates' : 'playlists') + '/' + encodeURIComponent(l.id)}
  <PlaylistRow id={l.id} name={l.name} source={kind === 'smart' ? 'Station' : kind === 'crate' ? 'Crate' : 'Playlist'}
    badge={kind === 'smart' ? '◉' : kind === 'crate' ? 'C' : 'P'} editable disabled={!!busy}
    edit={() => location.hash = path} play={() => run(l.name, () => player.playList({id:l.id},kind,l.name))}
    more={[{label:'Open details',onselect:()=>location.hash=path},...(installed.has('dj') ? [{label:'Send to DJ', onselect:()=>run(l.name,()=>dj.openManual(l))}] : [])]} />
{/snippet}
{#snippet actions()}
  <a class="amp-btn" href="#/library/hits">Hit List ↗</a>
  {#if installed.has('dj')}<button class="amp-btn primary" disabled={!!busy} onclick={()=>run('DJ',send)}>♫ Send to DJ</button>{/if}
{/snippet}
<div class="home">
  <div class="layout">
    <main>
      <form onsubmit={e=>{e.preventDefault();libSearch.q=query.trim();location.hash='/library/songs'}}>
        <input class="amp-field" type="search" aria-label="Search all music" placeholder="Search all music" bind:value={query}/>
        <button class="amp-btn">Search</button>
      </form>
      {#if error}<p class="amp-error" role="alert">{error}</p>{/if}
      {#if busy}<span role="status">Loading {busy}…</span>{/if}
      {@render heading('Continue Listening','#/music')}
      {#if player.now?.kind === 'song' && player.status !== 'stopped'}
        <a class="card" href="#/music"><div class="art"></div><b>{player.now.title}<small>{player.now.artist}</small></b>›</a>
      {:else if saved}
        {@const memory = saved}
        <button class="card" onclick={()=>run(resumeName,()=>resumeSaved(memory))}><div class="art"></div><b>{resumeName}<small>Resume at {clock(memory.seconds)} · Track {(memory.queue_index ?? 0)+1} of {memory.ids.length}</small><progress aria-label="Tracks completed" value={memory.queue_index ?? 0} max={memory.ids.length || 1}></progress></b>▶</button>
      {:else}<a class="empty" href="#/library/songs">Play a song to start your listening history ›</a>{/if}
      {@render heading('Genius Mixes','#/library/stations',mixes.length)}
      <div class="mixes">{#each mixes as m}<button class="card" disabled={!!busy} onclick={()=>run(m.name,()=>mix(m.kind))}><div class="art"></div><b>{m.name}<small>For you</small></b>▶</button>{/each}</div>
      {@render heading('From ICQ','#/icq',shared.length)}
      {#if shared.length}
        <div class="rail">{#each shared as l}
          <div class="shared"><button onclick={()=>run(l.name,()=>player.playList({id:l.id,as_profile:l.owner},l.smart?'smart':l.kind,l.name))}>▶ {l.name}</button>
          <button aria-label={'Copy '+l.name} onclick={()=>run(l.name,async()=>{await call('playlists','copy',{id:l.id,from_profile:l.owner});await load()})}>Copy</button></div>
        {/each}</div>
      {:else}<a class="empty" href="#/library/playlists">Browse playlists shared by other profiles ›</a>{/if}
      {@render heading('Your Stations','#/library/stations',stations.length)}
      {#each stations.slice(0,3) as l}{@render row(l)}{:else}<a class="empty" href="#/library/stations">{loading?'Loading stations…':'Create your first station ›'}</a>{/each}
    </main>
    <aside>
      <div class="heading"><h2>Up Next · {Math.max(0,player.queue.length-offset)}</h2><a href="#/music/queue">Queue ›</a></div>
      {#each upcoming as id,i}
        {@const song=queue.find(r=>r.id===id)}
        <button class="track" onclick={()=>run('song',()=>call('player','play',{queue_index:offset+i}))}>
          <SongArt {id} title={song?.title ?? '♪'} art={song?.art}/><b>{song?.title ?? 'Track '+(offset+i+1)}<small>{song?.artist ?? ''}</small></b>▶
        </button>
      {:else}<p class="empty">Your next songs will appear here.</p>{/each}
      <div class="buttons">{@render actions()}</div>
    </aside>
    <section>
      {@render heading('My Shelf','#/library/shelf',shelf.length)}
      <div class="shelf">{#each shelf.slice(0,4) as l}{@render row(l)}{:else}<a class="empty" href="#/library/playlists">{loading?'Loading playlists…':'Build a playlist ›'}</a>{/each}</div>
    </section>
    <div class="mobile buttons">{@render actions()}<a class="amp-btn" href="#/music/queue">Up Next</a></div>
  </div>
</div>
<style>
  progress {display:block;width:100%;height:5px;margin-top:6px;accent-color:var(--amp-accent)}
  .home { container-type:inline-size; padding:14px 24px 28px; min-width:0 }
  .layout { display:grid;grid-template-columns:minmax(0,1fr) minmax(250px,26%);gap:12px 20px }
  main,section,b { min-width:0 }
  section {grid-column:1/-1;border-top:1px solid var(--amp-border)}
  .heading,form,.buttons,.card,.track,.rail,.shared { display:flex;align-items:center;gap:10px }
  .heading {justify-content:space-between;min-height:42px}
  h2 {font-size:18px;margin:0}
  a,button {color:inherit;text-decoration:none;font:inherit;cursor:pointer}
  .heading a {font-size:13px;font-weight:600}
  input {flex:1;min-width:0}
  .card,.track,.shared button {border:0;text-align:left;background:transparent;padding:9px;font-size:14px}
  b {flex:1;overflow-wrap:anywhere}
  small,.empty {display:block;font-size:13px;color:var(--amp-text-muted);margin:4px 0}
  .empty {padding:10px 0}
  aside,.card,.shared {border:1px solid var(--amp-border);border-radius:12px;background:var(--amp-panel);box-shadow:0 3px 8px var(--amp-raised-low)}
  aside {align-self:start;padding:4px 14px 14px}
  .track {border-top:1px solid var(--amp-line);width:100%;padding:10px 0}
  .buttons {margin-top:12px;flex-wrap:wrap}
  .buttons>* {flex:1;white-space:nowrap}
  .mobile {display:none}
  .mixes,.shelf {display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,185px),1fr));gap:10px}
  .shelf {grid-template-columns:repeat(2,minmax(0,1fr));gap:0 18px}
  .rail {overflow-x:auto}
  .shared {flex:none;max-width:90%}
  .art {width:66px;height:54px;border-radius:8px;background:radial-gradient(circle at 68% 35%,var(--amp-gold) 0 10%,transparent 11%),linear-gradient(145deg,transparent 55%,var(--amp-bg) 56%),linear-gradient(35deg,var(--amp-deck-b) 42%,transparent 43%),linear-gradient(var(--amp-deck-b),var(--amp-danger) 60%,var(--amp-accent))}
  .mixes .art {width:46px;height:44px;flex:none;filter:hue-rotate(-75deg)}
  .mixes :nth-child(2) .art {filter:hue-rotate(30deg)}
  .mixes :nth-child(3) .art {filter:hue-rotate(-130deg)}
  .card:hover,.track:hover,a:hover,.shared button:hover {color:var(--amp-accent);border-color:var(--amp-accent)}
  @container (max-width:810px) {
    .layout,.shelf {grid-template-columns:minmax(0,1fr)}
    aside {display:none}
    .mobile {display:flex}
    .mixes {grid-template-columns:repeat(auto-fit,minmax(88px,1fr));gap:6px}
    .mixes .card {display:block;position:relative;text-align:center;padding:5px;font-size:0}
    .mixes b {font-size:13px;display:block;margin-top:5px}
    .mixes small {display:none}
    .mixes .art {width:100%;height:56px}
    .mixes .card:after {content:'▶';position:absolute;right:9px;top:9px;font-size:12px;color:white;background:var(--amp-scrim);border-radius:50%;padding:5px 7px}
    h2 {font-size:16px}
  }
  @media(max-width:720px){.home{padding:10px 12px 24px}}
</style>
