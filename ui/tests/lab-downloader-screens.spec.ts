import { test, expect, type Page } from '@playwright/test'
import { desktopDownloader } from './downloader-fixture'

// Lab records Chromium's fake microphone (a test tone), never a real device.
test.use({ launchOptions: { args: ['--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'] }, permissions: ['microphone'] })

async function showEditor(page: Page, screen: 'lab' | 'downloader') {
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const target = screen === 'lab' ? 'server.lab_editor' : 'core.modules'
      if (r.kind !== 'request' || r.engine + '.' + r.method !== target) return server.send(m)
      ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: screen === 'lab' ? true : desktopDownloader }))
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/' + screen)
}

test('Lab records the microphone, builds a project, splits a clip and renders with echo', async ({ page }) => {
  await showEditor(page, 'lab')
  const names = page.getByRole('textbox', { name: 'Recording name' })
  const values = async () => Promise.all((await names.all()).map(n => n.inputValue()))
  await page.waitForTimeout(500)
  const before = (await values()).length
  await page.getByRole('button', { name: 'New project' }).first().click()
  await expect(page.getByRole('textbox', { name: 'Project name' })).toBeVisible()
  await page.getByRole('button', { name: '+ Record mic' }).click()
  const stop = page.getByRole('button', { name: 'Stop mic' })
  await expect(stop).toBeVisible()
  await page.waitForTimeout(2500)
  await stop.click()
  await expect.poll(async () => (await values()).filter(v => v.startsWith('Microphone ')).length).toBe(1)
  await expect(names).toHaveCount(before + 1)

  const mute = page.getByRole('button', { name: 'Mute track 1' })
  await mute.click()
  await expect(mute).toHaveAttribute('aria-pressed', 'true')
  await mute.click()
  await expect(page.getByRole('button', { name: 'Listen to track 1 on headphones' })).toBeVisible()
  const solo = page.getByRole('button', { name: 'Solo track 1' })
  await solo.click()
  await expect(solo).toHaveAttribute('aria-pressed', 'true')
  await solo.click()
  const clips = page.locator('.clip')
  await expect(clips).toHaveCount(1)
  await expect(page.locator('.save')).toContainText('Saved')
  await page.getByRole('button', { name: 'Back to the start' }).click()
  await page.getByRole('button', { name: /Set IN/ }).click()
  await clips.first().click({ position: { x: 30, y: 30 } })
  await expect(page.locator('.time b')).toHaveText(/^0:00\.[1-9]/)
  await expect(clips.first().getByRole('slider', { name: /Trim the/ })).toHaveCount(2)
  await page.getByRole('button', { name: /Set OUT/ }).click()
  const selection = page.getByRole('button', { name: 'Selection only' })
  await selection.click()
  await expect(selection).toHaveAttribute('aria-pressed', 'true')
  await page.getByRole('button', { name: /Clip IN–OUT/ }).click()
  await expect(page.getByText(/Rendered “.* clip /)).toBeVisible({ timeout: 20000 })
  await page.getByRole('button', { name: /Clear/ }).click()
  await expect(selection).toHaveCount(0)
  await page.getByRole('button', { name: 'Split at playhead' }).click()
  await expect(clips).toHaveCount(2)
  await expect(page.locator('.save')).toContainText('Saved')
  await expect(page.getByRole('button', { name: 'EQ', exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: /^Stems \(/ })).toBeVisible()

  await page.getByRole('switch', { name: 'Echo' }).click()
  await page.getByRole('button', { name: 'Render to a new recording' }).click()
  await expect(page.getByText(/Rendered “.* mix”/)).toBeVisible({ timeout: 20000 })
  await expect(names).toHaveCount(before + 3)
})

test('Downloader explains that no sources are set up and shows an empty queue', async ({ page }) => {
  await showEditor(page, 'downloader')
  const link = page.getByRole('tab', { name: /Playlist link/ })
  await page.getByRole('tab', { name: /Wanted/ }).click()
  await expect(link).toHaveAttribute('aria-selected', 'false')
  await link.click()
  await expect(link).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByText('Recent links')).toBeHidden()
  await expect(page.getByText('No download sources yet')).toBeVisible()
  await expect(page.getByText('Nothing downloaded yet.')).toBeVisible()
})
