import { test, expect } from '@playwright/test'

test('Player saves a song station before starting DJ AI and exposes all destinations', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const events: string[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      switch (r.engine + '.' + r.method) {
        case 'core.modules': return reply([{ id: 'dj', name: 'DJ', title: 'DJ', menu: { group: 'main', order: 2 }, engines: ['dj', 'dj.ai'], kind: 'built_in', state: 'running', edition: 'full' }])
        case 'player.state': return reply({ state: 'playing', song: 'sample', queue_index: 0 })
        case 'library.song': return reply({ title: 'Glow', tags: { artist: 'Fixture' } })
        case 'library.artwork': return reply(null)
        case 'playlists.create_smart':
          events.push(r.params.station.kind + ':' + r.params.station.seed)
          return reply({ id: 'station-1' })
        case 'dj.ai.start':
          events.push((r.params.prepare_only ? 'prepare:' : 'mix:') + r.params.playlist_id)
          return reply({ ready: !!r.params.prepare_only })
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/music')
  await expect(page.getByLabel('Mix mode')).toHaveCount(0)
  await page.getByRole('button', { name: 'Options for Glow' }).first().click()
  await page.getByRole('menuitem', { name: 'Make Genius station…' }).click()
  const dialog = page.getByRole('dialog', { name: 'Make Genius station' })
  for (const name of ['Play in Player', 'Send to DJ', 'Send to DJ AI']) {
    await expect(dialog.getByRole('button', { name, exact: true })).toBeVisible()
  }
  await page.keyboard.press('Escape')
  await expect(dialog).toBeHidden()
  await page.getByRole('button', { name: 'Send to DJ AI', exact: true }).click()
  await expect(page).toHaveURL(/#\/dj$/)
  expect(events).toEqual(['similar:sample', 'prepare:station-1'])
  await page.getByRole('dialog', { name: 'DJ is ready' }).getByRole('button', { name: 'Start', exact: true }).click()
  await expect.poll(() => events).toEqual(['similar:sample', 'prepare:station-1', 'mix:station-1'])
})
