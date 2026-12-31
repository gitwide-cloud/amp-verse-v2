import { test, expect } from '@playwright/test'

test('Genius controls the queue and opens review in Song Editor', async ({ page }) => {
  const writes: string[] = []
  let paused=false
  const song = {id:'one',title:'Night Drive',artist:'A',path:'night.mp3',tags:{title:'Night Drive',artist:'A'},on:['This PC'],analysis:'done',bpm:120,key:'9A',energy:6,cues:0}
  await page.routeWebSocket(/\/api$/, ws=>ws.onMessage(message=>{
    const r=JSON.parse(String(message))
    if(r.kind!=='request')return
    const key=r.engine+'.'+r.method
    if(key==='library.set_tags') writes.push(JSON.stringify(r.params.tags))
    if(key==='genius.edit_analysis') writes.push(JSON.stringify(r.params.changes))
    if(key==='genius.analysis_center' && r.params.action)paused=r.params.action==='pause'
    if(key==='genius.deep_analysis')writes.push(r.params.id+':'+r.params.next)
    const ok=key==='genius.analysis_center'?{paused,current:null,jobs:[{id:'one',stage:'deep',priority:'normal'}]}
      :key==='genius.setup_status'?{online:false,key:'none'}
      :key==='library.organize_status'?{stats:{waiting:0,analysed:1},sort:null}
      :key==='library.spoken_review'?{total:0}
      :key==='library.songs'||key==='library.songs_by_ids'?{songs:[song],total:1}
      :key==='library.song'?song
      :key==='library.stats'?{songs:1,devices:1,waiting:0,analysed:1}
      :key==='genius.preview_tags'?{candidates:[{artist:'B',title:'Other title'}]}
      :key==='genius.result'?{bpm:{value:120,source:'deep'}}
      :key==='genius.edit_analysis'?{bpm:{value:130,source:'manual',editor:true}}
      :[]
    ws.send(JSON.stringify({kind:'reply',id:r.id,ok}))
  }))
  await page.goto('http://127.0.0.1:18790/#/library/analysis')
  const center=page.locator('.dash')
  await center.getByRole('button',{name:/Pause/}).click()
  await center.getByRole('button',{name:/Resume/}).click()
  await center.getByRole('button',{name:'Standard',exact:true}).click()
  await expect(center.getByText('No tracks in this queue.')).toBeVisible()
  await center.getByRole('button',{name:'Deep',exact:true}).click()
  await expect(center.getByText('Night Drive')).toBeVisible()
  await center.getByLabel('Find a song').fill('Night')
  await center.getByRole('button',{name:/Night Drive/}).filter({hasText:'Night Drive'}).click()
  await center.getByRole('checkbox').check()
  await center.getByText('Send to Deep Analysis').click()
  await expect(center.getByText('Prioritized for analysis.')).toBeVisible()
  expect(writes).toEqual(['one:true'])
  await center.getByRole('button',{name:'Needs review',exact:true}).click()
  await center.getByRole('link',{name:/Night Drive/}).click()
  await expect(page.getByText('Song Editor',{exact:true})).toBeVisible()
})
