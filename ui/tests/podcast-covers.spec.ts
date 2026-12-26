import { expect, test } from '@playwright/test'
import { readFileSync } from 'node:fs'

test('Android podcast covers render in subscriptions and Discover with an initial for failed images', async ({ page }) => {
  await page.setViewportSize({ width: 393, height: 852 })
  const policy = JSON.parse(readFileSync('../hosts/android/tauri.conf.json', 'utf8')).app.security.csp
  const images = policy.split(';').find((v: string) => v.trim().startsWith('img-src'))
  await page.route('http://127.0.0.1:18790/', async route => {
    const response = await route.fetch()
    await route.fulfill({ response, headers: { ...response.headers(), 'content-security-policy': images } })
  })
  await page.route('https://covers.example/**', route => route.request().url().endsWith('bad')
    ? route.fulfill({ status: 404 })
    : route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40"/></svg>' }))
  const show = { id: 'a', title: 'Audio', author: 'Fixture', url: 'https://feeds.example/a', artwork: 'https://covers.example/a', categories: [], description: '', count: 0 }
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.engine !== 'podcasts') return server.send(m)
      const ok = r.method === 'list' ? [show] : r.method === 'suggested'
        ? [show, { ...show, title: 'Broken', url: 'https://feeds.example/b', artwork: 'https://covers.example/bad' }]
        : []
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/podcasts')
  await expect(page.locator('.tart img')).toHaveJSProperty('naturalWidth', 40)
  await page.getByRole('button', { name: 'Discover more' }).click()
  await expect(page.locator('.card img').first()).toHaveJSProperty('naturalWidth', 40)
  await expect(page.locator('.card .ph')).toHaveText('B')
})
