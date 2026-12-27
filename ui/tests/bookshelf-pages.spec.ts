import { expect, test } from '@playwright/test'

test('Bookshelf pages the local and paired grids and searches beyond the first page', async ({ page }) => {
  const rows = (label: string) => Array.from({ length: 86 }, (_, i) => ({
    id: label + i, title: label + i + ' Story', kind: 'audiobook', author: 'Fixture', position: 0,
    here: label === 'Local' && i !== 85, finished: i === 85, duration: 10, locked: false, transcript: 'none', offline: 'none',
  }))
  const local = rows('Local')
  const paired = rows('Server')
  const requests: { offset: number, query: string }[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'bookshelf') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.method !== 'server_list') return reply(r.method === 'list' ? local : [])
      requests.push(r.params)
      const { offset, limit, query } = r.params
      const hits = paired.filter(b => b.title.includes(query))
      const end = offset + limit
      reply({ name: 'Home', total: hits.length, books: hits.slice(offset, end), next: end < hits.length ? end : null, syncing: false })
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/bookshelf')
  const shelf = page.getByRole('region', { name: 'My shelf' })
  await expect(shelf.getByRole('tablist', { name: 'Show' })).toContainText('Computer voice')
  await expect(shelf.getByRole('combobox', { name: 'Sort books', exact: true })).toBeVisible()
  const row = shelf.getByRole('listbox')
  await expect(row.locator('.cover')).toHaveCount(3)
  const spine = row.locator('.after .spine').first()
  const title = await spine.getAttribute('aria-label')
  await spine.click()
  await expect(row.locator('.sel .cover')).toHaveAttribute('aria-label', title + ', open')
  await row.getByLabel('Scroll left').click()
  await expect(row.locator('.sel .cover')).not.toHaveAttribute('aria-label', title + ', open')
  const toggle = shelf.getByRole('button', { name: /all books · 172/ })
  await expect(toggle).toContainText('Show all books')
  await toggle.click()
  await expect(toggle).toContainText('Hide all books')
  await page.getByRole('button', { name: 'See all 86 ›' }).click()
  const books = page.getByRole('list', { name: 'Books', exact: true }).locator('li')
  const remote = page.getByRole('list', { name: 'Books on Home' }).locator('li')
  await expect(books).toHaveCount(80)
  await expect(remote).toHaveCount(80)
  const filter = shelf.getByLabel('Filter books')
  await filter.fill('Local85')
  await expect(books).toHaveCount(1)
  await shelf.getByLabel('Where', { exact: true }).selectOption('here')
  await expect(books).toHaveCount(0)
  await shelf.getByLabel('Where', { exact: true }).selectOption('any')
  await filter.fill('')
  await shelf.getByLabel('Status', { exact: true }).selectOption('done')
  await expect(books).toHaveCount(1)
  await expect(books).toContainText('Local85 Story')
  await shelf.getByLabel('Status', { exact: true }).selectOption('any')
  await shelf.getByLabel('Sort books in the grid').selectOption('title')
  await expect(books.first()).toContainText('Local0 Story')
  const search = page.getByLabel('Search Bookshelf', { exact: true })
  await search.fill('85 Story')
  await expect(books).toHaveCount(2)
  await expect(remote).toHaveCount(1)
  await search.fill('')
  await expect(remote).toHaveCount(80)
  await page.getByRole('button', { name: 'Show more server books' }).click()
  await page.getByRole('button', { name: 'show more', exact: true }).click()
  await expect(books).toHaveCount(160)
  await page.getByRole('button', { name: 'show more', exact: true }).click()
  await expect(books).toHaveCount(172)
  await shelf.getByLabel('Where', { exact: true }).selectOption('server')
  await expect(books).toHaveCount(80)
  await expect(books.first()).toContainText('Server0 Story')
  await page.getByRole('button', { name: 'show more', exact: true }).click()
  await expect(books).toHaveCount(86)
  await expect(remote).toHaveCount(86)
  expect(requests).toContainEqual({ offset: 80, limit: 80, query: '', kind: 'all', exclude_local: true })
  await toggle.click()
  await expect(books).toHaveCount(0)
  await expect(toggle).toContainText('Show all books')
})

