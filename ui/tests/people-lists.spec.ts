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
        return ok([{ id: 'me', name: 'Dad', this_device: true, devices: [{ id: 'rog', name: 'ROG' }] }, { id: 'k', name: 'Kenny', color: '#3ddc84', can_view: true, why: 'parent' }])
      if (r.kind === 'request' && r.engine === 'playlists' && r.method === 'list' && r.params?.as_profile === 'me')
        return ok([{ id: 'rog:a', device: 'rog', name: 'Laptop list', kind: 'playlist', can_copy: true }, { id: 'b:b', device: 'b', name: 'Other list', kind: 'playlist', can_copy: true }])
      if (r.kind === 'request' && r.engine === 'playlists' && r.method === 'list' && r.params?.as_profile === 'k')
        return ok([{ id: 'g', name: 'Gaming mix', kind: 'playlist', can_copy: true, count: 64 }, { id: 'p', name: 'Party mix', kind: 'playlist', requested: null }])
      if (r.kind === 'request' && r.engine === 'remote' && r.method === 'share_request') { asked.request = r.params; return ok({ request: 'r1' }) }
      if (r.kind === 'request' && r.engine === 'playlists' && r.method === 'copy') { asked.copy = r.params; return ok({ id: 'new' }) }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/playlists')
  const people = page.getByRole('region', { name: 'People' })
  await people.getByRole('button', { name: /Kenny/ }).click()
  await expect(people.getByText("Kenny's lists · you're a parent")).toBeVisible()
  await expect(people.getByText('Gaming mix')).toBeVisible()
  await people.getByRole('button', { name: 'Copy' }).click()
  expect(asked.copy).toEqual({ id: 'g', from_profile: 'k' })
  await people.getByRole('button', { name: 'Request' }).click()
  expect(asked.request).toEqual({ kind: 'playlist', id: 'p', from_profile: 'k' })
  await expect(people.getByText('Requested')).toBeVisible()
  const locations = page.getByRole('group', { name: 'Playlist location' })
  await locations.getByRole('button', { name: 'ROG' }).click()
  await expect(page.getByText('Laptop list')).toBeVisible()
  await expect(page.getByText('Other list')).toHaveCount(0)
  await locations.getByRole('button', { name: 'This device' }).click()
  await expect(page.getByText('Laptop list')).toHaveCount(0)
  await locations.getByRole('button', { name: 'All devices' }).click()
  await expect(people).toBeVisible()
  await expect(people.getByText('Laptop list')).toBeVisible()
  await expect(people.getByText('Other list')).toBeVisible()
})
