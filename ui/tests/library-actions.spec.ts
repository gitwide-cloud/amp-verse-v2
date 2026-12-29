import { test, expect } from '@playwright/test'

test('crate menu invokes one validated playlist action with the selected crate ID', async ({ page }) => {
  const crate = { id: 'crate:1', name: 'Party', kind: 'crate', smart: false }
  const engine = 'community.demo.tools'
  const calls: unknown[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(message => {
      const request = JSON.parse(String(message))
      if (request.kind !== 'request') return
      const key = request.engine + '.' + request.method
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: request.id, ok }))
      if (key === 'core.manifest') return reply(['addons', 'playlists', 'library', engine].map(id => ({ id, state: 'running', methods: [] })))
      if (key === 'addons.library_actions') return reply([
        { id: 'export', engine, method: 'export', applies_to: 'playlist', label: 'Export list' },
        { id: 'duplicate', engine, method: 'duplicate', applies_to: 'playlist', label: 'Export list…' },
        { id: 'track', engine, method: 'track', applies_to: 'song', label: 'Inspect song' },
      ])
      if (key === 'playlists.list') return reply([crate])
      if (key === 'playlists.get') return reply({ playlist: crate, song_ids: [], crate: { entries: [], remaining: 0, played: {} } })
      if (key === 'library.songs') return reply({ songs: [], total: 0 })
      if (request.engine === engine) calls.push([request.method, request.params])
      return reply([])
    })
  })
  await page.goto('http://127.0.0.1:18790/#/library/crates')
  await page.getByRole('button', { name: 'More options for Party' }).first().click()
  await expect(page.getByRole('menuitem', { name: /Export list/ })).toHaveCount(1)
  await expect(page.getByRole('menuitem', { name: /Inspect song/ })).toHaveCount(0)
  await page.getByRole('menuitem', { name: /Export list/ }).click()
  await expect.poll(() => calls).toEqual([['export', { playlist_id: crate.id, source_type: 'crate' }]])
})
