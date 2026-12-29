import { test, expect } from '@playwright/test'
import { desktopDownloader } from './downloader-fixture'

// A playlist track shows its download, then "Analysing…", then "In library" once the source sees it (faked replies).
test('Downloaded tracks move from Missing to Analysing to In library, and do not offer Download again', async ({ page }) => {
  let phase = 'Downloading', inLibrary = false, downloads = 0
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const ok = (v: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: v }))
      if (r.kind === 'request' && r.engine === 'core' && r.method === 'modules') return ok(desktopDownloader)
      if (r.kind !== 'request' || r.engine !== 'downloader') return server.send(m)
      if (r.method === 'providers') return ok(['youtube'])
      if (r.method === 'detect') return ok({ provider: 'youtube' })
      if (r.method === 'resolve') return ok({ title: 'Mix', provider: 'youtube', kind: 'playlist', art: null,
        tracks: [{ item: 'a1', title: 'Tone', artist: 'Fixture', seconds: 3, library: { status: inLibrary ? 'have' : 'missing' } }] })
      if (r.method === 'download') { downloads++; return ok({ job: 7 }) }
      if (r.method === 'queue') return ok(downloads ? [{ transfer_id: 't7', job: 7, phase, title: 'Tone', detail: '', files: 1, done: phase === 'Finished' ? 2 : 1, total: 2, failed: 0 }] : [])
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/downloader')
  const field = page.getByLabel('Playlist link or search')
  await page.evaluate(() => localStorage.removeItem('amp.downloader.started'))
  await field.fill('https://example.com/playlist/1')
  await page.getByRole('button', { name: 'Open' }).click()
  await page.getByRole('button', { name: '↓ Download', exact: true }).click()
  await expect(page.getByText('Downloading 50%')).toBeVisible()
  await expect(page.getByRole('button', { name: '↓ Download', exact: true })).toHaveCount(0)
  phase = 'Finished'
  await expect(page.getByText('Analysing…')).toBeVisible()
  await expect(page.getByRole('listitem').filter({ hasText: 'Tone' }).filter({ hasText: 'Analysing…' })).toContainText('Downloaded')
  inLibrary = true
  await expect(page.getByRole('tab', { name: 'In library 1' })).toBeVisible({ timeout: 10000 })
  await page.getByRole('tab', { name: 'Missing 0' }).click()
  await expect(page.getByRole('button', { name: '↓ Download', exact: true })).toHaveCount(0)
  await page.getByRole('tab', { name: 'In library 1' }).click()
  await expect(page.getByRole('listitem').filter({ hasText: 'In library' })).toContainText('Tone')
  expect(downloads).toBe(1)
})
