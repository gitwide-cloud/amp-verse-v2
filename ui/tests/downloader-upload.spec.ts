import { test, expect } from '@playwright/test'

// On the server's web page, a source ZIP is uploaded from this device, then inspected (faked replies, issue 319).
test('Import a source uploads a ZIP in pieces and shows what it is before adding', async ({ page }) => {
  const pieces: { offset: number, done: boolean, upload?: string }[] = []
  let inspected: unknown = null
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'upload_source') {
        pieces.push({ offset: r.params.offset, done: r.params.done, upload: r.params.upload })
        return reply({ upload: 'u1', ...(r.params.done ? { path: '/srv/amp/staging/u1/fixture.zip' } : {}) })
      }
      if (r.kind === 'request' && r.engine === 'downloader' && r.method === 'inspect_source') {
        inspected = r.params
        return reply({ name: 'fixture', description: 'A test source.', hosts: ['example.com'], runtime: 'python', files: 2, size: 2500000 })
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/downloader')
  const add = page.getByRole('button', { name: /Manage sources/ })
  test.skip(!(await add.waitFor({ timeout: 8000 }).then(() => true, () => false)), 'This build has no Downloader')
  await add.click()
  await page.getByRole('button', { name: /Import a source/ }).click()
  // 2.5 MB → three 1 MB pieces.
  await page.locator('input[type=file]').setInputFiles({ name: 'fixture.zip', mimeType: 'application/zip', buffer: Buffer.alloc(2_500_000, 7) })
  await expect(page.getByRole('dialog', { name: /fixture/ })).toBeVisible()
  expect(pieces.map(p => p.offset)).toEqual([0, 1048576, 2097152])
  expect(pieces.map(p => p.done)).toEqual([false, false, true])
  expect(pieces[1].upload).toBe('u1')
  expect(inspected).toEqual({ path: '/srv/amp/staging/u1/fixture.zip' })
})
