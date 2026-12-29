import { test, expect } from '@playwright/test'

// Playlists › People: other profiles' lists, Play/Copy for public ones, Request for unlisted (faked replies).
test('Playlists shows People, their lists, and requests an unlisted one', async ({ page }) => {
  const asked: Record<string, unknown> = {}
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const ok = (v: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: v }))
      if (r.kind === 'request' && r.engine === 'remote' && r.method === 'profiles')
        return ok([{ id: 'me', name: 'Dad', this_device: true, devices: [{ id: 'rog', name: 'ROG' }] }, { id: 'k', name: 'Kenny', devices: [{ id: 'rog', name: 'ROG' }], color: '#3ddc84', can_view: true, why: 'parent' }])
      if (r.kind === 'request' && r.engine === 'remote' && r.method === 'share_items' && r.params?.from_profile === 'me')
        return ok([{ id: 'rog:a', device: 'rog', name: 'Laptop list', kind: 'playlist', can_copy: true }, { id: 'b:b', device: 'b', name: 'Other list', kind: 'playlist', can_copy: true }])
      if (r.kind === 'request' && r.engine === 'remote' && r.method === 'share_items' && r.params?.from_profile === 'k')
        return ok([{ id: 'g', device: 'rog', name: 'Gaming mix', kind: 'playlist', can_copy: true, count: 64 }, { id: 'p', name: 'Party mix', kind: 'playlist', requested: null }])
      if (r.kind === 'request' && r.engine === 'remote' && r.method === 'share_request') { asked.request = r.params; return ok({ request: 'r1' }) }
      if (r.kind === 'request' && r.engine === 'playlists' && r.method === 'copy') { asked.copy = r.params; return ok({ id: 'new' }) }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/playlists')
  await expect(page.getByText('Laptop list')).toBeVisible()
  await expect(page.getByText('Other list')).toBeVisible()
  await page.getByRole('button', { name: 'Other profiles' }).click()
  await expect(page.getByRole('button', { name: /Kenny/ })).toHaveAttribute('aria-pressed', 'true')
  await expect(page.getByText('Gaming mix', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Copy Gaming mix' }).click()
  await expect.poll(() => asked.copy).toEqual({ id: 'g', from_profile: 'k' })
  await page.getByRole('button', { name: 'Request access' }).click()
  await expect.poll(() => asked.request).toEqual({ kind: 'playlist', id: 'p', from_profile: 'k' })
  await expect(page.getByRole('button', { name: 'Requested' })).toBeDisabled()
  const location = page.getByRole('combobox', { name: 'Device', exact: true })
  await location.selectOption('rog')
  await expect(page.getByText('Gaming mix', { exact: true })).toBeVisible()
  await expect(page.getByText('Party mix', { exact: true })).toHaveCount(0)
  await location.selectOption('all')
  await expect(page.getByText('Party mix', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'My profile' }).click()
  await expect(location).toHaveCount(0)
  await expect(page.getByText('Laptop list')).toBeVisible()
  await expect(page.getByText('Other list')).toBeVisible()
})

test('an empty linked station can be deleted by its owner above Android navigation', async ({ page }) => {
  let deleted: unknown
  await page.setViewportSize({ width:360, height:640 })
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const ok = (v:unknown) => ws.send(JSON.stringify({kind:'reply',id:r.id,ok:v}))
      if (r.kind === 'request' && r.engine === 'remote') {
        if (r.method === 'profiles') return ok([{id:'me',name:'Dad',this_device:true,devices:[]}])
        if (r.method === 'share_items') return ok(deleted ? [] : [{id:'rog:test',device:'rog',name:'Electric',kind:'playlist',smart:true,count:0,can_copy:true}])
        if (r.method === 'share_delete_station') {
          deleted = r.params
          return ok({deleted:true,id:r.params.id})
        }
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/playlists')
  await page.evaluate(() => document.documentElement.style.setProperty('--amp-user-safe-bottom','48px'))
  const options = page.getByRole('button',{name:'More options for Electric'})
  for (const cancel of [true,false]) {
    await options.click()
    const remove = page.getByRole('menuitem',{name:/Delete station/})
    await remove.scrollIntoViewIfNeeded()
    const b = (await remove.boundingBox())!
    expect(b.y+b.height).toBeLessThanOrEqual(592)
    await remove.click()
    const dialog = page.getByRole('dialog',{name:'Delete station'})
    const hold = dialog.getByRole('button',{name:'Hold to delete'})
    const h = (await hold.boundingBox())!
    expect(h.y+h.height).toBeLessThanOrEqual(592)
    if (cancel) {
      await dialog.getByText('Cancel',{exact:true}).click()
      await expect(dialog).toBeHidden()
      expect(deleted).toBeUndefined()
    } else {
      await hold.hover()
      await page.mouse.down()
      try { await expect.poll(() => deleted).toEqual({from_profile:'me',id:'rog:test'}) }
      finally { await page.mouse.up() }
      await expect(options).toHaveCount(0)
    }
  }
})
