import { expect, test } from '@playwright/test'

test('OfficeComp filters before paging and scroll reaches tracks beyond row 200', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const rows = Array.from({ length: 205 }, (_, i) => ({
    id: 'fixture-' + i, title: 'Paging tone ' + i, artist: 'Fixture', on: [i === 0 ? 'This phone' : 'OfficeComp'],
    path: '', size: 1, cues: 0, analysis: 'waiting'
  }))
  const offsets: number[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(msg => {
      const r = JSON.parse(String(msg))
      if (r.kind !== 'request' || r.engine !== 'library' || r.method !== 'songs') return server.send(msg)
      const { device, offset, limit } = r.params
      const all = rows.filter(row => !device || row.on.includes(device))
      if (device === 'OfficeComp') offsets.push(offset)
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: { songs: all.slice(offset, offset + limit), total: all.length } }))
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/songs')
  const devices = page.getByRole('group', { name: 'Show music from' })
  await devices.getByText('OfficeComp').click()
  await expect.poll(() => offsets.includes(0)).toBe(true)
  await expect(page.getByRole('table').getByText('Paging tone 200', { exact: true })).toHaveCount(1)
  await page.getByRole('button', { name: 'Load more' }).scrollIntoViewIfNeeded()
  await expect(page.getByRole('table').getByText('Paging tone 204', { exact: true })).toHaveCount(1)
  expect(offsets).toContain(200)
  await devices.getByText('This phone').click()
  await expect(page.getByRole('table').getByText('Paging tone 0', { exact: true })).toBeVisible()
  await expect(page.getByRole('table').getByText('Paging tone 204', { exact: true })).toHaveCount(0)
})
