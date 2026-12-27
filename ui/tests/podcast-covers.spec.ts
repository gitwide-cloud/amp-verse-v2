import { expect, test } from '@playwright/test'
import { readFileSync } from 'node:fs'

test('Android podcast covers render in subscriptions and Discover with an initial for failed images', async ({ page }) => {
  await page.setViewportSize({ width: 393, height: 852 })
  const policy = JSON.parse(readFileSync('../hosts/android/tauri.conf.json', 'utf8')).app.security.csp
  const images = policy.split(';').find((v: string) => v.trim().startsWith('img-src'))
  expect(images?.split(/\s+/)).toContain('https:')
  await page.addInitScript(policy => {
    document.addEventListener('DOMContentLoaded', () => {
      const meta = document.createElement('meta')
      meta.httpEquiv = 'Content-Security-Policy'
      meta.content = policy
      document.head.append(meta)
    }, { once: true })
  }, images)
  await page.route('https://covers.example/**', route => route.request().url().endsWith('bad')
    ? route.fulfill({ status: 404 })
    : route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40"/></svg>' }))
  const show = { id: 'a', title: 'Audio', author: 'Fixture', url: 'https://feeds.example/a', artwork: 'https://covers.example/a', categories: [], description: '', count: 0 }
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return
      if (r.engine === 'player') {
        const state = { state: 'stopped', queue_index: null, seconds: 0, duration: 0, ids: [], volume: 1 }
        return ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: state }))
      }
      if (r.engine !== 'podcasts') return ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: [] }))
      const ok = r.method === 'list' ? [show] : r.method === 'suggested'
        ? [show, { ...show, title: 'Broken', url: 'https://feeds.example/b', artwork: 'https://covers.example/bad' }]
        : []
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
    })
  })
  await page.goto('http://127.0.0.1:18790/#/podcasts')
  // Issue 360: your shows are on the Shows tab; the Overview opens first.
  await page.getByRole('button', { name: 'Shows', exact: true }).click()
  await expect(page.locator('.tart img')).toHaveJSProperty('naturalWidth', 40)
  await page.getByRole('button', { name: 'Discover more' }).click()
  await expect(page.locator('.card img').first()).toHaveJSProperty('naturalWidth', 40)
  await expect(page.locator('.card .ph')).toHaveText('B')
})
