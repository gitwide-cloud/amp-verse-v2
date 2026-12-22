import { test, expect } from '@playwright/test'
import { createHash } from 'node:crypto'

// The boot screen shows exactly one logo, even under a CSP that ignores style="" attributes
// (Tauri adds hashes to the CSP, which switches off 'unsafe-inline'; the still frame then showed too).
test('boot screen shows one logo, with style attributes blocked', async ({ page }) => {
  await page.route('http://127.0.0.1:18790/', async route => {
    const res = await route.fetch()
    const html = await res.text()
    // Like Tauri: hash every <style> block, which makes browsers ignore 'unsafe-inline' for style="" attributes.
    const hashes = [...html.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map(m => `'sha256-${createHash('sha256').update(m[1]).digest('base64')}'`).join(' ')
    const body = html.replace('<head>', `<head><meta http-equiv="Content-Security-Policy" content="style-src 'self' ${hashes} 'unsafe-inline'">`)
    await route.fulfill({ response: res, body })
  })
  // Hold the engines back so the boot screen stays up long enough to look at it.
  await page.routeWebSocket(/\/api$/, () => {})
  await page.goto('http://127.0.0.1:18790/')
  const boot = page.locator('#amp-boot')
  await expect(boot).toBeVisible()
  const shown = await boot.locator('img').evaluateAll(imgs => imgs.filter(i => getComputedStyle(i).display !== 'none' && (i as HTMLImageElement).getBoundingClientRect().height > 0).length)
  expect(shown).toBe(1)
})
