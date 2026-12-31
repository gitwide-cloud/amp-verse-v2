import { test, expect, type Page } from '@playwright/test'

async function api(page: Page, engine: string, method: string, params: unknown = {}) {
  return page.evaluate(([engine, method, params]) => new Promise<any>((resolve, reject) => {
    const s = new WebSocket('/api')
    s.onopen = () => s.send(JSON.stringify({ kind: 'request', id: 1, engine, method, params }))
    s.onmessage = e => { const m = JSON.parse(e.data); if (m.kind === 'reply') { s.close(); 'error' in m ? reject(new Error(m.error.message)) : resolve(m.ok) } }
  }), [engine, method, params] as const)
}
async function has(page: Page, id: string) {
  const modules: { id: string }[] = await api(page, 'core', 'modules', null)
  return modules.some(m => m.id === id)
}

test('Cast starts OBS, shows its address, saves a sync delay and stops', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/cast')
  test.skip(!(await has(page, 'cast')), 'This build has no Cast')
  const obs = page.locator('[data-output="obs"]')
  await expect(obs.getByText('OBS', { exact: true })).toBeVisible()
  await obs.getByRole('switch', { name: 'Cast to OBS' }).click()
  await expect(obs.getByText('Playing', { exact: true })).toBeVisible()
  await expect(page.getByText('Casting now · 1 output')).toBeVisible()
  await expect(obs.locator('code')).toHaveText(/^http:\/\/.+/)
  await obs.getByRole('button', { name: '10 ms later for OBS' }).click()
  await obs.getByRole('button', { name: '10 ms later for OBS' }).click()
  await expect.poll(async () => (await api(page, 'cast', 'outputs')).find((o: any) => o.id === 'obs').ms).toBe(20)
  await obs.getByRole('button', { name: /^Delay for OBS/ }).dblclick()
  await expect.poll(async () => (await api(page, 'cast', 'outputs')).find((o: any) => o.id === 'obs').ms).toBe(0)
  await page.getByRole('button', { name: 'Stop all' }).click()
  await expect(page.getByText('Not casting')).toBeVisible()
})

test('Remote starts a guest session with a QR code, changes a switch, and ends it', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/remote')
  test.skip(!(await has(page, 'remote')), 'This build has no Remote')
  await page.getByRole('button', { name: 'Start guest session' }).click()
  await expect(page.getByRole('img', { name: 'QR code to join the party session' })).toHaveAttribute('src', /^data:image\/gif/, { timeout: 15000 })
  await expect(page.locator('code')).toHaveText(/\/guest\//)
  const skip = page.getByRole('switch', { name: 'Skip', exact: true })
  await skip.click()
  await expect(skip).toHaveAttribute('aria-checked', 'true')
  await skip.click()
  await page.getByRole('button', { name: 'End session' }).click()
  await expect(page.getByRole('button', { name: 'Start guest session' })).toBeVisible()
  await expect(page.getByRole('img', { name: 'QR code to join the party session' })).toHaveCount(0)
})

test('Remote control password needs 6 characters and matching entries', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/remote')
  test.skip(!(await has(page, 'remote')), 'This build has no Remote')
  await page.getByRole('switch', { name: 'Control this device from another device' }).click()
  const on = page.getByRole('button', { name: 'Turn on' })
  await page.getByLabel('New password for control from other devices').fill('short')
  await expect(page.getByText('Use at least 6 characters.')).toBeVisible()
  await expect(on).toBeDisabled()
  await page.getByLabel('New password for control from other devices').fill('fixture-password-1')
  await page.getByLabel('Type the password again').fill('fixture-password-2')
  await expect(page.getByText('The two passwords don\'t match.')).toBeVisible()
  await expect(on).toBeDisabled()
})

test('Remote pairs manually on a phone when discovery is empty', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 760 })
  const links: string[] = []
  let paired = false
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    server.onMessage(m => ws.send(m))
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'server') return server.send(m)
      const reply = (data: object) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ...data }))
      if (r.method === 'remote_status') return reply({ ok: { host: false, paired, name: 'OfficeComp' } })
      if (r.method === 'discover') return reply({ ok: [] })
      if (r.method === 'connect') {
        links.push(r.params.link)
        if (links.length === 1) return reply({ error: { code: 'timeout', message: 'Server did not respond.' } })
        paired = true
        return reply({ ok: {} })
      }
      if (r.method === 'control') return reply({ ok: r.params.method === 'position' ? null : [] })
      server.send(m)
    })
  })
  await page.goto('http://127.0.0.1:18790/#/remote')
  await page.getByRole('button', { name: 'Manual search' }).click()
  const input = page.getByLabel('Server IP and port or pairing link')
  await input.fill(' 192.168.1.178:18791 ')
  await input.press('Enter')
  await expect(page.getByRole('alert').filter({ hasText: 'Couldn’t connect. Server did not respond.' })).toBeVisible()
  await page.getByRole('button', { name: 'Connect', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'OfficeComp' })).toBeVisible()
  expect(links).toEqual(['ampverse://192.168.1.178:18791', 'ampverse://192.168.1.178:18791'])
})
