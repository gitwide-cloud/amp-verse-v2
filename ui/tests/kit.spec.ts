import { test, expect } from '@playwright/test'

// The ☰ menu grows out of its button and stays attached to it.
test('☰ menu is anchored to its button', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await page.goto('http://127.0.0.1:18790/#/dev/kit')
  const button = page.getByRole('button', { name: 'Options for Song title 4' }).first()
  await button.click()
  const sheet = page.getByRole('dialog', { name: 'Song title 4 options' })
  await expect(sheet).toBeVisible()
  await expect(page.getByRole('menuitem', { name: 'Play now' })).toBeFocused()

  const b = (await button.boundingBox())!
  const s = (await sheet.boundingBox())!
  const center = b.x + b.width / 2
  expect(s.x).toBeLessThan(center)
  expect(s.x + s.width).toBeGreaterThan(center)
  expect(Math.abs(s.y - (b.y + b.height))).toBeLessThan(16)

  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()
  await expect(button).toBeFocused()
})

test('library shows a calm message when its engine is missing', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/')
  await expect(page.getByText(/Library engine isn't in this build yet|No music yet|songs across/)).toBeVisible()
})
