import { test, expect } from '@playwright/test'

test('Desktop DJ edits a song without restarting playback', async ({ page }) => {
  const writes: string[] = []
  const song = {id:'one',title:'Night Drive',artist:'A',path:'night.mp3',tags:{title:'Night Drive',artist:'A'},on:['This PC'],analysis:'done',bpm:120,key:'9A',energy:6,cues:0}
  await page.routeWebSocket(/\/api$/, ws=>ws.onMessage(message=>{
    const r=JSON.parse(String(message))
    if(r.kind!=='request')return
    const key=r.engine+'.'+r.method
    if(key==='library.set_tags') writes.push(JSON.stringify(r.params.tags))
    if(key==='genius.edit_analysis') writes.push(JSON.stringify(r.params.changes))
    const deck={song:null,playing:false,seconds:0,duration:180,rate:1,eq:[1,1,1],fader:1,stem_gains:[1,1],cues:[]}
    if(['dj.load','dj.play','dj.pause','dj.stop'].includes(key))writes.push(key)
    const ok=key==='core.modules'?[{id:'dj',edition:'full',kind:'engine',state:'running',engines:['dj','dj.ai']}]
      :key==='dj.state'?{a:{...deck,playing:true,song:'one'},b:deck,side:[],manual:true,crossfader:0,master:1}
      :key==='dj.ai.plan'?{running:false,current:'one',next:[]}
      :key==='library.songs'||key==='library.songs_by_ids'?{songs:[song],total:1}
      :key==='library.song'?song
      :key==='library.stats'?{songs:1,devices:1,waiting:0,analysed:1}
      :key==='genius.preview_tags'?{candidates:[{artist:'B',title:'Other title'}]}
      :key==='genius.result'?{bpm:{value:120,source:'deep'}}
      :key==='genius.edit_analysis'?{bpm:{value:130,source:'manual',editor:true}}
      :[]
    ws.send(JSON.stringify({kind:'reply',id:r.id,ok}))
  }))
  await page.goto('http://127.0.0.1:18790/#/dj')
  await page.getByText('Whole library',{exact:true}).click()
  await page.locator('.song-menu').first().click()
  await page.getByText('Edit song',{exact:true}).click()
  await page.getByLabel('BPM',{exact:true}).fill('130')
  await page.getByRole('button',{name:'Song editor tools'}).click()
  await page.getByText('Find Tags Online',{exact:true}).click()
  await page.getByText('Use artist',{exact:true}).click()
  expect(writes).toEqual([])
  await page.getByText('Save changes',{exact:true}).click()
  await expect(page.getByText('Changes saved.')).toBeVisible()
  expect(writes).toEqual(['{"bpm":130}','{"artist":"B"}'])
})
