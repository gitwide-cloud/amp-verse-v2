import { test, expect } from '@playwright/test'

// Bookshelf's "Send transcribed episode cues to Podcasts" asks for a yes before it turns on (faked replies).
test('Turning on Bookshelf transcript sharing asks first, then sends the confirmation', async ({ page }) => {
  const bookshelf = {
    update: null, icon_letter: 'B', warnings: [], id: 'bookshelf', name: 'Bookshelf', version: '2.0.0-alpha.52',
    publisher: { name: 'AMP Verse', url: null }, description: 'Organize spoken audio, chapters and bookmarks locally.',
    official: true, enabled: true, state: 'running', size_bytes: 8_100_000, runs_on: 'this device', uses: {}, needs: [],
    skin_tokens: [], skin_parts: [], provides: [], trust: 'official',
    permissions: [{ name: 'podcasts.transcript', label: 'Send transcribed episode cues to Podcasts', why: 'Share the timed text of transcribed podcast downloads with Podcasts.', granted: false, new: false }],
  }
  const grants: any[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.kind === 'request' && r.engine === 'addons' && r.method === 'list') return reply([bookshelf])
      if (r.kind === 'request' && r.engine === 'addons' && r.method === 'grant') {
        grants.push(r.params)
        if (r.params.confirm_transcript_sharing) { bookshelf.permissions[0].granted = true; return reply({ granted: true }) }
        return reply({ granted: false, confirmation_required: true })
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/addons')
  await page.getByText('Bookshelf', { exact: true }).first().click()
  await page.getByRole('switch', { name: 'Allow: Send transcribed episode cues to Podcasts' }).click()
  const dlg = page.getByRole('dialog', { name: 'Share transcripts with Podcasts?' })
  await expect(dlg).toBeVisible()
  await dlg.getByRole('button', { name: 'Share transcripts' }).click()
  await expect.poll(() => grants.length).toBe(2)
  expect(grants[1]).toEqual({ id: 'bookshelf', permission: 'podcasts.transcript', on: true, confirm_transcript_sharing: true })
  await expect(page.getByRole('switch', { name: 'Allow: Send transcribed episode cues to Podcasts' })).toHaveAttribute('aria-checked', 'true')
})
