import { test, expect } from '@playwright/test'

// Partner servers and visibility (spec #57). Until the server engine has the partner methods,
// the screens show a calm "coming" state; with them, the same screens fill in.
test('Settings has a Partner servers section that explains itself before the server update', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/settings')
  const section = page.getByRole('region', { name: 'Partner servers' })
  await expect(section).toBeVisible()
  await expect(section.getByText(/Partner servers come with the next server update|No partners yet/)).toBeVisible()
})

test('Partner list, copy estimate and access requests render from the server engine', async ({ page }) => {
  const now = Date.now()
  const sync = { mode: 'playlists', playlists: ['pl1'], folders: [], every_days: 7, window: { start: '01:00', end: '06:00' }, max_mbps: null, disk_limit_gb: 500 }
  const fake: Record<string, unknown> = {
    'server.partners': [{ id: 'p1', name: 'Office', address: '10.0.0.5', mode: 'direct', online: true, last_seen: now, sync, sharing: 'on', stats: { songs_copied: 0, bytes_copied: 0, last_run: null, next_run: null } }],
    'server.partner_playlists': [{ id: 'pl1', name: 'Walk-ups' }],
    'server.access_requests': [{ request: 'r1', partner: 'p1', partner_name: 'Office', songs: [{ id: 's1', title: 'Fixture Song', artist: 'Tone' }], at: now }],
    'server.copy_estimate': { songs: 12, bytes: 9e7, free_bytes: 5e11, fits: true },
  }
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m)); const key = `${r.engine}.${r.method}`
      if (r.kind === 'request' && key in fake) ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: fake[key] }))
      else server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/settings')
  const card = page.locator('[data-partner="p1"]')
  await expect(card.getByRole('textbox', { name: 'Partner name' })).toHaveValue('Office')
  await expect(card.getByText('Online · direct')).toBeVisible()
  await expect(page.getByText('Office wants “Fixture Song” – Tone')).toBeVisible()
  await card.getByRole('button', { name: 'Settings' }).click()
  await expect(card.getByRole('checkbox', { name: 'Walk-ups' })).toBeChecked()
  await card.getByRole('button', { name: 'Copy now' }).click()
  await expect(page.getByRole('dialog', { name: 'Copy from Office?' }).getByText('12 songs · 90 MB')).toBeVisible()
})

test('A song can be set Public, Unlisted or Private from the Library detail panel', async ({ page }) => {
  // One fake song so the detail panel shows without touching the real library.
  const row = { id: 'fixture-1', title: 'Fixture Song', artist: 'Tone', bpm: null, key: null, energy: null, cues: 0, cues_yours: false, analysis: 'waiting', on: ['This PC'], art: null, match: null, path: '', size: 0 }
  let asked: unknown = null
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind === 'request' && r.engine === 'library' && r.method === 'songs') ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: { songs: [row], total: 1 } }))
      else if (r.kind === 'request' && r.engine === 'library' && r.method === 'set_visibility') { asked = r.params; ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: null })) }
      else server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/library/songs')
  const picker = page.getByRole('radiogroup', { name: 'Who can see Fixture Song' })
  await expect(picker.getByRole('radio')).toHaveCount(3)
  await picker.getByRole('radio', { name: /Public/ }).click()
  await expect(page.locator('[data-part="toast"]')).toHaveText('Now Public')
  expect(asked).toEqual({ ids: ['fixture-1'], visibility: 'public' })
  await expect(picker.getByRole('radio', { name: /Public/ })).toHaveAttribute('aria-checked', 'true')
})
