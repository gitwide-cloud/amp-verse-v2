import { test, expect } from '@playwright/test'
import { desktopDownloader } from './downloader-fixture'

// The audio stream to fetch is chosen apart from the saved format, and both go to downloader.download (faked replies).
test('Downloader sends the chosen stream and the save-as format', async ({ page }) => {
  const asked: any[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const ok = (v: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: v }))
      if (r.kind === 'request' && r.engine === 'core' && r.method === 'modules') return ok(desktopDownloader)
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'providers') return ok(['youtube'])
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'detect') return ok({ provider: 'youtube' })
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'resolve')
        return ok({ title: 'Mix', provider: 'youtube', kind: 'playlist', art: null, tracks: [
          { item: 'a1', title: 'Tone', artist: 'Fixture', seconds: 3, library: { status: 'missing' } },
          { item: 'b1', title: 'Other tone', artist: 'Fixture', seconds: 4, library: { status: 'check', id: 's', title: 'Tone B' } },
        ] })
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'download') { asked.push(r.params); return ok({ job: 1 }) }
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'queue') return ok([])
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/downloader')
  const field = page.getByLabel('Playlist link or search')
  await page.getByRole('group', { name: 'Audio stream to fetch' }).getByRole('button', { name: 'Opus' }).click()
  await page.getByRole('button', { name: 'MP3', exact: true }).last().click()
  await field.fill('https://example.com/playlist/1')
  await page.getByRole('button', { name: 'Open' }).click()
  await expect(page.getByRole('tab', { name: 'All 2' })).toHaveAttribute('aria-selected', 'true')
  await page.getByRole('tab', { name: 'To check 1' }).click()
  await expect(page.getByRole('button', { name: 'Same', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: '⟳ Get', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: '↓ Download', exact: true })).toHaveCount(0)
  await page.getByRole('tab', { name: 'Missing 1' }).click()
  await page.getByRole('button', { name: '↓ Download', exact: true }).click()
  await expect.poll(() => asked.length).toBe(1)
  expect(asked[0]).toMatchObject({ provider: 'youtube', item: 'a1', format: 'MP3', stream: 'opus' })
})
