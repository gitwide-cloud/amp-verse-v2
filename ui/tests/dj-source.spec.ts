import { test, expect } from '@playwright/test'

for (const kind of ['playlist', 'smart', 'crate']) {
  test('DJ source and explicit offline analysis for ' + kind, async ({ page }) => {
    const playlist = { id: 'mix', name: 'Morning', smart: kind === 'smart', kind, folder: '' }
    const source = { playlist_id: playlist.id, source_type: kind }
    const writes: unknown[] = []
    let start: unknown
    let scope = 'profile-1'
    let pinned = false
    const rejected: unknown[] = []
    await page.routeWebSocket(/\/api$/, ws => {
      const server = ws.connectToServer()
      ws.onMessage(m => {
        const r = JSON.parse(String(m))
        const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
        if (r.kind !== 'request') return server.send(m)
        if (r.engine === 'playlists' && r.method === 'list') return reply([playlist])
        if (r.engine === 'playlists' && r.method === 'get')
          return reply({ playlist, song_ids: ['s1'], songs: [{ id: 's1', title: 'Song', artist: 'Test' }], filters: [] })
        if (r.engine === 'dj.ai') {
          if (r.method === 'offline_status') return reply({ offline: pinned, scope })
          if (r.method === 'set_offline') {
            if (r.params.expected_scope !== scope) {
              rejected.push(r.params)
              return ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'denied', message: 'The active profile changed.' } }))
            }
            writes.push(r.params)
            pinned = r.params.offline
            return reply({ offline: pinned })
          }
          if (r.method === 'start') { start = r.params; return reply({}) }
        }
        server.send(m)
      })
      // Use the real host manifest so missing exports cannot pass unnoticed.
      server.onMessage(m => ws.send(m))
    })
    await page.goto('http://127.0.0.1:18790/#/library/playlists')
    const options = page.getByRole('button', { name: 'Playlist options' })
    await options.click()
    const keep = page.getByText('Keep DJ analysis offline', { exact: true })
    await expect(keep).toBeVisible()
    scope = 'profile-2'
    await keep.click()
    await expect(page.getByText('The active profile changed.')).toBeVisible()
    expect(rejected).toEqual([{ ...source, offline: true, expected_scope: 'profile-1' }])
    expect(writes).toEqual([])
    await options.click()
    await keep.click()
    await expect.poll(() => writes.length).toBe(1)
    await page.reload()
    await options.click()
    await page.getByText('Stop keeping DJ analysis offline', { exact: true }).click()
    await expect.poll(() => writes.length).toBe(2)
    await options.click()
    await page.getByRole('menuitem', { name: 'Send to DJ', exact: true }).click()
    await expect.poll(() => start).toMatchObject(source)
    expect(writes).toEqual([true, false].map(offline => ({ ...source, offline, expected_scope: 'profile-2' })))
  })
}

test('Send a profile backup to DJ without a local playlist or Player queue change', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 840 })
  const starts: unknown[] = []
  const writes: string[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'remote' && r.method === 'profiles') return reply([{ id: 'dad', name: 'Dad', this_device: true }])
      if (r.engine === 'playlists' && r.method === 'list') return reply(r.params?.as_profile
        ? [{ id: 'rog:mix', name: 'Family mix', kind: 'playlist', count: 3, can_copy: true }] : [])
      if (r.engine === 'dj.ai' && r.method === 'start') { starts.push(r.params); return reply({}) }
      if (['playlists.copy', 'playlists.play', 'player.set_queue'].includes(r.engine + '.' + r.method)) {
        writes.push(r.method)
        return reply({})
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/playlists')
  const row = page.getByRole('listitem').filter({ hasText: 'Family mix' })
  await expect(row.getByRole('button', { name: 'Play', exact: true })).toBeVisible()
  await row.getByRole('button', { name: 'Send to DJ' }).click()
  await expect(page).toHaveURL(/#\/dj$/)
  await expect.poll(() => starts).toEqual([expect.objectContaining({ playlist_id: 'rog:mix', as_profile: 'dad', source_type: 'playlist' })])
  expect(writes).toEqual([])
})
