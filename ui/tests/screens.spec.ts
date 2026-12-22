import { expect, test } from '@playwright/test'
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

// Generated 3-second tones, named "Artist - Title.wav", in a temporary folder. No real music.
function tones(names: string[]) {
  const dir = mkdtempSync(join(tmpdir(), 'amp-screens-'))
  names.forEach((name, i) => {
    const rate = 8000, n = rate * 3, data = Buffer.alloc(n * 2)
    for (let k = 0; k < n; k++) data.writeInt16LE(Math.round(6000 * Math.sin((2 * Math.PI * (220 + i * 60) * k) / rate)), k * 2)
    const head = Buffer.alloc(44)
    head.write('RIFF', 0); head.writeUInt32LE(36 + data.length, 4); head.write('WAVE', 8); head.write('fmt ', 12)
    head.writeUInt32LE(16, 16); head.writeUInt16LE(1, 20); head.writeUInt16LE(1, 22); head.writeUInt32LE(rate, 24)
    head.writeUInt32LE(rate * 2, 28); head.writeUInt16LE(2, 32); head.writeUInt16LE(16, 34); head.write('data', 36); head.writeUInt32LE(data.length, 40)
    writeFileSync(join(dir, `${name}.wav`), Buffer.concat([head, data]))
  })
  return dir
}

test('add a folder, play a song, make a playlist and play it, change settings', async ({ page }) => {
  const dir = tones(['Test Artist - First Tone', 'Test Artist - Second Tone'])
  await page.goto('http://127.0.0.1:18790/#/settings')
  // Silent output so the test needs no sound card.
  await page.getByLabel('Output').selectOption('null')
  await page.goto('http://127.0.0.1:18790/#/music')

  // Works whether or not the library is empty: the ☰ next to search always has "Add music folder".
  await page.getByRole('button', { name: 'Add music and import' }).click()
  await page.getByRole('menuitem', { name: 'Add music folder' }).click()
  await page.getByLabel('Folder on this computer or server').fill(dir)
  await page.getByRole('button', { name: 'Add and scan' }).click()
  await expect(page.getByText('Test Artist - First Tone').first()).toBeVisible()

  // Play now queues the visible list, so the player bar shows the song and Next works.
  await page.getByRole('button', { name: /Options for Test Artist - First Tone/ }).first().click()
  await page.getByRole('menuitem', { name: 'Play now' }).click()
  await expect(page.getByTestId('now-title')).toHaveText(/First Tone/)
  await page.getByRole('button', { name: 'Next' }).click()
  await expect(page.getByTestId('now-title')).toHaveText(/Second Tone/)
  await page.getByRole('button', { name: 'Pause' }).click()
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeVisible()

  // Add to a new playlist from the song menu.
  await page.getByRole('button', { name: /Options for Test Artist - Second Tone/ }).first().click()
  await page.getByRole('menuitem', { name: 'Add to playlist…' }).click()
  await page.getByPlaceholder('New playlist name').fill('Screen test')
  await page.getByRole('button', { name: 'Create and add' }).click()
  await expect(page.getByText('Added to Screen test')).toBeVisible()

  await page.getByRole('link', { name: 'Playlists' }).click()
  await page.getByRole('complementary', { name: 'Playlists' }).getByRole('button', { name: 'Screen test' }).click()
  await expect(page.getByRole('heading', { name: 'Screen test' })).toBeVisible()
  await expect(page.getByText('1 song', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Play', exact: true }).first().click()
  await expect(page.getByTestId('now-title')).toHaveText(/Second Tone/)

  // Settings: the folder is listed and the theme choice is saved.
  await page.getByRole('link', { name: 'Settings' }).click()
  await expect(page.getByText(dir)).toBeVisible()
  await page.getByRole('radio', { name: /Modern black/ }).click()
  await expect(page.getByRole('radio', { name: /Modern black/ })).toHaveAttribute('aria-checked', 'true')
  await page.reload()
  await expect(page.getByRole('radio', { name: /Modern black/ })).toHaveAttribute('aria-checked', 'true')
})

test('podcasts explains a bad feed address without breaking', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/podcasts')
  await expect(page.getByText('No podcasts yet.')).toBeVisible()
  await page.getByRole('button', { name: '+ Subscribe' }).click()
  await page.getByLabel("The show's RSS feed address").fill('http://127.0.0.1/private-feed.xml')
  await page.getByRole('button', { name: 'Subscribe', exact: true }).click()
  await expect(page.locator('.amp-error')).toBeVisible()
})

test('add-on and DJ screens say when they arrive', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/cast')
  await expect(page.getByText(/add-on manager is built/)).toBeVisible()
  await page.getByRole('link', { name: 'DJ' }).click()
  await expect(page.getByText(/DJ engine/)).toBeVisible()
})
