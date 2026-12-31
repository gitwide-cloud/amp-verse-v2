import { test, expect } from '@playwright/test'

test('mobile DJ AI changes the live vibe without restarting the source', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 830 })
  const changes: string[] = []
  const deck = { song: null, playing: false, seconds: 0, duration: 180, rate: 1, eq: [1,1,1], fader: 1, stem_gains: [1,1], cues: [] }
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const key = r.engine + '.' + r.method
      if (key === 'dj.ai.set_filter') changes.push('trick:' + r.params.filter)
      if (key === 'dj.ai.start' || key === 'dj.ai.set_vibe') changes.push(key + ':' + r.params.energy_style)
      const ok = key === 'core.modules' ? [{id:'dj', edition:'full', kind:'engine', state:'running', engines:['dj','dj.ai']}]
        : key === 'dj.state' ? { a:{...deck, playing:true, song:'one'}, b:deck, side:[], manual:false, crossfader:0, master:1 }
        : key === 'dj.ai.plan' ? {running:true, current:'one', next:[]}
        : key === 'library.song' ? {id:'one', title:'One'} : []
      ws.send(JSON.stringify({kind:'reply', id:r.id, ok}))
    })
  })
  await page.goto('http://127.0.0.1:18790/#/dj')
  await page.getByRole('combobox', {name:'Tricks'}).selectOption('sweep')
  await page.getByRole('button', {name:/Vibe · Steady/}).click({timeout:8000})
  await page.getByRole('radio', {name:/Chill/}).click()
  await expect(page.getByRole('button', {name:/Vibe · Chill/, includeHidden:true})).toHaveCount(1)
  await page.getByRole('button', {name:'+ Mood',exact:true}).click()
  await page.getByLabel('New mood name').fill('Sing along')
  await page.getByRole('button', {name:'Create',exact:true}).click()
  await expect.poll(() => changes).toEqual(['trick:sweep','dj.ai.set_vibe:chill','dj.ai.set_vibe:chill'])
})
