import { test, expect } from '@playwright/test'

test('player selects the null sink and edits its queue', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('player')
  const reply = page.getByTestId('reply')
  async function send(method: string, params: object) {
    await page.getByRole('combobox', { name: 'Method' }).selectOption(method)
    await page.getByLabel('JSON params').fill(JSON.stringify(params))
    await page.getByRole('button', { name: 'Send' }).click()
  }
  await send('outputs', {})
  await expect(reply).toContainText('"null"')
  await send('set_output', { device_id: 'null' })
  await expect(reply).toHaveText('null')
  await send('settings', {})
  await expect(reply).toContainText('"device_id":"null"')
  await send('set_queue', { ids: ['a', 'b'], start: 1 })
  await expect(reply).toHaveText('null')
  await send('state', {})
  await expect(reply).toContainText('"song":"b"')
  await send('set_queue', { ids: [], start: 0 })
  await expect(reply).toHaveText('null')
})
