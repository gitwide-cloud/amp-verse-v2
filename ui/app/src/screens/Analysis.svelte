<script lang="ts">
  import { analyseWaiting } from '../lib/analyse'
  // Genius: what's waiting, song identification setup, and what it has learned.
  import { onMount } from 'svelte'
  import MusicOrganizer from '../components/MusicOrganizer.svelte'
  import { call, listen, EngineError } from '../lib/engine'
  import GeniusBulkEditor from '../components/GeniusBulkEditor.svelte'

  interface Job { id: string, priority: string, stage: string }
  import { MenuButton, type MenuItem } from '@amp/kit'
  import SongArt from '../components/library/SongArt.svelte'
  import { djSourceRows } from '../lib/djSources'
  import type { SongRow, Page } from '@amp/api/library'
  let jobs: Job[] = $state.raw([])
  type Current = Job & { current_title?:string, bytes_sent?:number, bytes_total?:number }
  let current = $state.raw<Current|null>(null), paused = $state(false), controls = $state(false)
  let review = $state.raw<Page>({songs:[],total:0,did_you_mean:null})
  let filter = $state('All'), offset = $state(0), query = $state(''), next = $state(false)
  let hits = $state.raw<SongRow[]>([]), picked = $state.raw<SongRow|null>(null)
  let names = $state.raw<SongRow[]>([])
  let searchError = $state(''), queueError = $state('')
  const size = 10
  const waitingJobs = $derived(jobs.filter(j=>j.id!==current?.id))
  const filtered = $derived(waitingJobs.filter(j=>filter==='All'||(filter==='Deep')===(j.stage==='deep')))
  const reviewing = $derived(filter==='Needs review')
  const count = $derived(reviewing?review.total:filtered.length)
  const visible = $derived(reviewing?review.songs.map(s=>({id:s.id,stage:'review',priority:''})):filtered.slice(offset,offset+size))
  const idsKey = $derived(JSON.stringify([...(current?[current.id]:[]),...visible.filter(j=>j.stage!=='review').map(j=>j.id)]))
  $effect(()=>{
    const ids:string[]=JSON.parse(idsKey)
    let active=true
    queueError=''
    void djSourceRows<SongRow>(ids).then(rows=>{if(active)names=rows}).catch(e=>{if(active)queueError=e.message})
    return ()=>{active=false}
  })
  $effect(()=>{
    const q=query.trim()
    let active=true
    hits=[];searchError=''
    if(!q)return
    const timer=setTimeout(()=>void call<Page>('library','songs',{query:q,offset:0,limit:8}).then(p=>{
      if(active){hits=p.songs;if(!hits.length)searchError='No matching songs.'}
    }).catch(e=>{if(active)searchError=e.message}),250)
    return ()=>{active=false;clearTimeout(timer)}
  })
  let check=0
  async function getReview(){
    const v=++check
    try{
      const p=await call<Page>('library','songs',{analysis:'review',offset:reviewing?offset:0,limit:size})
      if(v===check)review=p
    }catch(e){if(v===check)note=(e as Error).message}
  }
  $effect(()=>{refresh;reviewing;offset;void getReview()})
  $effect(()=>{if(offset>0&&offset>=count)offset=Math.max(0,offset-size)})
  function control(action:string,id?:string){
    return act(()=>call('genius','analysis_center',{action,id}),({pause:'Background analysis paused.',resume:'Background analysis resumed.',next:'Moved up.',later:'Moved to the end.',remove:'Removed from queue.'} as Record<string,string>)[action])
  }
  function menu(j:Job):MenuItem[]{
    const id=j.id
    return [
      ...(j.stage==='review'?[]:[
        {label:'Analyze next',onselect:()=>control('next',id)},
        {label:'Move to end',onselect:()=>control('later',id)},
        {label:'Remove from queue',onselect:()=>control('remove',id)}
      ]),
      {label:'Retry analysis',onselect:()=>act(()=>call('genius','analyze',{ids:[id],priority:'recent'}),'Analysis requested.')},
      {label:'Deep Analysis',onselect:()=>act(()=>call('genius','deep_analysis',{id}),'Deep analysis requested.')}
    ]
  }
  const stageName:Record<string,string>={quick:'Scanning audio',deep:'Analyzing grid and cues',running:'Analyzing on server',queued:'Waiting for server',uploading:'Sending audio'}
  let revision=0
  interface Setup { online: boolean, key: string, write_tags: boolean, organize: boolean, registration_url: string, first_run: boolean }
  let available = $state(true)
  const stages = $derived(new Map(jobs.map(job => [job.id, job.stage])))
  let analysed = $state(0)
  let total = $state(0)
  let refresh = $state(0)
  const percent = $derived(total ? Math.min(100, Math.floor(analysed * 100 / total)) : 0)
  let setup: Setup | null = $state(null)
  let learning: { corrections: number, outbox: number } | null = $state(null)
  let key = $state('')
  let note = $state('')
  let busy = $state(false)

  // Each part loads on its own: one refusal (a paired PC asking its server) must not blank the rest.
  let setupProblem = $state('')
  async function load() {
    const part = async (fn: () => Promise<void>, onError?: (e: unknown) => void) => {
      try { await fn() } catch (e) { if (e instanceof EngineError && e.missing) available = false; else onError?.(e) }
    }
    await Promise.all([
      part(async () => {
        const v=++revision
        const result=await call<{jobs:Job[],paused:boolean,current:Current|null}>('genius','analysis_center',{}).catch(()=>null)
        const rows=Array.isArray(result?.jobs)?result.jobs:await call<Job[]>('genius','queue')
        if(v!==revision)return
        jobs=rows;controls=Array.isArray(result?.jobs);paused=result?.paused??false;current=result?.current??null
      }, e => (note = (e as Error).message)),
      part(async () => { setup = await call<Setup>('genius', 'setup_status'); setupProblem = '' }, e => (setupProblem = (e as Error).message)),
      part(async () => { learning = await call('genius', 'learning.status') }),
      part(async () => {
        const stats = await call<{ waiting?: number, analysed?: number, songs?: number }>('library', 'stats')
        analysed = stats.analysed ?? 0
        total = stats.songs ?? 0
      }),
    ])
  }
  onMount(() => {
    void load()
    let timer: ReturnType<typeof setTimeout> | undefined
    const stop = listen(['genius.progress', 'genius.done', 'genius.relearned', 'library.changed'], () => {
      timer ??= setTimeout(() => { timer = undefined; refresh++; void load() }, 3000)
    })
    return () => { clearTimeout(timer); stop() }
  })

  async function act(fn: () => Promise<unknown>, done = '') { busy = true; note = ''; try { await fn(); if (done) note = done; await load() } catch (e) { note = (e as Error).message } finally { busy = false } }
  const analyzeAll = analyseWaiting
  const saveSetup = (online: boolean, extra: Record<string, unknown> = {}) => act(async () => {
    try {
    const k = key.trim()
    setup = await call<Setup>('genius', 'setup', { online, write_tags: setup?.write_tags ?? false, organize: setup?.organize ?? false, ...(k ? { key: k } : {}), ...extra })
    key = ''
    } catch (e) {
      if (/invalid api key/i.test((e as Error).message)) throw new Error('AcoustID didn\'t accept that key. It needs an application key (Register an application below), not the key from your account page.')
      throw e
    }
  }, online && key.trim() ? 'Key works ✓' : 'Saved.')
