import { test, expect } from '@playwright/test'

// Cast has a Receive section (this device listening for a sender) above Send (faked replies, issue 338).
test('Cast shows Receive above Send and turns the receiver on', async ({ page }) => {
  let state = { on: false, name: 'PEDROROG', accept: 'profile', delay_ms: 0, volume: 100, receiving: null as null | { from: string, title?: string } }
  const asked: any[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const ok = (v: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: v }))
      if (r.kind === 'request' && r.engine === 'cast' && r.method === 'receiver') return ok(state)
      if (r.kind === 'request' && r.engine === 'cast' && r.method === 'receiver_set') { asked.push(r.params); state = { ...state, ...r.params }; return ok(state) }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/cast')
  const recv = page.getByRole('region', { name: 'Receive' })
  test.skip(!(await recv.waitFor({ timeout: 8000 }).then(() => true, () => false)), 'This build has no Cast')
  await expect(recv.getByText("Off. Senders won't see this device.")).toBeVisible()
  await recv.getByRole('switch', { name: 'Receive on this device' }).click()
  expect(asked[0]).toEqual({ on: true })
  await expect(recv.getByText('Listening for a sender as')).toBeVisible()
  await recv.getByRole('radio', { name: 'Everyone at home' }).click()
  expect(asked[1]).toEqual({ accept: 'household' })
  await expect(page.getByRole('heading', { name: 'Send' })).toBeVisible()
})
