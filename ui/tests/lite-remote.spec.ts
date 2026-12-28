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
      const ok = r.engine === 'core' && r.method === 'modules' ? modules : []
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
})
