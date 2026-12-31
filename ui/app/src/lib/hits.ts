import {call,listen} from './engine'

export type Track={artist:string,title:string}
export type Wish=Track & {playlist?:string,key?:string,reason?:string,preview?:string}
export type Row=Track & {id:string,rating?:number}
const normalize=(s:string)=>s.normalize('NFC').trim().toLowerCase().replace(/\s+/g,' ')
export const identity=(t:Track)=>JSON.stringify([normalize(t.artist||''),normalize(t.title)])
export const youtube=(w:Track)=>'https://www.youtube.com/results?search_query='+encodeURIComponent([w.artist,w.title].filter(Boolean).join(' '))
export const wanted=()=>call<Wish[]>('library','wanted')
export async function find(w:Track){
  const matches:Row[]=[]
  for(let offset=0;;){
    const page=await call<{songs:Row[],total:number}>('library','songs',{query:w.title,offset,limit:250})
    matches.push(...page.songs.filter(s=>identity(s)===identity(w)))
    offset+=page.songs.length
    if(!page.songs.length||offset>=page.total)return matches
  }
}
export async function resolve(w:Wish){
  if(!w.artist||!w.title)return 'Artist and title required for an exact match.'
  const rows=await find(w)
  if(!rows.length)return 'No exact version found yet.'
  if(rows.length>1)return 'Multiple matches. Check the versions in Songs.'
  if(w.key){
    await call('playlists','source_arrived',{key:w.key,id:rows[0].id})
    if((await wanted()).some(t=>t.key===w.key))return 'Review the edited list before replacing tracks.'
  }
  return ''
}
export function watchMissing(){
  let timer:ReturnType<typeof setTimeout>,revision=0
  const stop=listen(['library.changed'],()=>{
    clearTimeout(timer)
    const v=++revision
    timer=setTimeout(async()=>{
      try{
        for(const w of await wanted()){
          if(v!==revision)return
          if(w.key)await resolve(w)
        }
      }catch{/* Hit List retries on open and reports failures. */}
    },3000)
  })
  return ()=>{stop();revision++;clearTimeout(timer)}
}
