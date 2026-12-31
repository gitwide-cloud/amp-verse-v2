<script lang="ts">
  import { onMount } from 'svelte'
  import { MenuButton, type MenuItem } from '@amp/kit'
  import type { SongRow } from '../lib/library'
  import type { Song, Tags } from '@amp/api/library'
  import { call, listen } from '../lib/engine'
  import { player } from '../lib/player.svelte'
  import { forget } from '../lib/songs'
  import { edits } from './EditSong.svelte'

  let { row, retry, more, saved }: { row:SongRow, retry:()=>Promise<void>, saved?:()=>Promise<void>, more:()=>MenuItem[] } = $props()
  type Values = Record<string,string|number|boolean>
  type Fields = Record<string,{value:unknown,source:string,editor?:boolean,confidence?:number}>
  type Candidate = Tags & {release_mbid?:string}
  const keys = ['title','artist','album','genre','year','track'] as const
  const labels = ['bpm','key','energy','mood','vocal','beat_offset']
  let song = $state.raw<Song>()
  let data = $state.raw<Fields>({})
  let values = $state<Values>({}), tags = $state<Tags>({})
  let matches = $state.raw<Candidate[]>([]), index = $state(0)
  let view = $state('Genius Data'), busy = $state(''), note = $state(''), error = $state('')
  const candidate = $derived(matches[index])
  const manual = $derived(labels.some(k=>data[k]?.editor))
  const status = $derived(row.analysis==='failed'?'Analysis failed':manual || row.analysis==='yours'?'Manually corrected':row.analysis==='done'?'Analyzed':'Needs review')
  const original = $derived.by(()=>{
    const result:Values = {}
    for(const k of labels){
      const v = data[k]?.value ?? (k==='bpm'?song?.preparation?.bpm??row.bpm:k==='key'?song?.preparation?.key??row.key:k==='energy'?row.energy:null)
      if(typeof v==='number'||typeof v==='string'||typeof v==='boolean') result[k]=v
    }
    return result
  })
  const changes = $derived(Object.fromEntries(Object.entries(values).filter(([k,v])=>v!==original[k])))
  const changedTags = $derived(Object.fromEntries(keys.filter(k=>(tags[k]??'')!==(song?.tags[k]??'')).map(k=>[k,tags[k]?.trim()||null])))
  const dirty = $derived(Object.keys(changes).length+Object.keys(changedTags).length)
  export function canClose(){return !busy && (!dirty || confirm('Discard unsaved song changes?'))}
  async function run(label:string, action:()=>Promise<void>){
    if(busy)return
    busy=label; error=''; note=''
    try {await action()} catch(e){error=(e as Error).message||'Could not complete this action.'} finally{busy=''}
  }
  async function load(){
    const id=row.id
    const [s,f]=await Promise.all([call<Song>('library','song',{id}),call<Fields>('genius','result',{id})])
    song=s; data=f??{}; tags={...s.tags}; values={...original}
    if(!matches.length && Array.isArray(data.candidates?.value)) matches=data.candidates.value
  }
  onMount(()=>{
    void run('Loading song',load)
    return listen(['genius.done','genius.progress'],ev=>{
      const d=ev.data as {id:string,stage:string}
      if(d.id!==row.id || busy)return
      if(ev.topic==='genius.done' && ['deep','done','failed'].includes(d.stage)){
        if(dirty) note='Analysis updated. Save or discard your changes to refresh.'
        else void run('Updating report',async()=>{await load(); note=song?.analysis_error||'Analysis updated.'})
      }else note='Analysis · '+d.stage
    })
  })
  async function save(){
    await run('Saving',async()=>{
      const id=row.id
      if(Object.keys(changes).length){
        data=await call<Fields>('genius','edit_analysis',{id,changes})
        values={...original}
      }
      if(Object.keys(changedTags).length){
        await call('library','set_tags',{id,tags:changedTags})
        forget(id);player.forgetSong(id)
      }
      edits.revision++
      await load()
      note='Changes saved.';await saved?.()
    })
  }
  function tools():MenuItem[]{
    const id=row.id
    return [
      {label:'Retry Analysis',onselect:()=>run('Requesting analysis',retry)},
      {label:'Deep Analysis',onselect:()=>run('Requesting deep analysis',async()=>{
        await call('genius','deep_analysis',{id})
        note='Deep analysis queued. You can keep browsing.'
      })},
      {label:'Find Tags Online',onselect:()=>run('Looking up metadata',async()=>{
        const result=await call<{candidates:Candidate[]}>('genius','preview_tags',{id})
        matches=result.candidates??[];index=0;view='Review Suggested Tags'
      })},
      {label:'Review Suggested Tags',onselect:()=>view='Review Suggested Tags'},
      {label:'Analysis Report',onselect:()=>view='Analysis Report'},
      {label:'Revert to Genius',onselect:()=>view='Revert to Genius'},
      ...more()
    ]
  }
</script>

