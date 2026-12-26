import { expect, test } from '@playwright/test'

test('Bookshelf pages the local and paired grids and searches beyond the first page', async ({ page }) => {
  const rows = (label: string) => Array.from({ length: 86 }, (_, i) => ({
    id: label + i, title: label + i + ' Story', kind: 'audiobook', author: 'Fixture', position: 0,
    finished: false, duration: 10, locked: false, transcript: 'none', offline: 'none',
  }))
  const local = rows('Local')
  const paired = rows('Server')
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'bookshelf') return server.send(m)
      const ok = r.method === 'list' ? local : r.method === 'server_list'
        ? { name: 'Home', books: [...local, ...paired] } : []
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/bookshelf')
  const books = page.getByRole('list', { name: 'Books', exact: true }).locator('li')
  const remote = page.getByRole('list', { name: 'Books on Home' }).locator('li')
  await expect(books).toHaveCount(80)
  await expect(remote).toHaveCount(80)
  const search = page.getByLabel('Search Bookshelf', { exact: true })
  await search.fill('85 Story')
  await expect(books).toHaveCount(1)
  await expect(remote).toHaveCount(1)
  await search.fill('')
  await page.getByRole('button', { name: 'Show more books', exact: true }).click()
  await page.getByRole('button', { name: 'Show more server books' }).click()
  await expect(books).toHaveCount(86)
  await expect(remote).toHaveCount(86)
})
