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
  await page.goto('http://127.0.0.1:18790/#/library/songs')

  await page.getByRole('button', { name: 'Search songs and artists' }).click()
  await expect(page.getByRole('searchbox', { name: 'Search songs and artists' })).toBeFocused()
  const builder = page.getByRole('navigation', { name: 'Library sections' }).getByRole('link', { name: 'Playlist Builder' })
  await expect(builder).toBeVisible()
  // Works whether or not the library is empty: the ☰ next to search always has "Add music folder".
  await page.getByRole('button', { name: 'Add music and import' }).click()
  await page.getByRole('menuitem', { name: 'Add music folder' }).click()
  await page.getByLabel('Folder on this computer or server').fill(dir)
  await page.getByRole('dialog').getByRole('button', { name: 'Save', exact: true }).click()
  await expect(page.getByText('Test Artist - First Tone').first()).toBeVisible()

  // Play now queues the visible list, so the player bar shows the song and Next works.
  await page.getByRole('button', { name: /Options for Test Artist - First Tone/ }).first().click()
  await page.getByRole('menuitem', { name: 'Play now' }).click()
  await expect(page.getByTestId('now-title')).toHaveText(/First Tone/)
  await page.getByRole('button', { name: 'Next' }).click()
  await expect(page.getByTestId('now-title')).toHaveText(/Second Tone/)
  await page.getByRole('button', { name: 'Pause' }).click()
  await expect(page.getByRole('button', { name: 'Play', exact: true })).toBeVisible()

  // Music: the big player on top, the whole Library underneath (same tabs), plus Up next.
  await page.getByRole('link', { name: 'Player', exact: true }).click()
  await expect(page.getByTestId('now-title')).toHaveText(/Second Tone/)
  const music = page.getByRole('region', { name: 'Your music' })
  await expect(page.getByText('Playing on:', { exact: false }).first()).toBeVisible()
  await expect(music.getByRole('navigation', { name: 'Library sections' }).getByRole('link').last()).toHaveText('Up next')
  await expect(music.getByRole('navigation', { name: 'Library sections' }).getByRole('link', { name: 'Analysis' })).toBeVisible()
  await music.getByRole('button', { name: /Options for Test Artist - First Tone/ }).first().click()
  await page.getByRole('menuitem', { name: 'Play now' }).click()
  await expect(page.getByTestId('now-title')).toHaveText(/First Tone/)
  await music.getByRole('link', { name: 'Up next' }).click()
  await expect(music.getByText('Test Artist - Second Tone').first()).toBeVisible()
  await page.getByRole('region', { name: 'Now playing' }).getByRole('button', { name: 'Pause' }).click()
  await page.getByRole('navigation', { name: 'AMP Verse' }).getByRole('link', { name: /^Library/ }).click()

  await page.locator('[data-screen=library]').getByRole('navigation', { name: 'Library sections' }).getByRole('link', { name: 'Songs', exact: true }).click()
  // Add to a new playlist from the song menu.
  await page.getByRole('button', { name: /Options for Test Artist - Second Tone/ }).first().click()
  await page.getByRole('menuitem', { name: 'Add to playlist…' }).click()
  await page.getByPlaceholder('New playlist name').fill('Screen test')
  await page.getByRole('button', { name: 'Create and add' }).click()
  await expect(page.getByText('Added to Screen test')).toBeVisible()

  await builder.click()
  await page.getByRole('link', { name: 'Crates', exact: true }).click()
  await expect(page).toHaveURL(/#\/library\/crates$/)
  await page.getByRole('link', { name: 'Playlists', exact: true }).click()
  for (const choice of ['Playlist', 'Station', 'Crate']) {
    await page.getByRole('button', { name: '+ New', exact: true }).click()
    await page.getByRole('button', { name: choice, exact: true }).click()
    await expect(page.getByRole('heading', { name: 'New ' + choice.toLowerCase(), exact: true })).toBeVisible()
    if (choice === 'Station') {
      const type = page.getByRole('combobox', { name: 'Station type' })
      await expect(type.locator('option')).toHaveText(['Genius', 'Discovery', 'Similar'])
      await page.getByRole('combobox', { name: 'Add a rule' }).selectOption('Energy')
      await expect(page.getByLabel('Energy from')).toHaveValue('1')
      await expect(page.getByLabel('Energy to')).toHaveValue('10')
    }
    await page.keyboard.press('Escape')
  }
  await page.getByRole('complementary', { name: 'Browse lists' }).getByRole('button', { name: 'Edit Screen test' }).click()
  const detail = page.getByRole('region', { name: 'Screen test' })
  await detail.getByRole('button', { name: 'More options for Screen test' }).click()
  await expect(page.getByRole('menuitem', { name: 'Make station' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByText('Edits save automatically.', { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Save', exact: true })).toHaveCount(0)
  await expect(page.getByText('1 song', { exact: true })).toBeVisible()
  await detail.getByRole('button', { name: 'Play Screen test', exact: true }).click()
  await expect(page.getByTestId('now-title')).toHaveText(/Second Tone/)

  // Library → Folders lists the folder; Settings saves the theme.
  await page.getByRole('navigation', { name: 'AMP Verse' }).getByRole('link', { name: /^Library/ }).click()
  const tabs = page.locator('[data-screen=library]').getByRole('navigation', { name: 'Library sections' })
  await tabs.getByRole('link', { name: 'Folders' }).click()
  await expect(page.getByText(dir, { exact: true })).toBeVisible()
  await tabs.getByRole('link', { name: 'Genius' }).click()
  await expect(page.getByRole('heading', { name: 'Identify songs online' })).toBeVisible()
  await page.getByRole('button', { name: 'All sections' }).click()
  await page.getByRole('link', { name: 'Manager', exact: true }).click()
  await page.getByRole('tab', { name: 'Settings' }).click()
  await page.getByRole('radio', { name: /Modern black/ }).click()
  await expect(page.getByRole('radio', { name: /Modern black/ })).toHaveAttribute('aria-checked', 'true')
  await page.reload()
  await expect(page.getByRole('radio', { name: /Modern black/ })).toHaveAttribute('aria-checked', 'true')
})

test('podcasts: its own screen over the shared player, and a bad feed address is explained', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/podcasts')
  // Empty cache, live check and local fallback each have a two-second deadline.
  await expect(page.getByText('No shows yet.')).toBeVisible({ timeout: 8000 })
  // The shared player bar sits under the podcast window.
  await expect(page.getByRole('region', { name: 'Player' })).toBeVisible()
  // With no shows, Discover opens beside the empty list.
  await expect(page.getByRole('region', { name: 'Discover' }).getByText(/Suggested for you/)).toBeVisible()
  // Skip ads is off by default.
  await page.getByRole('button', { name: 'Podcast options' }).click()
  await page.getByRole('menuitem', { name: 'Settings…' }).click()
  await expect(page.getByRole('checkbox', { name: 'Skip ads' })).not.toBeChecked()
  await page.getByRole('button', { name: 'Done' }).click()
  await expect(page.getByRole('searchbox', { name: 'Search podcasts' }).first()).toBeVisible()
  await page.getByRole('button', { name: 'Podcast options' }).click()
  await page.getByRole('menuitem', { name: 'Add by RSS link…' }).click()
  await page.getByLabel("The show's RSS feed address").fill('http://127.0.0.1/private-feed.xml')
  await page.getByRole('button', { name: 'Subscribe', exact: true }).click()
  await expect(page.locator('.amp-error')).toBeVisible()
})

test('the menu shows only what this install has', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/')
  const nav = page.getByRole('navigation', { name: 'AMP Verse' })
  await expect(nav.getByRole('link', { name: 'Music' })).toBeVisible()
  // Its badge (songs waiting for analysis) is part of the link's name.
  await expect(nav.getByRole('link', { name: /^Library/ })).toBeVisible()
  // The menu matches core.modules: each edition module and add-on is listed only if this build has it.
  const modules: { id: string, state: string, edition: string }[] = await page.evaluate(() => new Promise((resolve, reject) => {
    const s = new WebSocket('/api')
    s.onopen = () => s.send(JSON.stringify({ kind: 'request', id: 1, engine: 'core', method: 'modules', params: null }))
    s.onmessage = e => { const m = JSON.parse(e.data); if (m.id === 1) { s.close(); m.ok ? resolve(m.ok) : reject(new Error(JSON.stringify(m))) } }
  }))
  const server = modules[0]?.edition === 'server'
  const has = new Set(modules.filter(m => m.state !== 'failed' && m.state !== 'removed').map(m => m.id))
  // A fresh server keeps Lab available for processing with its editor hidden.
  if (server) has.delete('lab')
  for (const [id, name] of [['dj', 'DJ'], ['cast', 'Cast'], ['remote', 'Remote'], ['podcasts', 'Podcasts'], ['lab', 'Lab'], ['downloader', server ? 'Providers & hitlist' : 'Downloader']]) {
    await expect(nav.getByRole('link', { name, exact: true })).toHaveCount(has.has(id) ? 1 : 0)
  }
  await nav.getByRole('link', { name: 'Manager', exact: true }).click()
  await expect(page.getByRole('tablist', { name: 'Manager' })).toBeVisible()
})

test('Add a music folder has a Browse button that explains itself until the engine can list folders', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/library/folders')
  await page.getByRole('button', { name: /Add a folder|Add folder|Add music folder/ }).first().click()
  await page.getByRole('button', { name: 'Browse…' }).click()
  // library.browse (#49) lists folders on the machine AMP Verse runs on; until then the dialog says to type the path.
  await expect(page.getByRole('status').filter({ hasText: /Type the path for now|Places/ }).or(page.getByRole('list', { name: 'Folders' }))).toBeVisible()
})

