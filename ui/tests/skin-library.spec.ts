import { expect, test } from '@playwright/test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'

test('phone Settings imports a file and verifies a GitHub skin before applying it', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const dir = join(process.cwd(), '..', 'skins')
  const bytes = (name: string) => readFileSync(join(dir, name))
  const index = JSON.parse(bytes('index.json').toString())
  let corrupt = true
  const imports: string[] = []
  await page.route('https://raw.githubusercontent.com/gitwide-cloud/amp-verse-v2/main/skins/*', route => {
    const name = new URL(route.request().url()).pathname.split('/').pop()!
    const body = bytes(name)
    if (corrupt && name.endsWith('.ampskin')) body[0] ^= 1
    return route.fulfill({ body, headers: { 'Access-Control-Allow-Origin': '*' } })
  })
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    let active = 'system'
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'skins') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.method === 'list') return reply(index.skins.filter((s: { id: string }) => imports.includes(s.id)))
      if (r.method === 'active') return reply({ id: active, kind: 'amp', css_text: ':root { --gallery-test: applied }' })
      if (r.method === 'import') {
        const id = r.params.name.replace(/\.ampskin$/, '')
        expect(Buffer.from(r.params.data_base64, 'base64').equals(bytes(r.params.name))).toBe(true)
        imports.push(id)
        return reply({ skin: index.skins.find((s: { id: string }) => s.id === id), report: [] })
      }
      if (r.method === 'apply') active = r.params.id
      reply({})
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/settings')
  await page.getByRole('button', { name: /Import skin/ }).click()
  const chooser = page.waitForEvent('filechooser')
  await page.getByRole('button', { name: /Browse for a skin/ }).click()
  await (await chooser).setFiles(join(dir, 'aces-united.ampskin'))
  await page.getByRole('button', { name: 'Import and use' }).click()
  await expect(page.locator('html')).toHaveAttribute('data-amp-skin-id', 'aces-united')
  await page.getByRole('button', { name: 'Get more skins' }).click()
  const install = page.getByRole('button', { name: 'Import and use Aces United Light' })
  await install.click()
  await expect(page.getByText(/did not match the catalog/)).toBeVisible()
  expect(imports).toEqual(['aces-united'])
  corrupt = false
  await install.click()
  await expect(page.locator('html')).toHaveAttribute('data-amp-skin-id', 'aces-united-light')
  expect(await page.evaluate(() => getComputedStyle(document.documentElement).getPropertyValue('--gallery-test').trim())).toBe('applied')
})
