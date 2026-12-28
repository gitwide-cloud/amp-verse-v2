import { expect, test } from '@playwright/test'

for (const moving of [false, true]) {
  test(`Music ${moving ? 'transfers from a controllable device' : 'joins without pausing the source'}`, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    const id = 'server:' + 'a'.repeat(64) + ':song'
    const source = { device: 'abc', name: 'Pixel', title: 'Test track', artist: 'Example', seconds: 24, playing: true, id, canTransfer: moving }
    const paused = { ...source, device: 'def', name: 'Laptop', playing: false, canTransfer: true }
    let started = false
    const transfers: unknown[] = []
    await page.routeWebSocket(/\/api$/, ws => {
      const server = ws.connectToServer()
      ws.onMessage(m => {
        const r = JSON.parse(String(m))
        if (r.kind !== 'request') return server.send(m)
        const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
        if (r.engine === 'server' && r.method === 'playback_sessions') {
          if (r.params?.transfer) transfers.push(r.params.transfer)
          return reply({ sessions: [source, paused], host: false })
        }
        if (r.engine === 'player') {
          if (r.method === 'state') return reply({ state: started ? 'playing' : 'stopped', song: started ? id : null, queue_index: null })
          if (r.method === 'position') return reply({ seconds: started ? 24 : 0, duration: 180 })
          if (r.method === 'play') {
            expect(r.params).toMatchObject({ song: id, seconds: 24 })
            started = true
            return reply(null)
          }
        }
        server.send(m)
      })
      server.onMessage(m => ws.send(m))
    })
    await page.goto('http://127.0.0.1:18790/#/music')
    const header = page.locator('main.music header.mhead')
    await expect(page.getByText('Playing on Pixel · Test track', { exact: false })).toBeVisible()
    if (moving) {
      await header.getByRole('button', { name: /^Plays on/ }).click()
      await page.getByRole('menuitem', { name: 'Join / Transfer' }).click()
    } else {
      await header.getByRole('button', { name: 'Join', exact: true }).click()
    }
    const picker = page.getByRole('dialog', { name: 'Playback on other devices' })
    await expect(picker.getByRole('button', { name: 'Transfer' })).toHaveCount(moving ? 1 : 0)
    await picker.getByRole('group', { name: 'Pixel' }).getByRole('button', { name: moving ? 'Transfer' : 'Join' }).click()
    await expect(picker).toBeHidden()
    expect(started).toBeTruthy()
    expect(transfers).toEqual(moving ? [{ device: source.device, id }] : [])
  })
}
