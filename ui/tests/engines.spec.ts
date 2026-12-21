import { test, expect } from '@playwright/test'

test('echo, clock and method console', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await expect(page.getByRole('cell', { name: 'demo' })).toBeVisible()
  await page.getByRole('button', { name: 'Echo' }).click()
  const reply = page.getByTestId('reply')
  await expect(reply).toHaveText('{"hello":"v2"}')
  const clock = page.getByTestId('clock')
  await expect(clock).toHaveText(/^\d+$/, { timeout: 2000 })
  await expect(clock).not.toHaveText(await clock.innerText(), { timeout: 2000 })
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('core')
  await page.getByRole('combobox', { name: 'Method' }).selectOption('ping')
  await page.getByRole('button', { name: 'Send' }).click()
  await expect(reply).toHaveText('"pong"')
})

for (const engine of ['playlists', 'podcasts']) {
  test(`${engine} start empty on a fresh profile`, async ({ page }) => {
    await page.goto('http://127.0.0.1:18790/dev/engines')
    await page.getByRole('combobox', { name: 'Engine' }).selectOption(engine)
    await page.getByRole('combobox', { name: 'Method' }).selectOption('list')
    await page.getByLabel('JSON params').fill('{}')
    await page.getByRole('button', { name: 'Send' }).click()
    await expect(page.getByTestId('reply')).toHaveText('[]')
  })
}
