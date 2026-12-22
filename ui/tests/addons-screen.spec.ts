import { test, expect } from '@playwright/test'

// The add-on manager screen against a fresh profile. Changes nothing on disk.
test('Manage add-ons shows what came with this build, the official list, and checks a file before installing', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/addons')
  await expect(page.getByRole('tab', { name: 'Installed' })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByText('Add-ons aren\'t sandboxed', { exact: false }).first()).toBeVisible()

  await page.getByRole('tab', { name: 'Get add-ons' }).click()
  await expect(page.getByText(/add-on list|No add-ons in the list|Install…|Getting the list|Couldn't get/).first()).toBeVisible()

  await page.getByRole('tab', { name: 'From a file' }).click()
  const check = page.getByRole('button', { name: 'Check package' })
  await expect(check).toBeDisabled()
  await page.getByLabel('Path to the add-on package').fill('/no/such/folder/missing.ampaddon')
  await check.click()
  await expect(page.locator('p.note[role="status"]')).toBeVisible()
  await expect(page.getByRole('dialog')).toHaveCount(0)
})
