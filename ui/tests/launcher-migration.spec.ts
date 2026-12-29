import { expect, test } from '@playwright/test'

test('tray launcher confirms the backup passphrase and sends folder maps only on restore', async ({ page }) => {
  const requests: unknown[] = []
  await page.exposeFunction('__AMP_LAUNCHER__', (name: string, args: unknown) => requests.push({ name, args }))
  await page.routeWebSocket(/\/api$/, ws => ws.onMessage(message => {
    const r = JSON.parse(String(message))
    if (r.kind !== 'request') return
    const status = { state: 'running', version: 'test', port: 18790, addresses: [], songs: 0, devices: 0, uptime_s: 0, update: { available: false } }
    const ok = r.method === 'launcher_status' ? status : r.method === 'scans' ? [] : null
    ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
  }))
  await page.goto('http://127.0.0.1:18790/#/launcher')
  await page.getByText('Server backup and restore').click()
  await page.getByText(/Remap NAS folders/).click()
  const maps = String.raw`\\NAS\Media => /mnt/media`
  await page.getByLabel(/Original folder/).fill(maps)
  const password = 'test only 🔉🔉'
  const entry = page.getByLabel(/Backup passphrase/)
  const repeat = page.getByLabel(/Repeat for backup/)
  const backup = page.getByRole('button', { name: /Back up server/ })
  const restore = page.getByRole('button', { name: /Restore server/ })
  await entry.fill('test only 🔉')
  await expect(restore).toBeDisabled()
  await entry.fill(password)
  await expect(backup).toBeDisabled()
  await repeat.fill(password)
  await backup.click()
  await expect(entry).toHaveValue('')
  await expect(repeat).toHaveValue('')
  await entry.fill(password)
  await restore.click()
  await expect.poll(() => requests).toEqual([
    { name: 'hide_launcher', args: { probe: true } },
    { name: 'backup_server', args: { password, maps: '' } },
    { name: 'restore_server', args: { password, maps } },
  ])
})
