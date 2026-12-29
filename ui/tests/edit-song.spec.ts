import { expect, test } from '@playwright/test'

test('Quick edit keeps the selected song and the unsaved draft when opening Advanced in Library', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const id = 'test-song'
  let playing = true
  const writes: unknown[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const ok = (v: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: v }))
      if (r.engine === 'player' && r.method === 'state') return ok({ state: playing ? 'playing' : 'stopped', song: playing ? id : null, queue_index: 0 })
      if (r.engine === 'library' && r.method === 'song' && r.params.id === id) {
        return ok({ id, title: 'Night', path: 'Music/Night.mp3', tags: { title: 'Night', artist: 'Old name', genre: 'Pop' } })
      }
      if (r.engine === 'library' && r.method === 'artwork') return ok(null)
      if (r.engine === 'player' && r.method === 'stop') {
        writes.push(r.params)
        playing = false
        return ok(true)
      }
      if (r.engine === 'library' && r.method === 'set_tags') {
        writes.push(r.params)
        return ok(null)
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/music')
  await page.locator('[data-part="now-playing"]').getByRole('button', { name: 'Options for Night' }).click()
  await page.getByRole('menuitem', { name: 'Quick edit…' }).click()
  const quick = page.getByRole('dialog', { name: 'Quick edit' })
  await quick.getByLabel('Artist').fill('New name')
  await quick.getByRole('button', { name: 'Use artist and title' }).click()
  await expect(quick.getByLabel('Filename')).toHaveValue('New name - Night.mp3')
  await quick.getByRole('button', { name: 'Reset filename' }).click()
  await expect(quick.getByLabel('Filename')).toHaveValue('Night.mp3')
  await quick.getByLabel('Filename').fill('../invalid.mp3')
  await expect(quick.getByRole('alert')).toContainText('without folders')
  await quick.getByLabel('Filename').fill('New.mp3')
  await quick.getByRole('button', { name: 'Advanced' }).click()
  await expect(page).toHaveURL(/#\/library\/songs\/edit\/test-song$/)
  const editor = page.getByRole('dialog', { name: 'Edit song in Library' })
  await expect(editor.getByLabel('Artist')).toHaveValue('New name')
  await expect(editor.getByLabel('Filename')).toHaveValue('New.mp3')
  await editor.getByLabel('Genre').fill('')
  expect(writes).toEqual([])
  await editor.getByRole('button', { name: 'Stop and rename' }).click()
  await expect(editor).toBeHidden()
  expect(writes).toEqual([{ song: id }, { id, tags: { artist: 'New name', genre: null }, filename: 'New.mp3' }])
})
