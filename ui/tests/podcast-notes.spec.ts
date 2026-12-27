import { expect, test } from '@playwright/test'

test('player and mini player share timestamped podcast labels, comments and existing notes', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  let note = 'Previous note'
  const episode = 'test-episode'
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'player' && r.method === 'state') return reply({ state: 'paused', song: episode, queue_index: null })
      if (r.engine === 'player' && r.method === 'position') return reply({ seconds: 75, duration: 3600 })
      if (r.engine === 'library' && r.method === 'song' && r.params.id === episode) {
        return ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'not_found', message: 'No song' } }))
      }
      if (r.engine === 'podcasts' && r.method === 'downloads') return reply([{ episode: { id: episode }, note }])
      if (r.engine === 'podcasts' && r.method === 'set_note') {
        expect(r.params.episode).toBe(episode)
        note = r.params.note
        return reply({})
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/music')
  await page.locator('main.music').getByRole('button', { name: 'Bookmark', exact: true }).click()
  await expect(page.getByText('Bookmark at 1:15')).toBeVisible()
  await page.getByLabel('Bookmark label').fill('Interview')
  await page.locator('summary').filter({ hasText: 'Comment' }).click()
  await page.getByRole('textbox', { name: 'Comment' }).fill('Check this reference')
  await page.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByLabel('Bookmark label')).toBeHidden()
  await page.goto('http://127.0.0.1:18790/#/library/songs')
  await page.reload()
  await page.locator('[data-part="player-bar"]').getByRole('button', { name: 'Notes' }).click()
  await expect(page.getByText('0:00 · Previous note')).toBeVisible()
  await page.getByText('1:15 · Interview').click()
  await expect(page.getByRole('textbox', { name: 'Comment' })).toHaveValue('Check this reference')
})
