import { test, expect } from '@playwright/test'

// Remote › Profiles with faked replies (issue 301), so it runs before the engine ships profiles.
test('Remote lists profiles, answers a request, and shows parental controls only where the server allows', async ({ page }) => {
  const profiles = [
    { id: 'p', name: 'Pedro', color: '#ffd229', visibility: 'public', devices: [{ id: 'd1', name: 'Pixel' }], this_device: true, role: 'admin', manage: true },
    { id: 'k', name: 'Kenny', color: '#3ddc84', visibility: 'private', devices: [{ id: 'd2', name: "Kenny's phone" }], child: true, parents: ['p'], max_rating: 'teen', has_password: true, can_view: true, why: 'parent', manage: true },
    { id: 'w', name: 'Wife', color: '#a78bfa', visibility: 'public', devices: [], can_view: true, why: 'household' },
  ]
  let requests = [{ request: 'r1', from_profile: 'w', from_name: 'Wife', kind: 'playlist', name: 'Edm' }]
  const asked: Record<string, unknown> = {}
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.kind !== 'request' || r.engine !== 'remote') return server.send(m)
      if (r.method === 'profiles') return reply(profiles)
      if (r.method === 'requests') return reply(requests)
      if (r.method === 'share_grant') { asked.grant = r.params; requests = []; return reply(null) }
      if (r.method === 'profile_set_limits') { asked.limits = r.params; return reply(null) }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/remote')

  const req = page.getByRole('region', { name: 'Requests' }).filter({ hasText: 'requested' })
  await expect(req.getByText('Wife requested Edm')).toBeVisible()
  await req.getByRole('button', { name: 'Allow' }).click()
  expect(asked.grant).toEqual({ request: 'r1' })
  await expect(page.getByText('Wife requested Edm')).toHaveCount(0)

  const list = page.getByRole('region', { name: 'Profiles' })
  await expect(list.getByText('THIS DEVICE')).toBeVisible()
  await expect(list.getByRole('button', { name: 'View (parent)' })).toBeVisible()
  await list.getByRole('button', { name: /^K\s*Kenny/ }).click()
  await expect(list.getByText('Parental controls')).toBeVisible()
  await list.getByRole('radio', { name: /Explicit \(R\)/ }).check()
  expect(asked.limits).toEqual({ profile: 'k', max_rating: 'explicit', allow_unrated: false })

  // Without manage, no parental controls.
  await list.getByRole('button', { name: /^W\s*Wife/ }).click()
  await expect(list.getByText('Parental controls')).toHaveCount(0)
})