<div class="editor">
  <div class="top"><strong>Song Editor</strong><span class:ok={status==='Analyzed'}>● {status}</span>
    <MenuButton label="Song editor tools" title={row.title} items={tools} size={44}/>
  </div>
  <nav>{#each ['Tags','Genius Data'] as t}<button class:on={view===t} onclick={()=>view=t}>{t}</button>{/each}</nav>
  {#if busy||note}<p role="status">{busy?busy+'…':note}</p>{/if}
  {#if error}<p class="amp-error" role="alert">{error}</p>{/if}
  {#if song}
    <fieldset disabled={!!busy}>
      {#if view==='Tags'}
        {#each keys as k}<label>{k}<input class="amp-field" bind:value={tags[k]}/></label>{/each}
        {#if !saved}<a href={'#/library/songs/edit/'+encodeURIComponent(row.id)}>Filename and star rating ›</a>{/if}
      {:else if view==='Genius Data'}
        <label>BPM<input class="amp-field" type="number" min="20" max="400" step="any" value={Number(values.bpm)||''} onchange={e=>values.bpm=e.currentTarget.valueAsNumber}/></label>
        <label>Key<input class="amp-field" placeholder="Camelot, e.g. 9A" value={values.key??''} oninput={e=>values.key=e.currentTarget.value.trim().toUpperCase()}/></label>
        <label>Energy · {values.energy??'—'}<input type="range" min="1" max="10" value={Number(values.energy)||5} oninput={e=>values.energy=e.currentTarget.valueAsNumber}/></label>
        <label>Mood<input class="amp-field" placeholder="e.g. Upbeat" maxlength="60" value={values.mood??''} oninput={e=>values.mood=e.currentTarget.value}/></label>
        <div class="choice">{#each ['Vocal','Instrumental'] as name,i}<button aria-pressed={values.vocal===(i===0)} onclick={()=>values.vocal=i===0}>{name}</button>{/each}</div>
        <details><summary>Advanced analysis</summary>
          <label>Beat offset (s)<input type="number" class="amp-field" min="0" max="600" step="0.001" value={values.beat_offset??''} onchange={e=>values.beat_offset=e.currentTarget.valueAsNumber}/></label>
          <p>{row.cues} cue points · {row.cues_yours?'Custom cues':'Genius cues'}</p>
        </details>
      {:else if view==='Review Suggested Tags'}
        <strong>{view}</strong>
        {#if candidate}
          <select class="amp-field" aria-label="Possible matches" bind:value={index}>{#each matches as m,i}<option value={i}>{m.artist} — {m.title} · {m.album||'Single'}</option>{/each}</select>
          {#each keys as k}
            {#if candidate[k] && candidate[k]!==tags[k]}
              <div class="compare"><span>{k} · {tags[k]||'Empty'} → <b>{candidate[k]}</b></span><button class="amp-btn" onclick={()=>tags[k]=candidate[k]}>Use {k}</button></div>
            {/if}
          {/each}
          {#if candidate.release_mbid && /^[a-f0-9-]{36}$/i.test(candidate.release_mbid)}
            <a href={'https://coverartarchive.org/release/'+candidate.release_mbid+'/front-250'} target="_blank" rel="noreferrer">Preview release cover ↗</a>
          {/if}
          <p>Only selected changes are staged. Check Tags before saving.</p>
        {:else}<p>No suggestions available. Try Find Tags Online.</p>{/if}
      {:else if view==='Analysis Report'}
        <strong>{view}</strong><p>{song.analysis_error||status}</p>
        {#each [...labels,'beats','downbeats','sections','cues','identify'] as k}
          {@const field=data[k]}
          <div class="compare"><span>{k}</span><b>{field ? (Array.isArray(field.value)?field.value.length:String(field.value))+' · '+field.source : 'No result'}</b></div>
        {/each}
      {:else}
        <strong>{view}</strong>
        <p>{manual?'Restore the analysis values from before your edits. Tags and custom cues stay unchanged.':'No saved editor corrections to restore.'}</p>
        <button class="amp-btn" disabled={!manual||!!dirty} onclick={()=>run('Restoring',async()=>{
          await call('genius','edit_analysis',{id:row.id,restore:true})
          edits.revision++;await load();view='Genius Data';note='Genius values restored.'
        })}>Confirm restore</button>
      {/if}
      <div class="bottom">
        <button class="amp-btn" disabled={!dirty} onclick={()=>run('Reloading',load)}>Discard</button>
        <button class="amp-btn primary" disabled={!dirty} onclick={save}>Save changes</button>
      </div>
    </fieldset>
  {/if}
</div>
<style>
  .editor,fieldset{display:grid;gap:12px;min-width:0;border:0;padding:0;margin:0}
  .top,.compare,.bottom,nav,.choice{display:flex;align-items:center;justify-content:space-between;gap:6px}
  .top span,a{font-size:13px;color:var(--amp-accent)}.top .ok{color:var(--amp-ok)}
  nav button,.choice button{flex:1;min-height:42px;color:inherit;background:none;border:0;border-bottom:2px solid var(--amp-line);font:inherit;font-weight:700;cursor:pointer}
  nav .on{color:var(--amp-accent);border-color:currentColor}
  .choice{border:1px solid var(--amp-line);border-radius:28px}
  .choice button{border:0;border-radius:24px}.choice [aria-pressed=true]{color:var(--amp-on-accent);background:var(--amp-accent)}
  label{display:grid;grid-template-columns:32% minmax(0,1fr);align-items:center;font-weight:600;text-transform:capitalize}
  input,select{width:100%;min-width:0;accent-color:var(--amp-accent)}
  summary,.compare{border-block:1px solid var(--amp-line);padding:12px 0;overflow-wrap:anywhere}
  summary{cursor:pointer;margin-bottom:8px}.bottom{justify-content:flex-end}p{margin:0;font-size:14px}
</style>
