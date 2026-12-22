import { test, expect, type Page } from '@playwright/test'

// Lab records Chromium's fake microphone (a test tone), never a real device.
test.use({ launchOptions: { args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'] }, permissions: ['microphone'] })

async function has(page: Page, id: string) {
  const modules: { id: string }[] = await page.evaluate(() => new Promise((resolve, reject) => {
    const s = new WebSocket('/api')
    s.onopen = () => s.send(JSON.stringify({ kind: 'request', id: 1, engine: 'core', method: 'modules', params: null }))
    s.onmessage = e => { const m = JSON.parse(e.data); if (m.kind === 'reply') { s.close(); m.ok ? resolve(m.ok) : reject(new Error('modules')) } }
  }))
  return modules.some(m => m.id === id)
}

test('Lab records the microphone, builds a project, splits a clip and renders with echo', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/lab')
  test.skip(!(await has(page, 'lab')), 'This build has no Lab')
  const names = page.getByRole('textbox', { name: 'Recording name' })
  const values = async () => Promise.all((await names.all()).map(n => n.inputValue()))
  await page.waitForTimeout(500)
  const before = (await values()).length
  await page.getByRole('button', { name: 'Record microphone' }).click()
  await page.waitForTimeout(2500)
  await page.getByRole('button', { name: /^Stop ·/ }).click()
  await expect.poll(async () => (await values()).filter(v => v.startsWith('Microphone ')).length).toBe(1)
  await expect(names).toHaveCount(before + 1)

  await page.getByRole('button', { name: 'New project' }).first().click()
  await expect(page.getByRole('textbox', { name: 'Project name' })).toBeVisible()
  const mine = page.getByRole('listitem').filter({ has: page.locator('input[aria-label="Recording name"]') })
  for (const item of await mine.all()) if ((await item.getByRole('textbox').inputValue()).startsWith('Microphone ')) { await item.getByRole('button', { name: 'Add', exact: true }).click(); break }
  const clips = page.locator('.clip')
  await expect(clips).toHaveCount(1)
  await clips.first().click({ position: { x: 30, y: 30 } })
  await expect(page.getByText(/^Playhead 0:00\.[1-9]/)).toBeVisible()
  await page.getByRole('button', { name: 'Split at playhead' }).click()
  await expect(clips).toHaveCount(2)
  await expect(page.getByText('Saved', { exact: true })).toBeVisible()

  await page.getByRole('switch', { name: 'Echo' }).click()
  await page.getByRole('button', { name: 'Render to a new recording' }).click()
  await expect(page.getByText(/Rendered “.* mix”/)).toBeVisible({ timeout: 20000 })
  await expect(names).toHaveCount(before + 2)
})

test('Downloader explains that no sources are set up and shows an empty queue', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/downloader')
  test.skip(!(await has(page, 'downloader')), 'This build has no Downloader')
  await expect(page.getByText('No download sources yet')).toBeVisible()
  await expect(page.getByText('Nothing downloaded yet.')).toBeVisible()
})
