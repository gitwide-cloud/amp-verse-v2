import { test, expect } from '@playwright/test'

test('DJ effects affect only the selected deck', async ({ page }) => {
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
  await page.getByRole('combobox', { name: 'Method' }).selectOption('filters')
  await page.getByLabel('JSON params').fill('{}')
  await page.getByRole('button', { name: 'Send' }).click()
  await expect(reply).toContainText('"set_auto_tune"')
  expect(JSON.parse(await reply.innerText())).toEqual(expect.arrayContaining([
    'set_eq', 'set_filter', 'set_echo', 'brake', 'set_auto_tune',
    'set_robot', 'set_lofi', 'set_reverb', 'set_flanger',
  ]))
  await send('set_filter', { deck: 'b', filter: 1 })
  await send('set_auto_tune', { deck: 'a', strength: 0.75 })
  await send('set_reverb', { deck: 'b', decay_ms: 900, mix: 0.5 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { auto_tune_strength: 0.75, filter_high_pass: false, reverb_mix: 0 },
    b: { auto_tune_strength: 0, filter_high_pass: true, filter_hz: 12000,
      reverb_decay_ms: 900, reverb_mix: 0.5 },
  })
  await send('set_robot', { deck: 'a', hz: 240, mix: 0.5 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { robot_hz: 240, robot_mix: 0.5 }, b: { robot_mix: 0 },
  })
  await send('set_lofi', { deck: 'b', bits: 6, hold_frames: 4, mix: 0.75 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { robot_mix: 0.5, lofi_mix: 0 },
    b: { robot_mix: 0, lofi_bits: 6, lofi_hold_frames: 4, lofi_mix: 0.75 },
  })
  await send('set_echo', { deck: 'a', delay_ms: 320, feedback: 0.25, mix: 0.5 })
  await send('set_flanger', { deck: 'b', rate_hz: 2, depth_ms: 6, mix: 0.75 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { echo_delay_ms: 320, echo_feedback: 0.25, echo_mix: 0.5, flanger_mix: 0 },
    b: { echo_mix: 0, flanger_rate_hz: 2, flanger_depth_ms: 6, flanger_mix: 0.75 },
  })
  await send('set_robot', { deck: 'a', hz: 240, mix: 0 })
  expect(JSON.parse(await reply.innerText())).toMatchObject({
    a: { robot_mix: 0 }, b: { lofi_mix: 0.75 },
  })
})
