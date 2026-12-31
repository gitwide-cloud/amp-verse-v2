import { call } from './engine'
import type { Smart } from '../components/SmartEditor.svelte'
export type Seed = {type:'song'|'artist'|'genre'|'bpm',value:string,label:string}
export type Vote = {id:string,title:string,like:boolean}
export type Radio = {seeds:Seed[],feedback:Vote[],discovery:number,energy:number,mood:string,variety:string,avoid:boolean}
export const defaults = ():Radio=>({seeds:[],feedback:[],discovery:50,energy:5,mood:'any',variety:'balanced',avoid:true})
export type Station = NonNullable<Smart['station']> & {radio?:Radio}
export type Detail = {playlist:{name:string,station?:Station},station?:Station,filters:Smart['filters'],song_ids:string[]}
export const details=(id:string)=>call<Detail>('playlists','get',{id,offset:0,limit:20})
export const base = ():Station=>({kind:'sonic',sources:[{type:'All'}],sort:'Auto',start:{type:'Shuffle'}})
export async function saveRadio(id:string,name:string,radio:Radio,d?:Detail){
  const station={...(d?.station??d?.playlist.station??base()),radio}
  const params={name,station,filters:d?.filters??[]}
  if(id){await call('playlists','update_smart',{id,...params});return id}
  return (await call<{id:string}>('playlists','create_smart',params)).id
}
export const radioRevision=$state({value:0})
export async function vote(id:string,song:string,title:string,like:boolean|null){
  const d=await details(id)
  const r=(d.station??d.playlist.station)?.radio??defaults()
  r.feedback=r.feedback.filter(v=>v.id!==song)
  if(like!==null)r.feedback.unshift({id:song,title,like})
  r.feedback=r.feedback.slice(0,128)
  await saveRadio(id,d.playlist.name,r,d)
  radioRevision.value++
}
export async function addHit(song:string){
  location.hash='#/library/hits/'+encodeURIComponent(song)
}
