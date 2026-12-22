import { test, expect, type Page } from '@playwright/test'
// Named z- so it runs last: it adds songs, and earlier tests expect a fresh, empty profile (CI runs one worker, in file order).
import { execFileSync } from 'node:child_process'
import { mkdtempSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

// Drives the DJ screen with generated tones on the silent "null" output. Never touches real music.
async function api(page: Page, engine: string, method: string, params: unknown = {}) {
  return page.evaluate(([engine, method, params]) => new Promise<any>((resolve, reject) => {
    const s = new WebSocket('/api')
    s.onopen = () => s.send(JSON.stringify({ kind: 'request', id: 1, engine, method, params }))
    s.onmessage = e => { const m = JSON.parse(e.data); if (m.kind === 'reply') { s.close(); 'error' in m ? reject(new Error(m.error.message)) : resolve(m.ok) } }
  }), [engine, method, params] as const)
}

test('DJ screen loads songs onto decks, plays, and moves the mixer', async ({ page }) => {
  const dir = mkdtempSync(join(tmpdir(), 'amp-dj-'))
  for (const [i, hz] of [[1, 220], [2, 330]]) {
    execFileSync('ffmpeg', ['-loglevel', 'error', '-f', 'lavfi', '-i', `sine=frequency=${hz}:duration=60`, '-metadata', `title=DJ Tone ${i}`, join(dir, `tone${i}.mp3`)])
  }
  await page.goto('http://127.0.0.1:18790/')
  const modules: { id: string }[] = await api(page, 'core', 'modules', null)
  test.skip(!modules.some(m => m.id === 'dj'), 'This build has no DJ')
  await api(page, 'library', 'add_folder', { path: dir })
  await expect.poll(() => api(page, 'library', 'scans')).toEqual([])
  await api(page, 'dj', 'set_output', { device_id: 'null' })

  await page.setViewportSize({ width: 1400, height: 1000 })
  await page.goto('http://127.0.0.1:18790/#/dj')
  const deckA = page.getByRole('region', { name: 'Deck A' })
  await expect(deckA.getByText('No song')).toBeVisible()

  await deckA.getByRole('button', { name: 'Load a song' }).click()
  const dialog = page.getByRole('dialog', { name: 'Load a song' })
  await dialog.getByLabel('Search songs to load').fill('tone1')
  // The list can show the file name before tags are read; the deck shows the tag title from library.song.
  await dialog.getByRole('button', { name: /onto deck A/ }).first().click()
  await expect(dialog).toBeHidden()
  await expect(deckA.getByText('DJ Tone 1')).toBeVisible()

  await deckA.getByRole('button', { name: 'Play deck A' }).first().click()
  await expect.poll(async () => (await api(page, 'dj', 'state')).a.playing).toBe(true)
  await expect(deckA.getByRole('button', { name: 'Pause deck A' })).toBeVisible()

  const cross = page.getByRole('slider', { name: 'Crossfader' })
  await cross.focus()
  for (let i = 0; i < 10; i++) await page.keyboard.press('ArrowRight')
  await expect.poll(async () => (await api(page, 'dj', 'state')).crossfader).toBeCloseTo(0.2, 2)
  await page.keyboard.press('0')
  await expect.poll(async () => (await api(page, 'dj', 'state')).crossfader).toBe(0)

  const volume = page.getByRole('slider', { name: 'Deck A volume' })
  await volume.focus()
  for (let i = 0; i < 5; i++) await page.keyboard.press('ArrowDown')
  await expect.poll(async () => (await api(page, 'dj', 'state')).a.fader).toBeCloseTo(0.9, 2)

  // Pro shows the full EQ as knobs; a knob changes the engine's EQ.
  await page.getByRole('button', { name: 'Pro', exact: true }).click()
  const low = page.getByRole('slider', { name: 'Low, deck A' })
  await low.focus()
  for (let i = 0; i < 4; i++) await page.keyboard.press('ArrowDown')
  await expect.poll(async () => (await api(page, 'dj', 'state')).a.eq[0]).toBeCloseTo(-2, 1)
  await page.keyboard.press('0')
  await page.getByRole('button', { name: 'Simple', exact: true }).click()

  await deckA.getByRole('button', { name: 'Pause deck A' }).first().click()
  await expect.poll(async () => (await api(page, 'dj', 'state')).a.playing).toBe(false)
})

test('DJ screen on a phone swipes between Deck A, Mixer and Deck B', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.goto('http://127.0.0.1:18790/#/dj')
  const modules: { id: string }[] = await api(page, 'core', 'modules', null)
  test.skip(!modules.some(m => m.id === 'dj'), 'This build has no DJ')
  await page.getByRole('tab', { name: 'Mix', exact: true }).click()
  await expect(page.getByRole('slider', { name: 'Crossfader' })).toBeInViewport()
})
