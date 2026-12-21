import { test, expect } from '@playwright/test'

test('clock resumes on the next browser request after a socket closes', async ({ page }) => {
  let disconnect!: () => Promise<void>
  await page.routeWebSocket('**/api', route => {
    const server = route.connectToServer()
    disconnect = async () => {
      await server.close()
      await route.close()
    }
  })
  const connected = page.waitForEvent('websocket')
  await page.goto('http://127.0.0.1:18790/dev/engines')
  const clock = page.getByTestId('clock')
  await expect(clock).toHaveText(/^\d+$/)
  const closed = (await connected).waitForEvent('close', { timeout: 5000 })
  await disconnect()
  await closed
  const lastTick = await clock.innerText()
  await page.getByRole('button', { name: 'Echo' }).click()
  await expect(page.getByTestId('reply')).toHaveText('{"hello":"v2"}')
  await expect(clock).not.toHaveText(lastTick, { timeout: 3000 })
})
