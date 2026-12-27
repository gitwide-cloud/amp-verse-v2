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
  // Issue 360: the grid opens from the shelf's Show all books button.
  await page.getByRole('button', { name: /Show all books/ }).click()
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

test('Bookshelf distinguishes a missing reply from an empty profile and retries on the phone', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 800 })
  let attempt = 0
  let respond!: () => void
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'server' && r.method === 'remote_status') return reply({ host: false, paired: true })
      if (r.engine !== 'bookshelf') return server.send(m)
      if (r.method !== 'server_list') return reply([])
      attempt++
      if (attempt === 1) { respond = () => reply(null); return }
      reply({ name: 'Home', books: attempt === 2 ? [] : [
        { id: 'one', title: 'Test Story', kind: 'audiobook', author: 'Fixture', locked: false, offline: 'none' },
      ] })
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/bookshelf')
  await expect(page.getByText('Loading books from your server')).toBeVisible()
  await expect.poll(() => attempt).toBe(1)
  respond()
  await expect(page.getByText(/The paired server returned no shelf/)).toBeVisible()
  await page.getByRole('button', { name: 'Try again' }).click()
  await expect(page.getByText(/No books are available to this profile on Home/)).toBeVisible()
  await page.getByRole('button', { name: 'Refresh server books' }).click()
  await expect(page.getByRole('list', { name: 'Books on Home' })).toContainText('Test Story')
})
