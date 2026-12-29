import { test, expect } from '@playwright/test'

for (const kind of ['playlist','smart','crate']) {
  test('Music keeps the ' + kind + ' and chosen vibe while artwork loads', async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    const list = { id:'edm', name:'Edm', kind, smart:kind==='smart', folder:'' }
    let start: any
    let playing = false
    await page.routeWebSocket(/\/api$/, ws => ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const reply = (ok: unknown) => ws.send(JSON.stringify({kind:'reply',id:r.id,ok}))
      switch (r.engine + '.' + r.method) {
        case 'core.modules': return reply([{id:'dj', name:'DJ',title:'DJ',menu:{group:'main',order:2},engines:['dj','dj.ai'],kind:'built_in',state:'running',edition:'full'}])
        case 'core.manifest': return reply([{id:'library',state:'running',methods:[]}])
        case 'playlists.list': return reply(start ? [{...list, id:'demo', name:'Demo'}] : [list])
        case 'playlists.get': return reply({playlist:list,song_ids:['s1'],songs:[]})
        case 'playlists.play': playing=true; return reply({song_ids:['s1']})
        case 'player.state': return reply({state:playing?'playing':'stopped',song:playing?'s1':null,queue_index:playing?0:null})
        case 'player.queue': return reply({ids:playing?['s1']:[]})
        case 'player.position': return reply({seconds:4,duration:180})
        case 'player.settings': return reply({volume:1})
        case 'library.song': return reply({title:'Glow',tags:{artist:'Fixture'}})
        case 'library.artwork': return
        case 'dj.ai.start': start=r.params; return reply(r.params.prepare_only ? {ready:true} : {running:true})
        default: return reply([])
      }
    }))
    await page.goto('http://127.0.0.1:18790/#/library/' + (kind==='crate'?'crates':'playlists'))
    await page.getByRole('button',{name:'Play Edm',exact:true}).click()
    await expect(page.getByTestId('now-title')).toHaveText('Glow')
    await expect(page.getByLabel('DJ AI vibe').locator('option')).toHaveCount(6)
    await page.getByLabel('DJ AI vibe').selectOption('festival')
    await page.getByRole('button',{name:'Send to DJ AI',exact:true}).click()
    await expect.poll(()=>start).toMatchObject({playlist_id:'edm',source_type:kind,energy_style:'festival',prepare_only:true})
    await page.getByRole('dialog',{name:'DJ is ready'}).getByRole('button',{name:'Start',exact:true}).click()
    await expect.poll(()=>start).toEqual({playlist_id:'edm',source_type:kind,energy_style:'festival'})
  })
}
