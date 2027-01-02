import { test, expect } from '@playwright/test'

// ICQ › Accounts with faked replies (issue 301), so it runs before the engine ships profiles.
test('ICQ lists profiles, answers a request, and shows parental controls only where the server allows', async ({ page }) => {
  const profiles = [
    { id: 'p', name: 'Pedro', color: '#ffd229', visibility: 'public', devices: [{ id: 'd1', name: 'Pixel' }], this_device: true, role: 'admin', manage: true, link_requests: [{ request: 'link1', name: 'New tablet', expires: Date.now() + 600000 }] },
    { id: 'k', name: 'Kenny', color: '#3ddc84', visibility: 'private', devices: [{ id: 'd2', name: "Kenny's phone" }], child: true, parents: ['p'], max_rating: 'teen', has_password: true, can_view: true, why: 'parent', manage: true },
    { id: 'w', name: 'Wife', color: '#a78bfa', visibility: 'public', devices: [], can_view: true, why: 'household' },
  ]
  const requests = [{ request: 'r1', status: 'pending', from_profile: 'w', from_name: 'Wife', kind: 'playlist', name: 'Edm' }]
  const asked: Record<string, unknown> = {}
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.method === 'icq' && r.params.op === 'directory') return reply({ enabled: false, host: true, me: profiles[0], profiles })
      if (r.kind !== 'request' || r.engine !== 'icq') return server.send(m)
      if (r.method === 'profiles') return reply(profiles)
      if (r.method === 'requests') return reply(r.params.status === 'all' ? requests : requests.filter(item => item.status === 'pending'))
      if (r.method === 'profile_answer_link') { asked.link = r.params; profiles[0].link_requests = []; return reply(null) }
      if (r.method === 'share_grant') { asked.grant = r.params; requests[0].status = 'allowed'; return reply(null) }
      if (r.method === 'profile_set_limits') { asked.limits = r.params; profiles[1].max_rating = r.params.max_rating; return reply(null) }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/icq')

  await expect(page.getByRole('complementary', { name: 'Pedro' })).toBeVisible()
  const req = page.getByRole('region', { name: 'Requests' }).filter({ hasText: 'requested' })
  await expect(req.getByText('Wife requested Edm')).toBeVisible()
  await req.getByRole('button', { name: 'Allow' }).click()
  expect(asked.grant).toEqual({ request: 'r1' })
  await expect(page.getByText('Wife requested Edm')).toHaveCount(0)

  await page.getByText('Approved access (1)').click()
  await expect(page.getByText('Wife can access Edm (playlist)')).toBeVisible()

  const list = page.locator('.split')
  await expect(list.getByText('THIS DEVICE', { exact: true })).toBeVisible()
  await list.getByRole('button', { name: 'Allow' }).click()
  expect(asked.link).toEqual({ profile: 'p', request: 'link1', allow: true })
  await expect(list.getByText('New tablet')).toHaveCount(0)
  await expect(list.locator('li').filter({ hasText: 'Kenny' }).getByRole('button', { name: 'View profile' })).toBeVisible()
  await list.getByRole('button', { name: /^K\s*Kenny/ }).click()
  await expect(list.getByText('Parental controls')).toBeVisible()
  await list.getByRole('radio', { name: /Explicit \(R\)/ }).check()
  await expect(list.getByText('Unsaved changes')).toBeVisible()
  expect(asked.limits).toBeUndefined()
  await list.getByRole('button', { name: 'Save' }).click()
  await expect.poll(() => asked.limits).toEqual({ profile: 'k', max_rating: 'explicit', allow_unrated: false })
  await expect(list.getByText('Changes saved', { exact: true })).toBeVisible()

  // Without manage, no parental controls.
  await list.getByRole('button', { name: /^W\s*Wife/ }).click()
  await expect(list.getByText('Parental controls')).toHaveCount(0)
})