test('Bookshelf previews two server books and routes stream and download independently', async ({ page }) => {
  const books = ['One', 'Two', 'Three'].map(title => ({
    id: title.toLowerCase(), title, author: 'Fixture', kind: 'audiobook', position: 0, duration: 60,
    locked: false, finished: false, here: false, offline: 'none', size: 2000000, got: 0,
  }))
  const actions: unknown[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'bookshelf') return server.send(m)
      if (r.method === 'play' || r.method === 'download') actions.push([r.method, r.params])
      const ok = r.method === 'server_list' ? { name: 'Office', books } : []
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/bookshelf')
  const shelf = page.getByRole('region', { name: 'My shelf' })
  await expect(shelf).toBeVisible()
  await page.setViewportSize({width: 390, height: 800})
  const row = shelf.getByRole('listbox')
  await expect(row.locator('.cover')).toHaveCount(1)
  const original = await row.getAttribute('aria-activedescendant')
  await row.evaluate(el => {
    const at = (clientX: number) => new Touch({ identifier: 1, target: el, clientX, clientY: 120 })
    const backward = el.querySelector('.edge.r:disabled')
    el.dispatchEvent(new TouchEvent('touchstart', { bubbles: true, touches: [at(backward ? 90 : 240)] }))
    el.dispatchEvent(new TouchEvent('touchend', { bubbles: true, changedTouches: [at(backward ? 240 : 90)], cancelable: true }))
  })
  await expect(row).not.toHaveAttribute('aria-activedescendant', original!)
  await shelf.getByRole('button', {name: /Show all books · 3/}).click()
  await expect(shelf.getByRole('list', {name:'Books', exact:true}).locator('li')).toHaveCount(3)
  await shelf.getByRole('button', {name:'Back to my shelf'}).click()
  await page.setViewportSize({width: 1280, height: 800})
  const strip = page.getByRole('region', { name: 'On Office' })
  await expect(strip.getByRole('button', { name: /^Stream / })).toHaveCount(2)
  await expect(strip.getByRole('button', { name: /^Download / })).toHaveCount(2)
  await expect(strip.getByText('Three')).toHaveCount(0)
  await strip.getByRole('button', { name: 'Stream One' }).click()
  const download = strip.getByRole('button', { name: 'Download Two' })
  await download.click()
  await expect(download).toBeDisabled()
  expect(actions).toEqual([['play', { id: 'one', from_server: true }], ['download', { id: 'two' }]])
  await strip.getByRole('button', { name: 'See all 3 ›' }).click()
  await expect(strip.getByRole('list', { name: 'Books on Office' }).getByRole('listitem')).toHaveCount(3)
})

test('Bookshelf refreshes on catalog completion and ignores a late result for an older query', async ({ page }) => {
  let announce!: () => void
  let delayed!: () => void
  let ready = false
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'bookshelf') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.method !== 'server_list') return reply([])
      if (!ready) {
        announce = () => {
          ready = true
          ws.send(JSON.stringify({ kind: 'announcement', engine: 'bookshelf', topic: 'bookshelf.changed', seq: 1, data: { catalog: true } }))
        }
        return reply({ name: 'Home', books: [], next: null, total: 0, syncing: true })
      }
      const respond = () => {
        const title = r.params.query || 'Complete'
        reply({ name: 'Home', books: [{ id: title, title, kind: 'audiobook', offline: 'none', position: 0 }], next: null, total: 1, syncing: false })
      }
      if (r.params.query === 'Old') delayed = respond
      else respond()
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/bookshelf')
  await expect.poll(() => typeof announce).toBe('function')
  await expect(page.getByText('Loading books from your server')).toBeVisible()
  announce()
  await expect(page.getByRole('button', { name: 'Stream Complete' })).toBeVisible({ timeout: 1500 })
  const search = page.getByLabel('Search Bookshelf', { exact: true })
  await search.fill('Old')
  await expect.poll(() => typeof delayed).toBe('function')
  await search.fill('New')
  await expect(page.getByRole('button', { name: 'Stream New' })).toBeVisible()
  delayed()
  await page.getByRole('button', { name: 'See all 1 ›' }).click()
  await expect(page.getByRole('list', { name: 'Books on Home' })).toContainText('New')
  await expect(page.getByRole('button', { name: 'Stream Old' })).toHaveCount(0)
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
  await page.getByRole('button', { name: 'See all 1 ›' }).click()
  await expect(page.getByRole('list', { name: 'Books on Home' })).toContainText('Test Story')
})
