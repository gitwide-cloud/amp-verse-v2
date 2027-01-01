import { test, expect } from '@playwright/test'
import { readFileSync } from 'node:fs'

test('ICQ keeps the chosen contact during playlist lookup and export saves an M3U', async ({page}) => {
  const list = {id:'mix',name:'Party',kind:'playlist',smart:false}
  let synced = false
  let release!: () => void
  const pending = new Promise<void>(resolve => {release=resolve})
  await page.addInitScript(()=>Object.defineProperty(window,'showSaveFilePicker',{configurable:true,value:undefined}))
  await page.routeWebSocket(/\/api$/, ws=>ws.onMessage(async message=>{
    const r=JSON.parse(String(message))
    if(r.kind!=='request')return
    const key=r.engine+'.'+r.method
    const reply=(ok:unknown)=>ws.send(JSON.stringify({kind:'reply',id:r.id,ok}))
    if(key==='server.icq' && r.params.op==='directory')return reply({enabled:true,me:{id:'a'},profiles:[{id:'b',name:'Jade'}]})
    if(key==='server.icq' && r.params.op==='contacts')return reply({contacts:[{sender:'a',recipient:'b',accepted:true}]})
    if(key==='remote.share_items'){
      await pending
      return reply(synced?[{id:'pc:mix',kind:'playlist'}]:[])
    }
    if(key==='playlists.list')return reply([list])
    if(key==='playlists.get')return reply({playlist:list,song_ids:['test id'],options:{},filters:[]})
    reply([])
  }))
  await page.goto('http://127.0.0.1:18790/#/library/playlists')
  const share=page.getByRole('button',{name:'Share Party',exact:true}).first()
  await share.click()
  await page.getByText('Share via ICQ',{exact:true}).click()
  const contact=page.getByLabel('ICQ contact')
  await contact.selectOption('b')
  release()
  const send=page.getByRole('button',{name:'Send',exact:true})
  await expect(send).toBeDisabled()
  await expect(contact).toHaveValue('b')
  synced=true
  await page.getByRole('button',{name:'Retry link'}).click()
  await expect(send).toBeEnabled()
  await expect(contact).toHaveValue('b')
  await page.getByRole('dialog').getByRole('button',{name:'Close',exact:true}).last().click()
  await share.click()
  const download=page.waitForEvent('download')
  await page.getByText('Download M3U',{exact:true}).click()
  const file=await download
  expect(file.suggestedFilename()).toBe('Party.m3u')
  expect(readFileSync(await file.path(),'utf8')).toBe('#EXTM3U\namp://song/test%20id\n')
  await expect(page.getByRole('link',{name:'Save Party.m3u'})).toBeVisible()
  await page.evaluate(()=>{
    Object.defineProperty(window,'showSaveFilePicker',{value:async()=>({
      name:'Renamed.m3u',
      createWritable:async()=>({
        write:async(blob:Blob)=>{document.body.dataset.saved=await blob.text()},
        close:async()=>{}
      })
    })})
  })
  await share.click()
  await page.getByText('Download M3U',{exact:true}).click()
  await expect(page.getByText('Saved Renamed.m3u')).toBeVisible()
  expect(await page.locator('body').getAttribute('data-saved')).toBe('#EXTM3U\namp://song/test%20id\n')
})
