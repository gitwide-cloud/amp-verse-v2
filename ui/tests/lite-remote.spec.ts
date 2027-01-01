import { expect, test } from '@playwright/test'

test('Lite opens installed Remote from the sidebar and saved add-on links', async ({ page }) => {
  let name = 'Dad'
  let reads = 0
  let attempts = 0
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const modules = ['remote', 'custom'].map(id => ({
        id, name: id, title: id, edition: 'lite', kind: 'addon', state: 'running',
        engines: id === 'remote' ? [id, 'server'] : [id], menu: { group: 'addons', order: 100 },
      }))
      if (r.method === 'profile_rename') {
        if (r.params.name === 'Blocked') {
          ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'denied', message: 'Device unlinked.' } }))
          return
        }
        attempts++
        name = r.params.name
        setTimeout(() => ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'timeout', message: 'Request timed out.' } })), 500)
        return
      }
      if (r.method === 'profiles') reads++
      const profiles = [{ id: 'kid', name: 'Junior', child: true, can_view: true, why: 'parent', devices: [] },
        { id: 'p', name, color: '#ffd229', visibility: 'public',
        this_device: true, role: 'adult', manage: false,
        devices: ["Dad's phone", 'ROG', 'Yellow Phone'].map((name, i) => ({ name, id: String(i), this: !i })) }]
      if (r.method === 'icq' && r.params.op === 'directory') {
        ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: { enabled: false, host: false, me: profiles[1], profiles } }))
        return
      }
      if (r.method === 'share_items') {
        const lists = [{ id: 'pc:1', kind: 'playlist', name: 'Saved tunes', can_copy: true }]
        if (r.params.refresh) lists.push({ ...lists[0], id: 'pc:2', name: 'Fresh tunes' })
        ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: lists }))
        return
      }
      const ok = r.method === 'manifest' ? [{ id: 'remote' }, { id: 'server' }, { id: 'icq' }]
        : r.engine === 'remote' && r.method === 'session_link' ? null
        : r.engine === 'player' && r.method === 'queue' ? { ids: [] }
        : r.engine === 'core' && r.method === 'modules' ? modules
        : r.engine === 'icq' && r.method === 'profiles' ? profiles : []
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
    })
  })
  await page.goto('http://127.0.0.1:18790/#/addon/custom')
  await expect(page.getByText(/custom is installed and running/)).toBeVisible()
  await page.getByRole('link', { name: 'Remote', exact: true }).click()
  const screen = page.getByRole('heading', { name: 'Remote', exact: true })
  await expect(screen).toBeVisible()
  await page.goto('http://127.0.0.1:18790/#/addon/remote')
  await expect(screen).toBeVisible()
  await expect(page.getByText(/doesn't have a screen/)).toHaveCount(0)
  await page.setViewportSize({ width: 390, height: 844 })
  await expect(page.getByRole('button', { name: 'Profiles', exact: true })).toHaveCount(0)
  await page.goto('http://127.0.0.1:18790/#/icq')
  const rows = page.locator('.dev').filter({ hasText: 'Rename' })
  await expect(rows).toHaveCount(3)
  for (const row of await rows.all()) {
    // Measure both buttons in the same frame during the screen transition.
    const buttons = row.getByRole('button', { name: /Rename|Unlink/ })
    await expect(buttons).toHaveCount(2)
    await expect.poll(() => buttons.evaluateAll(([rename, unlink]) =>
      unlink.getBoundingClientRect().left - rename.getBoundingClientRect().right
    )).toBeCloseTo(8, 0)
  }
  await page.locator('button.row').filter({ hasText: 'Junior' }).click()
  const junior = page.getByRole('complementary', { name: 'Junior' })
  await expect(junior).toBeVisible()
  const before = reads
  await page.goto('http://127.0.0.1:18790/#/library')
  await expect(junior).toBeHidden()
  await page.goto('http://127.0.0.1:18790/#/icq')
  await expect(junior).toBeVisible()
  expect(reads).toBe(before)
  await page.locator('button.row').filter({ hasText: 'Dad' }).click()
  await page.getByRole('button', { name: 'Change name', exact: true }).click()
  await page.locator('#rn-name').fill('Papa')
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
  await expect(page.getByText('Changes pending', { exact: false })).toBeVisible()
  await expect(page.getByRole('complementary', { name: 'Papa' })).toBeVisible()
  await expect(page.getByText('Changes saved', { exact: false })).toBeVisible()
  expect(attempts).toBe(1)
  await page.getByRole('button', { name: 'Change name', exact: true }).click()
  await page.locator('#rn-name').fill('Blocked')
  await page.getByRole('dialog').getByRole('button', { name: 'Save' }).click()
  await expect(page.getByText('Changes failed. Device unlinked.')).toBeVisible()
  await expect(page.getByRole('complementary', { name: 'Papa' })).toBeVisible()
  await page.goto('http://127.0.0.1:18790/#/library/playlists')
  await expect(page.getByText('Saved tunes', { exact: true })).toBeVisible()
  const fresh = page.locator('.entry').filter({ hasText: 'Fresh tunes' })
  await expect(fresh.getByText('New', { exact: true })).toBeVisible()
})
