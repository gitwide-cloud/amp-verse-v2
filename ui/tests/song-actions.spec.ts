import { test, expect } from '@playwright/test'

// Up next rows have a heart (Likes playlist) and a menu: add to a playlist or crate, or a new one.
test('heart likes a song and the menu adds it to a new crate', async ({ page }) => {
  const calls: { method: string, params: unknown }[] = []
  let likes: string[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.kind === 'request' && r.engine === 'player' && r.method === 'queue') return reply({ ids: ['s1'], start: 0 })
      if (r.kind === 'request' && r.engine === 'library' && r.method === 'songs_by_ids') return reply({ songs: [{ id: 's1', title: 'Countdown', artist: 'Sidney Samson' }], missing: [] })
      if (r.kind === 'request' && r.engine === 'library' && r.method === 'song') return reply({ title: 'Countdown', tags: { artist: 'Sidney Samson' } })
      if (r.kind === 'request' && r.engine === 'playlists') {
        calls.push({ method: r.method, params: r.params })
        if (r.method === 'list') return reply(likes.length ? [{ id: 'likes', name: 'Likes', smart: false }] : [{ id: 'p1', name: 'Edm', smart: false }])
        if (r.method === 'get') return reply({ song_ids: likes })
        if (r.method === 'create') return reply({ id: 'likes' })
        if (r.method === 'create_crate') return reply({ id: 'c1' })
        if (r.method === 'add') { if (r.params.id === 'likes') likes = [...likes, ...r.params.song_ids]; return reply(null) }
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/music/queue')
  const row = page.locator('.rows li').filter({ hasText: 'Countdown' })
  await expect(row).toBeVisible()
  await row.getByRole('button', { name: 'Like Countdown' }).click()
  await expect(row.getByRole('button', { name: 'Unlike Countdown' })).toHaveAttribute('aria-pressed', 'true')
  expect(calls.some(c => c.method === 'create')).toBe(true)
  await row.getByRole('button', { name: 'Options for Countdown' }).click()
  await page.getByRole('menuitem', { name: 'Add to playlist or crate…' }).click()
  const dlg = page.getByRole('dialog', { name: 'Add Countdown to…' })
  await dlg.getByRole('combobox', { name: 'Kind of new list' }).selectOption('crate')
  await dlg.getByRole('textbox', { name: 'New list name' }).fill('Warmup')
  await dlg.getByRole('button', { name: 'Create and add' }).click()
  await expect.poll(() => calls.find(c => c.method === 'create_crate')?.params).toEqual({ name: 'Warmup' })
  await expect.poll(() => calls.filter(c => c.method === 'add').at(-1)?.params).toEqual({ id: 'c1', song_ids: ['s1'] })
})
