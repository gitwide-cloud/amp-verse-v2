import { test, expect } from '@playwright/test'

test('resolved colours are scoped to the requested device', async ({ page, request }) => {
  const host = 'http://127.0.0.1:18790'
  await page.goto(host + '/dev/engines')
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('skins')
  await page.getByRole('combobox', { name: 'Method' }).selectOption('set_resolved')
  await page.getByLabel('JSON params').fill(JSON.stringify({
    device: 'fixture', mode: 'dark', tokens: { '--amp-bg': '#123abc' },
  }))
  await page.getByRole('button', { name: 'Send' }).click()
  const url = host + '/_amp/skin.css?device='
  await expect.poll(async () => (await request.get(url + 'fixture')).text()).toContain('--amp-bg:#123abc')
  const other = await request.get(url + 'other')
  expect(other.headers()['cache-control']).toBe('no-cache')
  expect(other.headers()['content-type']).toContain('text/css')
  expect(await other.text()).toContain('--amp-bg: #0b0e13')
  const kit = await (await request.get(host + '/_amp/kit.css')).text()
  expect(kit).toContain('.amp-btn')
  expect(kit).not.toContain('@import')
})
