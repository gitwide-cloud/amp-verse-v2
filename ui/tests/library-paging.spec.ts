import { test, expect } from '@playwright/test'

test('Android loads on scroll and filters by device before a remote row arrives', async ({ page }) => {
  test.slow() // Exercises the full sequence of scrolling and filter changes on 2,300 rows.
  await page.setViewportSize({ width: 393, height: 852 })
  const TOTAL = 2300
  const row = (i: number) => ({ id: `s${i}`, title: `Tone ${i}`, artist: 'Fixture', bpm: 100 + (i % 40), key: `${(i % 12) + 1}A`, energy: (i % 10) + 1, genre: i % 2 ? 'House' : 'Techno', cues: 0, cues_yours: false,
    analysis: i % 2 ? 'done' : 'waiting', on: [i % 3 ? 'This PC' : 'OFFICECOMP'], art: null, match: null, path: '', size: 0 })
  const asked: any[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind === 'request' && r.engine === 'library' && r.method === 'stats')
        return ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: { songs: TOTAL, devices: 2, device_names: ['This phone', 'OFFICECOMP'] } }))
      if (r.kind === 'request' && r.engine === 'library' && r.method === 'songs') {
        asked.push(r.params)
        const { offset, limit } = r.params
        const songs = Array.from({ length: Math.max(0, Math.min(limit, TOTAL - offset)) }, (_, k) => !r.params.device && !offset ? { ...row(k), on: ['This phone'] } : row(offset + k))
        return ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: { songs, total: TOTAL } }))
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/songs')
  await expect(page.getByRole('button', { name: 'Load more' })).toBeAttached()
  expect(asked.map(p => p.offset)).toEqual([0])
  await expect(page.getByRole('group', { name: 'Song location' }).getByRole('button', { name: 'OFFICECOMP' })).toBeVisible()
  await page.getByRole('button', { name: 'Load more' }).scrollIntoViewIfNeeded()
  await expect.poll(() => asked.at(-1)?.offset).toBe(150)
  await page.getByRole('group', { name: 'Song location' }).scrollIntoViewIfNeeded()

  const locations = page.getByRole('group', { name: 'Song location' })
  await page.getByRole('button', { name: 'Select songs…' }).click()
  await page.getByRole('button', { name: 'All', exact: true }).click()
  await expect(page.getByText('2,300 picked')).toBeVisible()
  await expect(page.locator('tbody tr')).toHaveCount(300)
  await page.getByRole('toolbar').getByRole('button', { name: 'Done' }).click()
  await locations.getByRole('button', { name: 'OFFICECOMP' }).click()
  await expect.poll(() => asked.at(-1)?.device).toBe('OFFICECOMP')
  await locations.getByRole('button', { name: 'All devices' }).click()
  await expect.poll(() => asked.at(-1)?.device).toBeUndefined()
  await page.getByRole('button', { name: 'Filters' }).click()
  const dlg = page.getByRole('dialog', { name: 'Filter songs' })
  await dlg.getByRole('radio', { name: 'OFFICECOMP' }).check()
  await dlg.getByRole('radio', { name: 'Analysed' }).check()
  await dlg.getByRole('button', { name: 'Done' }).click()
  await expect(page.getByRole('button', { name: 'Filters, 2 on' })).toBeVisible()
  expect(asked.at(-1)).toMatchObject({ device: 'OFFICECOMP', analysis: 'done' })
  // Locally filtered too (this fake ignores the filters): s3 is on OFFICECOMP and analysed, s1 is not.
  await expect(page.getByText('Tone 3', { exact: true }).first()).toBeVisible()
  await expect(page.getByText('Tone 1', { exact: true })).toHaveCount(0)
  await page.getByRole('group', { name: 'Filters on' }).getByRole('button', { name: /OFFICECOMP/ }).click()
  await expect(page.getByRole('button', { name: 'Filters, 1 on' })).toBeVisible()

  // BPM, energy, key and genre.
  await page.getByRole('button', { name: 'Filters, 1 on' }).click()
  await dlg.getByRole('textbox', { name: 'BPM from' }).fill('120')
  await dlg.getByRole('textbox', { name: 'BPM to' }).fill('125')
  await dlg.getByRole('button', { name: '8A', exact: true }).click()
  await dlg.getByRole('textbox', { name: 'Genre' }).fill('house')
  await dlg.getByRole('button', { name: 'Done' }).click()
  await expect.poll(() => asked.at(-1)).toMatchObject({ bpm_min: 120, bpm_max: 125, keys: ['8A'], genre: 'house', analysis: 'done' })
  // Song 103 fits all of them: analysed (odd), House, 123 BPM, key 8A.
  await expect(page.getByText('Tone 103', { exact: true }).first()).toBeVisible()
  await expect(page.getByText('Tone 101', { exact: true })).toHaveCount(0)
  const rows = page.locator('tbody tr')
  await expect.poll(() => rows.count()).toBeGreaterThan(0)
  await expect(page.getByRole('group', { name: 'Filters on' }).getByRole('button', { name: /BPM 120–125/ })).toBeVisible()
})
