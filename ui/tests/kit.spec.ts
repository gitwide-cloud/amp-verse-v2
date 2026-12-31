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

  // The sheet grows out of the button, so measure once it has settled (slow CI machines finish the animation late).
  const gap = async () => {
    const b = (await button.boundingBox())!, s = (await sheet.boundingBox())!
    return Math.min(Math.abs(s.y - (b.y + b.height)), Math.abs(s.y + s.height - b.y))
  }
  // Below the button, or above it when there's no room below (the kit page grows as icons are added). Windows
  // measures about 25 px once the sheet is clamped inside the window, so allow a little more than a gap of 24.
  await expect.poll(gap, { timeout: 3000 }).toBeLessThan(32)
  const b = (await button.boundingBox())!
  const s = (await sheet.boundingBox())!
  const center = b.x + b.width / 2
  expect(s.x).toBeLessThan(center)
  expect(s.x + s.width).toBeGreaterThan(center)

  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()
  await expect(button).toBeFocused()
})

test('music screen loads from the Library engine and explains an empty library', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/')
  await expect(page.getByText(/No music yet|songs across/).first()).toBeVisible()
})

test('hold to confirm: a quick tap does nothing, holding confirms', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/dev/kit')
  const button = page.getByRole('button', { name: /Hold to delete/ })
  await button.click()
  await page.waitForTimeout(400)
  await expect(page.getByTestId('deleted')).toHaveText('Nothing removed yet')
  await button.hover()
  await page.mouse.down()
  await page.waitForTimeout(1100)
  await page.mouse.up()
  await expect(page.getByTestId('deleted')).toHaveText('Song removed')
})

test('button turns into a progress bar, then shows the result', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/dev/kit')
  await page.getByRole('button', { name: 'Prepare stems' }).click()
  await expect(page.getByRole('progressbar', { name: 'Preparing stems' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Stems ready ✓' })).toBeVisible({ timeout: 4000 })
})

test('switching modules hands over through the stage', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/')
  await expect(page.getByText(/No music yet|songs across/).first()).toBeVisible()
  await page.getByRole('navigation', { name: 'AMP Verse' }).getByRole('link', { name: /^Library/ }).click()
  // The Player shows the same Library tabs, so pick the Library screen's (the one being handed to).
  await page.getByRole('navigation', { name: 'Library sections' }).getByRole('link', { name: 'Playlist Builder' }).click()
  // Mid-handover both modules share the stage; afterwards only the new one is left.
  await expect(page.locator('.scene')).toHaveCount(1)
  await expect(page.getByText('No matching lists.')).toBeVisible()
  await expect(page.getByText(/No music yet/)).toHaveCount(0)
})

test('an open menu puts the stage in the background until it closes', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/dev/kit')
  await page.getByRole('button', { name: 'Options for Song title 4' }).first().click()
  await expect(page.locator('html')).toHaveAttribute('data-amp-focus', '')
  await page.keyboard.press('Escape')
  await expect(page.locator('html')).not.toHaveAttribute('data-amp-focus', /.*/)
})

test('on a phone the menu hides behind the logo and drops down from the top', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('http://127.0.0.1:18790/')
  const nav = page.locator('#main-nav')
  await expect(nav).toBeHidden()
  await page.getByRole('button', { name: 'Menu' }).click()
  await expect(nav).toBeVisible()
  await expect(page.locator('html')).toHaveAttribute('data-amp-focus', '')
  await nav.getByRole('link', { name: 'Library', exact: true }).click()
  await expect(nav).toBeHidden()
  await expect(page.getByRole('button', { name: 'Menu', exact: true }).getByRole('img', { name: 'AMP VERSE' })).toBeVisible()
  await expect(page).toHaveURL(/#\/library/)
  await expect(page.locator('html')).not.toHaveAttribute('data-amp-focus', /.*/)
  await page.getByRole('button', { name: 'Menu' }).click()
  await page.keyboard.press('Escape')
  await expect(nav).toBeHidden()
})

test('Library and Manager expose their own child routes in the main menu', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 640 })
  await page.goto('http://127.0.0.1:18790/#/music')
  const open = page.getByRole('button', { name: 'Menu', exact: true })
  const nav = page.locator('#main-nav')
  await open.click()
  await nav.getByRole('button', { name: 'Library sections' }).click()
  await nav.getByRole('link', { name: 'Crates', exact: true }).click()
  await expect(page).toHaveURL(/#\/library\/crates$/)
  await expect(nav).toBeHidden()
  await open.click()
  await nav.getByRole('button', { name: 'Manager sections' }).click()
  await expect(nav.locator('#library-sections')).toBeHidden()
  await nav.getByRole('link', { name: 'Updates' }).click()
  await expect(page.getByRole('tab', { name: /^Updates/ })).toHaveAttribute('aria-selected', 'true')
  await open.click()
  await nav.getByRole('link', { name: 'Updates' }).click()
  await expect(nav).toBeHidden()
  await expect(open).toBeFocused()
})
