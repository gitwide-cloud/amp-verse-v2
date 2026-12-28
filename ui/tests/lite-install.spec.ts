import { expect, test } from '@playwright/test'

test('Lite keeps a failed installation reason beside Get', async ({ page }) => {
  const lab = { id: 'lab', name: 'Lab', version: '2.0.0', official: true, permissions: [], warnings: [], provides: ['engine'] }
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(message => {
      const r = JSON.parse(String(message))
      if (r.kind !== 'request') return
      const ok = r.method === 'manifest' ? [{ id: 'server', state: 'running' }]
        : r.method === 'catalog' ? { addons: [lab, { ...lab, id: 'server', name: 'Server', provides: ['server'] }], warning: null, cached: false }
        : r.method === 'inspect' ? lab : r.method === 'install' ? { needs: ['library'] } : []
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
    })
  })
  await page.goto('http://127.0.0.1:18790/#/addons')
  await page.getByRole('tab', { name: 'Browse' }).click()
  const card = (name: string) => page.getByRole('listitem').filter({ hasText: name })
  await expect(card('Server').getByRole('button', { name: 'Get' })).toBeVisible()
  const get = card('Lab').getByRole('button', { name: 'Get', exact: true })
  await get.click()
  await page.getByRole('button', { name: 'Install', exact: true }).click()
  await expect(card('Lab').getByRole('alert')).toContainText('Lab needs library')
})
