import { test, expect } from '@playwright/test'

test('crates generate and refresh from indexed files, folders, playlists and stations', async ({page}) => {
  await page.setViewportSize({width:390,height:844})
  const crate = {id:'crate:1',name:'Party',kind:'crate',smart:false}
  const entries:{type:string,id:string}[] = []
  const folders:string[] = []
  const file = {id:'track',title:'Sound',path:'Library/song.flac',artist:'Test'}
  let generation = 0
  let pending = false

  await page.routeWebSocket(/\/api$/,ws => {
    ws.onMessage(message => {
      const {kind,id,engine,method,params} = JSON.parse(String(message))
      if (kind !== 'request') return
      const reply = (ok:unknown) => ws.send(JSON.stringify({kind:'reply',id,ok}))
      if (engine === 'library') {
        if (method === 'folders') return reply(['/Library'])
        if (method === 'song') return reply(file)
        if (method === 'songs' || method === 'songs_by_ids') return reply({songs:[file],total:1})
      }
      if (engine !== 'playlists') return reply([])
      if (method === 'list') return reply([crate,
        {id:'a',kind:'playlist',name:'My mix',smart:false},
        {id:'b',kind:'smart',name:'Radio',smart:true}])
      if (method === 'get') return reply({playlist:crate,crate:{entries,played:{},remaining:1,total:1,play_limit:1},
        song_ids:entries.length ? [file.id] : [], songs:[file], source_folders:folders,
        generated_at:generation || null,generation_pending:pending})
      if (method === 'suggest') return reply([])
      if (method === 'crate_generate') {
        pending = false
        return reply({generated_at:++generation,total:1})
      }
      if (method === 'crate_add_playlist') entries.push({type:'Playlist',id:params.playlist_id})
      if (method === 'add') entries.push({type:'Song',id:params.song_ids[0]})
      if (method === 'remove') entries.splice(params.positions[0],1)
      if (method === 'crate_add_folder') folders.push(params.folder)
      if (method === 'crate_remove_folder') folders.splice(folders.indexOf(params.folder),1)
      pending = !!generation
      return reply({})
    })
  })
  await page.goto('http://127.0.0.1:18790/#/library/crates')
  const button = (name:string) => page.getByRole('button',{name,exact:true})
  await button('Edit Party').click()
  await button('Sources').click()
  for (const label of ['Radio','My mix','/Library']) {
    await page.getByLabel('Choose a crate source').selectOption({label})
    await button('Add').click()
    await expect(button('Remove '+label)).toBeVisible()
  }
  await button('Done').click()
  await button('Generate').click()
  await expect(button('Update')).toBeVisible()
  expect(folders).toEqual(['/Library'])
  await button('Sources').click()
  await button('Remove My mix').click()
  await button('Remove /Library').click()
  await button('Choose files').click()
  await expect(page.getByText('song.flac')).toBeVisible()
  await button('Add Sound').click()
  await button('Close song picker').click()
  await expect(page.getByText(/Sources changed/)).toBeVisible()
  await button('Update').click()
  await expect(page.getByText(/Last generated/)).toBeVisible()
  expect(generation).toBe(2)
  expect(entries).toEqual([{type:'Playlist',id:'b'},{type:'Song',id:'track'}])
  expect(folders).toEqual([])
  await expect(page.locator('.rows li[draggable="true"]')).toHaveCount(0)
})