</script>

{#snippet track(id:string, song?:SongRow, title?:string)}
  <a class="track" href={'#/library/songs/review/'+encodeURIComponent(id)}>
    <SongArt {id} art={song?.art??null} title={song?.title||title||'♪'}/>
    <b>{song?.title||title||id}<small>{song?.artist||''}</small></b>
  </a>
{/snippet}
<div class="center">
  <div class="dash">
    <section class="summary">
      <div class="line"><h1>Genius</h1><span class:green={!paused}>{!controls?'':paused?'● Paused':current?'● Running':'● Idle'}</span>
        {#if controls}<button class="amp-btn" disabled={busy} onclick={()=>control(paused?'resume':'pause')}>{paused?'▶ Resume':'Ⅱ Pause'}</button>{/if}
      </div>
      <div class="line"><h2>Library analysis</h2><span>{analysed.toLocaleString()} / {total.toLocaleString()} tracks</span><b>{percent}%</b></div>
      <progress max={total||1} value={analysed} aria-label="Library analysis"></progress>
      <div class="counts">
        <div>Completed<strong>{analysed.toLocaleString()}</strong></div>
        <button onclick={()=>{offset=0;filter='All'}}>Queued<strong>{waitingJobs.length.toLocaleString()}</strong></button>
        <button onclick={()=>{offset=0;filter='Needs review'}}>Needs review<strong>{review.total.toLocaleString()}</strong></button>
      </div>
      {#if busy||note}<p role="status">{busy?'Updating…':note}</p>{/if}
      {#if queueError}<p role="alert">{queueError}</p>{/if}
    </section>
    <aside class="panel">
      <h2>Deep Analysis</h2>
      <input class="amp-field" type="search" placeholder="Find a song…" aria-label="Find a song" bind:value={query} oninput={()=>picked=null}/>
      {#if searchError}<small>{searchError}</small>{/if}
      {#each hits as s}
        <button class="hit" aria-pressed={picked?.id===s.id} onclick={()=>picked=s}>
          <SongArt id={s.id} title={s.title} art={s.art}/><b>{s.title}<small>{s.artist||''}</small></b>{picked?.id===s.id?'✓':'＋'}
        </button>
      {/each}
      <button class="amp-btn primary" disabled={!picked||busy||!controls} onclick={()=>act(async()=>{
        await call('genius','deep_analysis',{id:picked!.id,next})
        picked=null;query='';offset=0;filter='All'
      },next?'Prioritized for analysis.':'Deep analysis requested.')}>Send to Deep Analysis</button>
      <label class="check"><input type="checkbox" bind:checked={next}/> Analyze next</label>
      <small>Deep analysis uses more processing time. Live decks keep priority.</small>
    </aside>
    <section class="queue">
      <div class="now"><h2>Analyzing now</h2>
        {#if current}
          {@const job=current}
          {@render track(job.id,names.find(s=>s.id===job.id),job.current_title)}
          <div>{stageName[job.stage]||job.stage}
            {#if job.bytes_total}<progress aria-label="Upload progress" max={job.bytes_total} value={job.bytes_sent??0}></progress>
            {:else}<progress aria-label="Analysis in progress"></progress>{/if}
          </div>
        {:else}<small>{paused?'Background processing paused.':waitingJobs.length?'Waiting to start…':'No active track.'}</small>{/if}
      </div>
      <div class="line"><h2>Analysis queue</h2>
        <nav>{#each ['All','Standard','Deep','Needs review'] as t}<button aria-pressed={filter===t} onclick={()=>{offset=0;filter=t}}>{t}</button>{/each}</nav>
      </div>
      {#each visible as j (j.id)}
        {@const s=(reviewing?review.songs:names).find(s=>s.id===j.id)}
        <div class="job">
          {@render track(j.id,s)}
          <span>{reviewing?s?.analysis==='failed'?'Failed':'Review cues':j.stage==='deep'?'Deep':'Standard'}</span>
          {#if !reviewing}<small>Queued</small>{/if}
          {#if controls && j.priority!=='deck'}
            {#if !reviewing}<button class="up amp-btn small" aria-label={'Analyze next '+(s?.title||j.id)} disabled={busy} onclick={()=>control('next',j.id)}>↑</button>{/if}
            <MenuButton label={'Manage '+(s?.title||j.id)} title={s?.title||j.id} items={()=>menu(j)} size={40}/>
          {/if}
        </div>
      {:else}<p class="amp-help">{reviewing?'No tracks need review.':'No tracks in this queue.'}</p>{/each}
      {#if count>size}<div class="line"><button class="amp-btn" disabled={!offset} onclick={()=>offset-=size}>Previous</button>{offset+1}–{Math.min(count,offset+size)} of {count}<button class="amp-btn" disabled={offset+size>=count} onclick={()=>offset+=size}>Next</button></div>{/if}
    </section>
  </div>
</div>
<div class="grid"><section class="panel library">
    {#if !available}
      <p class="amp-help">Genius is unavailable. On a phone, connect to your server for analysis.</p>
    {:else}

      <div class="row">
        <button class="amp-btn primary" disabled={busy} onclick={() => act(async () => { const n = await analyzeAll(); note = n ? `Queued ${n} songs.` : 'Everything is already analysed.' })}>Analyse waiting songs</button>
        <button class="amp-btn" disabled={busy} onclick={() => act(() => call('genius', 'undo'), 'Undid the last file change.')}>Undo last file change</button>
      </div>
    {/if}
  </section>
</div>
<h2 class="title">Genius bulk editor</h2>
<GeniusBulkEditor {stages} {refresh} onchanged={load} />
<MusicOrganizer />
{#if available}
  <div class="grid">
    <section class="panel">
      <h2>Identify songs online</h2>
      {#if !setup && setupProblem}
        <p class="amp-help">This computer uses your AMP Verse server for analysis, so identifying songs online is set up there: Remote › Server settings, then Library › Analysis.</p>
        <p class="amp-help dim">({setupProblem})</p>
      {/if}
      {#if setup}
        <p class="amp-help">Looks songs up on MusicBrainz to fix names, tags and artwork. Only song details and an audio fingerprint are sent, never the audio.</p>
        <label class="check"><input type="checkbox" checked={setup.online} disabled={busy} onchange={e => saveSetup(e.currentTarget.checked)} /> Identify songs online</label>
        {#if setup.online}
          <p class="amp-help">AcoustID key: <b>{setup.key === 'set' ? 'set ✓' : 'not set'}</b>. Without it, songs with good tags are still found; messy files need the key.</p>
          <div class="row">
            <input class="amp-field" placeholder="Paste your AcoustID application key" type="password" bind:value={key} autocomplete="off" />
            <button class="amp-btn primary" disabled={busy || !key.trim()} onclick={() => saveSetup(true)}>Check and save</button>
          </div>
          <p class="amp-help">Use an <b>application</b> key: on AcoustID choose <i>Register an application</i>, name it "AMP Verse", and copy the key it gives you. The key on your AcoustID account page is a different one and won't work here.</p>
          <a class="link" href={setup.registration_url} target="_blank" rel="noreferrer">Register an application (free) ↗</a>
          <label class="check"><input type="checkbox" checked={setup.write_tags} disabled={busy} onchange={e => saveSetup(true, { write_tags: e.currentTarget.checked })} /> Write tags into the files</label>
          <label class="check"><input type="checkbox" checked={setup.organize} disabled={busy} onchange={e => saveSetup(true, { organize: e.currentTarget.checked })} /> Rename and sort files</label>
        {/if}
      {/if}
    </section>

    <section class="panel">
      <h2>What it has learned</h2>
      {#if learning}<p class="amp-help">{learning.corrections} of your corrections are teaching it{learning.outbox ? ` · ${learning.outbox} waiting to send to the server` : ''}.</p>{/if}
      <p class="amp-help">Fix a tempo, key or grid and it learns your library's habits, then rechecks similar songs.</p>
    </section>
  </div>
{/if}

<style>
  .center{container-type:inline-size;margin-bottom:24px}
  .dash{display:grid;grid-template-columns:minmax(0,1fr) minmax(280px,32%);gap:18px 28px;align-items:start}
  .panel,.queue,.summary{min-width:0}
  aside.panel{grid-column:2;grid-row:1/3}
  .line,.job,.track,.now,.counts,.hit,nav{display:flex;align-items:center;gap:10px}
  .line,.now{flex-wrap:wrap;padding:10px 0}
  .line h2,.line span:first-of-type{margin-right:auto}
  h1{font-size:28px;margin:0}.line b,.job>span{color:var(--amp-accent)}
  .green{color:var(--amp-ok)}
  .counts{margin-top:12px}
  .counts>*{flex:1;background:var(--amp-panel);color:inherit;font:inherit;font-size:14px;border:1px solid var(--amp-line);border-radius:12px;text-align:left;padding:12px}
  strong{display:block;font-size:22px}
  nav{gap:5px;overflow:auto}
  nav button{padding:6px 12px;white-space:nowrap;background:none;color:inherit;border:1px solid var(--amp-line);border-radius:25px;font-weight:600;min-height:34px}
  nav [aria-pressed=true]{background:var(--amp-accent);color:var(--amp-on-accent)}
  .now{border-block:1px solid var(--amp-line);padding:16px 0}.now>div{flex:1 1 140px;font-size:14px}
  .job,.hit{border-bottom:1px solid var(--amp-line);min-height:54px}.job>span{font-size:12px;border:1px solid currentColor;padding:3px 6px;border-radius:6px}
  .track,.hit{color:inherit;text-decoration:none;min-width:0;flex:1;text-align:left}
  .track b,.hit b,small{display:block;min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  small{color:var(--amp-text-soft);font-weight:400}.panel>small{white-space:normal}
  .hit{font:inherit;background:none;border:1px solid transparent;border-radius:10px}.hit b{flex:1}
  .hit[aria-pressed=true]{border-color:var(--amp-accent);background:var(--amp-selected)}
  .track:hover,.counts button:hover{color:var(--amp-accent)}
  button{cursor:pointer}input{accent-color:var(--amp-accent)}
  @container(max-width:820px){
    .dash{display:flex;flex-direction:column;align-items:stretch;gap:12px}
    .now h2{width:100%}.counts>*{font-size:12px;padding:8px}.counts,.line,.job{gap:5px}
    .job>small,.up{display:none}.line span{font-size:12px}nav button{padding:5px 8px;font-size:12px}
    .now .track{flex:1 1 120px}.now>div{font-size:12px;flex:1 1 110px}
  }

  .library { grid-column: 1 / -1; min-width: 0; }
  .title { font-size: clamp(21px, 3vw, 30px); margin: 0 0 14px; }

  progress { width: 100%; height: 9px; accent-color: var(--amp-accent); }
  .grid { margin-bottom: 14px; display: grid; grid-template-columns: repeat(auto-fit, minmax(min(320px, 100%), 1fr)); gap: 14px; }
  .panel { border: 1px solid var(--amp-line); background: var(--amp-panel); border-radius: var(--amp-radius-lg); padding: 18px; display: flex; flex-direction: column; gap: 10px; }
  h2 { margin: 0; font-size: 18px; }
  .row { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .row .amp-field { flex: 1 1 200px; }
  .check { display: flex; align-items: center; gap: 10px; font-size: 14px; }
  .link { color: var(--amp-accent); font-size: 13px; font-weight: 700; }
</style>
