import { test, expect } from '@playwright/test'

for (const kind of ['playlist', 'smart', 'crate']) {
  test('DJ source and explicit offline analysis for ' + kind, async ({ page }) => {
    const playlist = { id: 'mix', name: 'Morning', smart: kind === 'smart', kind, folder: '' }
    const source = { playlist_id: playlist.id, source_type: kind }
    const writes: unknown[] = []
    let start: unknown
    await page.routeWebSocket(/\/api$/, ws => {
      const server = ws.connectToServer()
      const manifests = new Set<number>()
      ws.onMessage(m => {
        const r = JSON.parse(String(m))
        const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
        if (r.kind !== 'request') return server.send(m)
        if (r.engine === 'core' && r.method === 'manifest') manifests.add(r.id)
        if (r.engine === 'playlists' && r.method === 'list') return reply([playlist])
        if (r.engine === 'playlists' && r.method === 'get')
          return reply({ playlist, song_ids: ['s1'], songs: [{ id: 's1', title: 'Song', artist: 'Test' }], filters: [] })
        if (r.engine === 'dj.ai') {
          if (r.method === 'offline_status') return reply({ offline: false })
          if (r.method === 'set_offline') { writes.push(r.params); return reply({ offline: r.params.offline }) }
          if (r.method === 'start') { start = r.params; return reply({}) }
        }
        server.send(m)
      })
      server.onMessage(m => {
        const r = JSON.parse(String(m))
        if (r.kind === 'reply' && manifests.delete(r.id)) {
          r.ok.push({ id: 'dj', state: 'running', methods: [{ name: 'load' }] },
            { id: 'dj.ai', state: 'running', methods: ['start', 'offline_status', 'set_offline'].map(name => ({ name })) })
          return ws.send(JSON.stringify(r))
        }
        ws.send(m)
      })
    })
    await page.goto('http://127.0.0.1:18790/#/library/playlists')
    const options = page.getByRole('button', { name: 'Playlist options' })
    await options.click()
    await page.getByText('Keep DJ analysis offline', { exact: true }).click()
    await expect.poll(() => writes.length).toBe(1)
    await options.click()
    await page.getByText('Stop keeping DJ analysis offline', { exact: true }).click()
    await expect.poll(() => writes.length).toBe(2)
    await options.click()
    await page.getByText('Send to DJ', { exact: true }).click()
    await expect.poll(() => start).toMatchObject(source)
    expect(writes).toEqual([{ ...source, offline: true }, { ...source, offline: false }])
  })
}
