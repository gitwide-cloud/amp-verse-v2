import { expect, test } from '@playwright/test'

test('Lite opens installed Remote from the sidebar and saved add-on links', async ({ page }) => {
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const modules = ['remote', 'custom'].map(id => ({
        id, name: id, title: id, edition: 'lite', kind: 'addon', state: 'running',
        engines: [id], menu: { group: 'addons', order: 100 },
      }))
      const profiles = [{ id: 'p', name: 'Dad', color: '#ffd229', visibility: 'public',
        this_device: true, role: 'admin', manage: true,
        devices: ["Dad's phone", 'ROG', 'Yellow Phone'].map((name, i) => ({ name, id: String(i), this: !i })) }]
      const ok = r.engine === 'core' && r.method === 'modules' ? modules
        : r.engine === 'remote' && r.method === 'profiles' ? profiles : []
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
  const toggle = page.getByRole('button', { name: 'Profiles', exact: true })
  if (await toggle.getAttribute('aria-expanded') === 'false') await toggle.click()
  const rows = page.locator('.dev').filter({ hasText: 'Rename' })
  await expect(rows).toHaveCount(3)
  for (const row of await rows.all()) {
    const rename = await row.getByRole('button', { name: /Rename/ }).boundingBox()
    const unlink = await row.getByRole('button', { name: 'Unlink' }).boundingBox()
    expect(unlink!.x - rename!.x - rename!.width).toBeCloseTo(8, 0)
  }
})
