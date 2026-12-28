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

// Replacement requires a separate deliberate confirmation. Keep both must preserve the original.
test('Downloader offers safe choices when a source name is already installed', async ({ page }) => {
  const path = '/fixture/new-source.zip'
  const writes: unknown[] = []
  let replaceable = true
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'downloader') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.method === 'providers') return reply(['fixture'])
      if (r.method === 'inspect_source') return reply({ name: 'fixture', hosts: ['example.com'], runtime: 'direct', files: 1, size: 1400, conflict: true, can_replace: replaceable })
      if (r.method === 'add_source') {
        writes.push(r.params)
        return reply({ name: r.params.name ?? 'fixture' })
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/downloader')
  const add = page.getByRole('button', { name: /Manage sources/ })
  const review = page.getByRole('dialog', { name: 'fixture already exists' })
  const check = page.getByRole('button', { name: 'Check source' })
  async function open() {
    await add.click()
    await page.getByRole('button', { name: /Import a source/ }).click()
    await page.getByLabel('Path to the source folder or .zip').fill(path)
    await check.click()
  }
  await open()
  await expect(review.getByRole('button', { name: 'Add source' })).toBeDisabled()
  await review.getByLabel('Replace the installed source').check()
  await expect(review.getByText(/overwrite the installed copy/)).toBeVisible()
  await review.getByRole('button', { name: 'Cancel' }).click()
  await check.click()
  expect(writes).toEqual([])
  await review.getByLabel('Replace the installed source').check()
  await review.getByRole('button', { name: 'Confirm replacement' }).click()
  await expect(review).toBeHidden()
  expect(writes).toEqual([{ path, conflict: 'replace' }])
  replaceable = false
  await open()
  await expect(review.getByLabel('Replace the installed source')).toHaveCount(0)
  await review.getByLabel('Rename the new source').check()
  const name = review.getByLabel('New source name')
  const save = review.getByRole('button', { name: 'Add renamed source' })
  await name.fill('FIXTURE')
  await expect(save).toBeDisabled()
  await name.fill('Fixture 2')
  await save.click()
  await expect(review).toBeHidden()
  expect(writes).toEqual([{ path, conflict: 'replace' }, { path, conflict: 'rename', name: 'Fixture 2' }])
})

test('Downloader confirms removal, handles active jobs and keeps external sources', async ({ page }) => {
  let attempts = 0
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'downloader') return server.send(m)
      const ok = (value: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: value }))
      if (r.method === 'providers') return ok([
        { name: 'External', removable: false }, { name: 'Server', synced: true },
        ...(attempts < 2 ? [{ name: 'Fixture', removable: true }] : []),
      ])
      if (r.method === 'remove_source') {
        expect(r.params).toEqual({ name: 'Fixture' })
        if (++attempts === 1) return ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'busy', message: 'Wait for active downloads.' } }))
        return ok(null)
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/downloader')
  await page.getByRole('button', { name: /Manage sources/ }).click()
  const manager = page.getByRole('dialog', { name: 'Manage sources' })
  const start = manager.getByRole('button', { name: 'Uninstall Fixture' })
  await expect(manager.getByRole('button', { name: /Uninstall/ })).toHaveCount(1)
  await start.click()
  const dialog = page.getByRole('dialog', { name: 'Uninstall Fixture?' })
  await expect(dialog.getByText(/downloaded files and playlists/)).toBeVisible()
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await start.click()
  expect(attempts).toBe(0)
  const confirm = dialog.getByRole('button', { name: 'Uninstall source' })
  await confirm.click()
  await expect(dialog.getByRole('alert')).toHaveText('Wait for active downloads.')
  await confirm.click()
  await expect(manager.getByText('External', { exact: true })).toBeVisible()
  await expect(manager.getByRole('button', { name: /Uninstall/ })).toHaveCount(0)
  expect(attempts).toBe(2)
})
