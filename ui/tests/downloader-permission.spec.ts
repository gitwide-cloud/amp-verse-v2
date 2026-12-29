import { test, expect } from '@playwright/test'
import { desktopDownloader } from './downloader-fixture'

// A missing add-on permission shows an Allow button that grants it (faked replies).
test('Downloader offers Allow when it lacks playlists.write', async ({ page }) => {
  let granted: unknown = null
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind === 'request' && r.engine === 'addons' && r.method === 'grant') { granted = r.params; return ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: { granted: true } })) }
      const ok = (v: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: v }))
      if (r.kind === 'request' && r.engine === 'core' && r.method === 'modules') return ok(desktopDownloader)
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'providers') return ok(['youtube'])
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'detect') return ok({ provider: 'youtube' })
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'resolve') return ok({ title: 'Mix', provider: 'youtube', kind: 'playlist', art: null, tracks: [] })
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'import_playlist')
        return ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'denied', message: "This add-on doesn't have permission: playlists.write" } }))
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/downloader')
  const field = page.getByLabel('Playlist link or search')
  await field.fill('https://example.com/playlist/1')
  await page.getByRole('button', { name: 'Open' }).click()
  await page.getByRole('button', { name: 'Import playlist' }).click()
  const allow = page.getByRole('button', { name: 'Allow' })
  await expect(page.getByText('Downloader needs your OK to make the playlists you import.')).toBeVisible()
  await allow.click()
  expect(granted).toEqual({ id: 'downloader', permission: 'playlists.write', on: true })
  await expect(page.getByText('Allowed. Try again.')).toBeVisible()
})
