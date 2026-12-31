import { test, expect } from '@playwright/test'

test('Wishlist, station creation and builder navigation', async ({ page }) => {
  const writes: string[] = []
  const song = {id:'one',title:'Night Drive',artist:'A',path:'night.mp3',tags:{title:'Night Drive',artist:'A'},on:['This PC'],analysis:'done',bpm:120,key:'9A',energy:6,cues:0}
  let arrived=false
  await page.routeWebSocket(/\/api$/, ws=>ws.onMessage(message=>{
    const r=JSON.parse(String(message))
    if(r.kind!=='request')return
    const key=r.engine+'.'+r.method
    const other={...song,id:'two',title:'Morning',bpm:121}
    const list={id:'mix',name:'Party',kind:'playlist',smart:false}
    if(key==='playlists.create_smart'||key==='player.preview'||key==='playlists.source_arrived')writes.push(JSON.stringify(r.params))
    if(key==='playlists.source_arrived')arrived=true
    const ok=key==='library.songs'||key==='library.songs_by_ids'?{songs:[song,other,...(r.params?.query==='Night Drive (Live)'&&writes.includes('import')?[{...song,title:'Night Drive (Live)',id:'live'}]:[])],total:2}
      :key==='library.song'?song
      :key==='library.wanted'&&!arrived?[{key:'slot',artist:'A',title:'Night Drive (Live)',playlist:'Party'}]
      :key==='playlists.list'?[list]
      :key==='playlists.get'?{playlist:list,song_ids:['one'],options:{},filters:[]}
      :key==='playlists.create_smart'?{id:'radio'}:[]
    ws.send(JSON.stringify({kind:'reply',id:r.id,ok}))
  }))
  await page.route('https://itunes.apple.com/search**',route=>route.fulfill({json:{results:['Night Drive','New Dawn'].map(trackName=>({artistName:'A',trackName,trackViewUrl:'https://music.apple.com/us/album/test'}))}}))
  await page.goto('http://127.0.0.1:18790/#/library/hits')
  await expect(page.getByRole('link',{name:/Search YouTube/})).toHaveAttribute('href','https://www.youtube.com/results?search_query=A%20Night%20Drive%20(Live)')
  await page.getByText('Find match',{exact:true}).click()
  await expect(page.getByText('No exact version found yet.')).toBeVisible()
  expect(writes).toHaveLength(0)
  writes.push('import')
  await page.getByText('Find match',{exact:true}).click()
  await expect(page.getByText('0 missing tracks',{exact:true})).toBeVisible()
  expect(writes.join('')).toContain('"id":"live"')
  await page.getByRole('button',{name:'Genius Picks'}).click()
  await page.getByRole('button',{name:'Refresh',exact:true}).click()
  await expect(page.getByText('New Dawn',{exact:true})).toBeVisible()
  await expect(page.getByText('Night Drive',{exact:true})).toHaveCount(0)
  await page.getByRole('button',{name:/Add to Hit List/}).click()
  await expect(page.getByRole('link',{name:/Search YouTube for New Dawn/})).toBeVisible()
  await page.getByRole('navigation',{name:'Library sections'}).getByRole('link',{name:'Stations'}).click()
  await page.getByRole('button',{name:/Create station/}).click()
  await page.getByLabel('Station name').fill('Test radio')
  await page.getByLabel('Add seed').fill('House')
  await page.getByRole('button',{name:'Add',exact:true}).click()
  await page.getByRole('button',{name:'Save changes'}).click()
  await expect.poll(()=>writes.join('')).toContain('House')
  await page.evaluate(()=>location.hash='#/library/playlists/mix')
  await expect(page.getByText('Genius Suggestions',{exact:true})).toBeVisible()
  await page.getByText('Fits last track',{exact:true}).click()
  await page.getByLabel('Preview Morning',{exact:true}).click()
  await expect.poll(()=>writes.join('')).toContain('two')
  await page.getByRole('button',{name:'Send to DJ',exact:true}).click()
  await expect(page.getByText('Manual DJ',{exact:true})).toBeVisible()
})
