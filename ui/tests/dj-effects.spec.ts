import { test, expect } from '@playwright/test'

test('DJ robot and lo-fi controls affect only the selected deck', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('dj')
  const reply = page.getByTestId('reply')
  async function send(method: string, params = {}): Promise<void> {
    await page.getByRole('combobox', { name: 'Method' }).selectOption(method)
    await page.getByLabel('JSON params').fill(JSON.stringify(params))
    await page.getByRole('button', { name: 'Send' }).click()
    if (method !== 'state') {
      await expect(reply).toHaveText('null')
      await send('state')
    }
    await expect(reply).toContainText('"crossfader"')
  }
  await send('set_robot', { deck: 'a', hz: 240, mix: 0.5 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { robot_hz: 240, robot_mix: 0.5 }, b: { robot_mix: 0 },
  })
  await send('set_lofi', { deck: 'b', bits: 6, hold_frames: 4, mix: 0.75 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { robot_mix: 0.5, lofi_mix: 0 },
    b: { robot_mix: 0, lofi_bits: 6, lofi_hold_frames: 4, lofi_mix: 0.75 },
  })
  await send('set_robot', { deck: 'a', hz: 240, mix: 0 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { robot_mix: 0 }, b: { lofi_mix: 0.75 },
  })
})
