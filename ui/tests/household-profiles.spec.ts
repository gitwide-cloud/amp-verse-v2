import { test, expect } from '@playwright/test'

test('server creates a child and the paired phone can link without changing limits', async ({ page }) => {
  let host = true, linked = false
  const profiles: { id: string, name: string, child: boolean }[] = []
  const limits: unknown[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    server.onMessage(m => ws.send(m))
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({kind:'reply', id:r.id, ok}))
      switch (r.engine + '.' + r.method) {
        case 'server.remote_status': return reply({host,paired:!host,name:'Fixture'})
        case 'server.control': return reply(r.params.method === 'position' ? null : [])
        case 'server.renew_access': return reply({})
        case 'remote.profile_capabilities': return reply({manage_children:host,create:host})
        case 'remote.profiles': return reply(profiles.map(p => ({...p, me:linked})))
        case 'remote.profile_create':
          profiles.push({id:'p', ...r.params})
          return reply({id:'p'})
        case 'remote.profile_set_limits': limits.push(r.params); return reply({})
        case 'remote.profile_set_parents': return reply({})
        case 'remote.profile_link': linked = r.params.profile === 'p'; return reply({})
        default: server.send(m)
      }
    })
  })
  await page.goto('http://127.0.0.1:18790/#/settings')
  await page.getByLabel('New profile name').fill('Test listener')
  await page.getByLabel('Child profile').check()
  await page.getByRole('button',{name:'Create profile'}).click()
  await page.getByRole('button',{name:'Save limits and parents'}).click()
  await expect(page.getByText('Limits and parents saved.')).toBeVisible()
  expect(limits).toEqual([{profile:'p',max_rating:'all',allow_unrated:false}])
  host = false
  await page.setViewportSize({width:360,height:760})
  await page.goto('http://127.0.0.1:18790/#/remote')
  const panel = page.getByRole('region',{name:'Household profiles'})
  await panel.getByRole('combobox').selectOption('p')
  await expect(panel.getByText('Highest rating')).toHaveCount(0)
  await panel.getByRole('button',{name:'Link this device'}).click()
  await expect(panel.getByText('Linked to Test listener')).toBeVisible()
})
