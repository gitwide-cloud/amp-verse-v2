/// <reference types="node" />
import { test, expect } from '@playwright/test'
import { mkdtemp, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'

test('library scans a temporary tone and finds it by title', async ({ page }) => {
  const path = await mkdtemp(join(tmpdir(), 'amp-tone-'))
  const wav = Buffer.alloc(1644)
  wav.write('RIFF')
  wav.writeUInt32LE(1636, 4)
  wav.write('WAVEfmt ', 8)
  wav.writeUInt32LE(16, 16)
  wav.writeUInt16LE(1, 20)
  wav.writeUInt16LE(1, 22)
  wav.writeUInt32LE(8000, 24)
  wav.writeUInt32LE(16000, 28)
  wav.writeUInt16LE(2, 32)
  wav.writeUInt16LE(16, 34)
  wav.write('data', 36)
  wav.writeUInt32LE(1600, 40)
  for (let i = 0; i < 800; i++) wav.writeInt16LE(10000 * Math.sin(i * 440 * Math.PI / 4000), 44 + 2*i)
  await writeFile(join(path, 'Fixture Tone.wav'), wav)
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('library')
  async function send(method: string, params: object) {
    await page.getByRole('combobox', { name: 'Method' }).selectOption(method)
    await page.getByLabel('JSON params').fill(JSON.stringify(params))
    await page.getByRole('button', { name: 'Send' }).click()
  }
  const reply = page.getByTestId('reply')
  await send('add_folder', {path})
  await expect(reply).toHaveText('null')
  await send('rescan', {folder:path})
  await expect(reply).toContainText('"songs":1')
  await send('songs', {query:'Fixture Tone', offset:0, limit:5})
  await expect(reply).toContainText('"title":"Fixture Tone"')
  await send('remove_folder', {path})
  await expect(reply).toHaveText('null')
})
