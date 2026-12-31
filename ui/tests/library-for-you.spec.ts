import { test, expect } from '@playwright/test'

test('Library opens quietly and shows collections and queue across layouts', async ({ page }) => {
  const plays: string[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const key = r.engine + '.' + r.method
      if (key === 'player.play' || key === 'player.play_songs') plays.push(key)
      const ok = key === 'core.modules' ? [{id:'dj', edition:'full', kind:'engine', state:'running', engines:['dj']},{id:'bookshelf',edition:'full',kind:'addon',state:'running',engines:['bookshelf']}]
        : key === 'bookshelf.list' ? [{id:'b1',title:'The Lantern Road',author:'Elara Voss',position:43,duration:100,last_played:1700000000}]
        : key === 'player.state' ? {state:'stopped',song:null,queue_index:null}
        : key === 'player.settings' ? {volume:1}
        : key === 'player.queue' ? {ids:['a','b','c']}
        : key === 'player.memory' ? {music:{owner:'music',list_id:'edm',ids:['a','b'],queue_index:0,seconds:22,id:'a'}}
        : key === 'library.songs_by_ids' ? {songs:[{id:'a',title:'Blue Sky'},{id:'b',title:'Electric'},{id:'c',title:'Sunrise'}]}
        : key === 'playlists.list' ? [{id:'edm',name:'Summer Drive',kind:'playlist'},{id:'radio',name:'Workout',smart:true,kind:'smart'}]
        : key === 'playlists.smart_preview' ? {song_ids:['a','b']} : []
      ws.send(JSON.stringify({kind:'reply',id:r.id,ok}))
    })
  })
  await page.addInitScript(()=>localStorage.setItem('amp.recent.local',JSON.stringify([{id:'a',time:Date.now()}])))
  await page.goto('http://127.0.0.1:18790/#/library')
  await expect(page.getByText('Workout',{exact:true}).first()).toBeVisible()
  await expect(page.getByText('Up Next · 3')).toBeVisible()
  await page.setViewportSize({width:390,height:830})
  await expect(page.getByText('Up Next · 3')).toBeHidden()
  await expect(page.getByRole('link',{name:'Up Next'})).toBeVisible()
  await page.locator('a[href="#/library/shelf"]:visible').first().click()
  await page.getByRole('button',{name:'Reading options for The Lantern Road'}).click()
  await page.getByText('Remove from reading',{exact:true}).click()
  await expect(page.getByText('Open Bookshelf to start reading ›')).toBeVisible()
  await page.getByRole('button',{name:'Books',exact:true}).click()
  await page.getByRole('button',{name:'Options for The Lantern Road'}).click()
  await page.getByText('Restore to reading',{exact:true}).click()
  await page.getByRole('button',{name:'Favorite The Lantern Road'}).click()
  await page.getByRole('button',{name:'Overview',exact:true}).click()
  await expect(page.getByText('Because you played Blue Sky')).toBeVisible()
  await expect(page.getByRole('button',{name:'Favorite The Lantern Road'}).first()).toHaveAttribute('aria-pressed','true')
  await page.getByRole('button',{name:'Rate Blue Sky'}).click()
  await page.getByRole('button',{name:'4 stars for Blue Sky'}).click()
  await page.getByRole('button',{name:'Ratings',exact:true}).click()
  await expect(page.getByText('4 ★')).toBeVisible()
  await page.getByRole('button',{name:'Overview',exact:true}).click()
  await expect(page.getByRole('button',{name:'Reading options for The Lantern Road'})).toBeVisible()
  await page.locator('a[href="#/library/for-you"]:visible').first().click()
  expect(plays).toEqual([])
  await page.getByPlaceholder('Search all music').fill('Blue')
  await page.getByPlaceholder('Search all music').press('Enter')
  await expect(page).toHaveURL(/library\/songs$/)
})
