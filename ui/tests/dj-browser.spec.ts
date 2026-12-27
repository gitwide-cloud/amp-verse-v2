import { test, expect } from '@playwright/test'

// The DJ browser lists sources on the left (Fits next, Requests, Whole library, then smart
// playlists, playlists or crates) and the chosen source's songs as a table. The menu folds.
test('DJ browser loads a playlist and the menu folds', async ({ page }) => {
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.kind === 'request' && r.engine === 'playlists' && r.method === 'list')
        return reply([{ id: 'p1', name: 'Party Hype', smart: true }, { id: 'p2', name: 'Road trip', smart: false }, { id: 'c1', name: 'Warmup', smart: false, kind: 'crate' }])
      if (r.kind === 'request' && r.engine === 'playlists' && r.method === 'get')
        return reply({ playlist: { id: 'p1', name: 'Party Hype', smart: true, folder: '' }, song_ids: ['s1', 's2'], filters: [] })
      if (r.kind === 'request' && r.engine === 'library' && r.method === 'song')
        return reply({ title: r.params.id === 's1' ? 'First Song' : 'Second Song', tags: { artist: 'Tester' }, preparation: { bpm: 124, key: '8A' } })
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/dj')
  const browser = page.getByRole('region', { name: 'Song browser' })
  await browser.getByRole('button', { name: 'Crates', exact: true }).click()
  await expect(browser.getByRole('button', { name: 'Warmup' })).toBeVisible()
  await browser.getByRole('button', { name: 'Playlists', exact: true }).click()
  await expect(browser.getByRole('button', { name: 'Road trip' })).toBeVisible()
  await expect(browser.getByRole('button', { name: 'Warmup' })).toBeHidden()
  await browser.getByRole('button', { name: 'Party Hype' }).click()
  await expect(browser.getByText('Party Hype · 2 songs')).toBeVisible()
  await expect(browser.getByText('First Song')).toBeVisible()
  await expect(browser.getByRole('button', { name: 'Load Second Song on deck B' })).toBeVisible()
  await expect(browser.getByRole('button', { name: /DJ.Ai/ })).toBeVisible()

  await expect(page.getByRole('navigation', { name: 'AMP Verse' })).toBeVisible()
  await page.getByRole('radio', { name: 'Pro', exact: true }).click()
  await expect(page.getByRole('navigation', { name: 'AMP Verse' })).toBeHidden()
  await page.getByRole('button', { name: 'Show menu' }).click()
  await expect(page.getByRole('navigation', { name: 'AMP Verse' })).toBeVisible()
  await page.getByRole('button', { name: 'Hide menu' }).click()
  await expect(page.getByRole('navigation', { name: 'AMP Verse' })).toBeHidden()
})
