import { test, expect } from '@playwright/test'

// Your own profile in ICQ has "Backup from this device": each music folder is Back up or
// Private (stays on this device). Songs themselves have no privacy setting.
test('profile chooses which folders are backed up and which stay private', async ({ page }) => {
  const profiles = [{ id: 'p', name: 'Dad', color: '#ffd229', visibility: 'public', devices: [{ id: 'd1', name: 'PEDROROG', this: true }], this_device: true, role: 'admin' }]
  const set: unknown[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.kind === 'request' && r.engine === 'server' && r.method === 'icq' && r.params.op === 'directory') return reply({enabled:true,host:true,me:{id:'p',name:'Dad',admin:true,child:false},profiles:[]})
      if (r.kind === 'request' && r.engine === 'icq' && r.method === 'profiles') return reply(profiles)
      if (r.kind === 'request' && r.engine === 'icq' && r.method === 'requests') return reply([])
      if (r.kind === 'request' && r.engine === 'library') {
        if (r.method === 'folders') return reply(['/music/main', '/music/mine'])
        if (r.method === 'folder_visibility') return reply({ folders: [{ path: '/music/main', visibility: null }, { path: '/music/mine', visibility: 'private' }] })
        if (r.method === 'set_visibility') { set.push(r.params); return reply({ changed: 3 }) }
        if (r.method === 'backup_status') return reply({ state: 'uploading', playlists: 4, verified: 6, matched: 1, analyzed: 5, pending: 3 })
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/icq/accounts')
  const list = page.locator('.split')
  await list.getByRole('button', { name: /Dad/ }).first().click()
  await expect(list.locator('.dev').getByText(/This device/)).toHaveCount(1)
  await expect(list.getByText('Backup from this device')).toBeVisible()
  await expect(list.getByText('Backing up… 7 saved, 3 to go.')).toBeVisible()
  const main = list.getByRole('radiogroup', { name: 'Backup for /music/main' })
  await expect(main.getByRole('radio', { name: 'Back up' })).toHaveAttribute('aria-checked', 'true')
  await expect(list.getByRole('radiogroup', { name: 'Backup for /music/mine' }).getByRole('radio', { name: 'Private' })).toHaveAttribute('aria-checked', 'true')
  await main.getByRole('radio', { name: 'Private' }).click()
  await expect.poll(() => set).toEqual([{ folder: '/music/main', visibility: 'private' }])
  await expect(main.getByRole('radio', { name: 'Private' })).toHaveAttribute('aria-checked', 'true')
})
