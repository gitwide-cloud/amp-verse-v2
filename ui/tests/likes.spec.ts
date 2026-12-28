import { expect, test } from '@playwright/test'

test('Player heart retries a failed Likes lookup, explains rejected writes and reuses the playlist', async ({ page }) => {
  const song = 'server:' + 'a'.repeat(64) + ':track'
  const saved: string[] = []
  let creates = 0
  let lookupFailed = false
  let writeFailed = false
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const ok = (v: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: v }))
      const fail = (message: string) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'failed', message } }))
      if (r.engine === 'player' && r.method === 'state') return ok({ state: 'paused', song, queue_index: 0 })
      if (r.engine === 'library' && r.method === 'song' && r.params.id === song) return ok({ id: song, title: 'Night', tags: { artist: 'Fixture' } })
      if (r.engine === 'library' && r.method === 'artwork') return ok(null)
      if (r.engine !== 'playlists') return server.send(m)
      if (r.method === 'list') {
        if (!lookupFailed) { lookupFailed = true; return fail('Temporary lookup failure') }
        return ok([{ id: 'existing', name: 'Likes', smart: false }])
      }
      if (r.method === 'create') { creates++; return ok({ id: 'duplicate' }) }
      if (r.method === 'get') return ok({ song_ids: saved })
      if (r.method === 'add') {
        if (!writeFailed) { writeFailed = true; return fail('Could not save the track') }
        expect(r.params.id).toBe('existing')
        saved.push(...r.params.song_ids)
        return ok({ id: 'existing' })
      }
      if (r.method === 'remove') {
        expect(r.params).toEqual({ id: 'existing', positions: [0] })
        saved.pop()
        return ok({ id: 'existing' })
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/music')
  const player = page.locator('[data-part="now-playing"]')
  const like = player.getByRole('button', { name: 'Like Night', exact: true })
  await like.click()
  await expect(page.getByRole('alert').filter({ hasText: 'Could not save the track' })).toBeVisible()
  await expect(like).toHaveAttribute('aria-pressed', 'false')
  await like.click()
  const unlike = player.getByRole('button', { name: 'Unlike Night', exact: true })
  await expect(unlike).toHaveAttribute('aria-pressed', 'true')
  expect(saved).toEqual([song])
  await unlike.click()
  await expect(like).toHaveAttribute('aria-pressed', 'false')
  expect(saved).toEqual([])
  expect(creates).toBe(0)
})
