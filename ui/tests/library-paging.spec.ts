import { test, expect } from '@playwright/test'

// The whole library loads in pages in the background, and the funnel button filters it (faked replies).
test('Library loads every page and filters by device and analysis', async ({ page }) => {
  const TOTAL = 2300
  const row = (i: number) => ({ id: `s${i}`, title: `Tone ${i}`, artist: 'Fixture', bpm: null, key: null, energy: null, cues: 0, cues_yours: false,
    analysis: i % 2 ? 'done' : 'waiting', on: [i % 3 ? 'This PC' : 'OFFICECOMP'], art: null, match: null, path: '', size: 0 })
  const asked: any[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind === 'request' && r.engine === 'library' && r.method === 'songs') {
        asked.push(r.params)
        const { offset, limit } = r.params
        const songs = Array.from({ length: Math.max(0, Math.min(limit, TOTAL - offset)) }, (_, k) => row(offset + k))
        return ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: { songs, total: TOTAL } }))
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/songs')
  await expect.poll(() => asked.filter(p => !p.on).map(p => p.offset)).toEqual(expect.arrayContaining([0, 1000, 2000]))
  await expect(page.getByText(/Showing .* of 2,300/)).toHaveCount(0)

  await page.getByRole('button', { name: 'Filters' }).click()
  const dlg = page.getByRole('dialog', { name: 'Filter songs' })
  await dlg.getByRole('radio', { name: 'OFFICECOMP' }).check()
  await dlg.getByRole('radio', { name: 'Analysed' }).check()
  await dlg.getByRole('button', { name: 'Done' }).click()
  await expect(page.getByRole('button', { name: 'Filters, 2 on' })).toBeVisible()
  expect(asked.at(-1)).toMatchObject({ on: 'OFFICECOMP', analysis: 'done' })
  // Locally filtered too (this fake ignores the filters): s3 is on OFFICECOMP and analysed, s1 is not.
  await expect(page.getByText('Tone 3', { exact: true }).first()).toBeVisible()
  await expect(page.getByText('Tone 1', { exact: true })).toHaveCount(0)
  await page.getByRole('group', { name: 'Filters on' }).getByRole('button', { name: /OFFICECOMP/ }).click()
  await expect(page.getByRole('button', { name: 'Filters, 1 on' })).toBeVisible()
})
