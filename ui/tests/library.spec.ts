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
  // Exercise the unanalysed row deterministically, even with fast background workers.
  await send('scan_schedule', {})
  await expect(reply).toContainText('"analyze_new":true')
  const schedule = JSON.parse(await reply.innerText())
  await send('set_scan_schedule', {...schedule, analyze_new:false})
  await expect(reply).toContainText('"analyze_new":false')
  await send('add_folder', {path})
  await expect(reply).toContainText('"job":')
  await expect(async () => {
    await send('scans', {})
    await expect(reply).toHaveText('[]', {timeout: 500})
  }).toPass({timeout: 15000})
  await send('songs', {query:'Fixture Tone', offset:0, limit:5})
  await expect(reply).toContainText('"title":"Fixture Tone"')
  const pageResult = JSON.parse(await reply.innerText())
  expect(pageResult.did_you_mean).toBeNull()
  expect(pageResult.songs[0]).toMatchObject({
    artist:null, bpm:null, key:null, energy:null, cues:0, cues_yours:false,
    analysis:'waiting', art:null, match:'exact'
  })
  await send('set_scan_schedule', schedule)
  await expect(reply).toContainText('"analyze_new":true')
  const song = pageResult.songs[0].id
  await send('songs', {query:'fixtuer', offset:0, limit:5})
  await expect(reply).toContainText('"match":"fuzzy"')
  expect(JSON.parse(await reply.innerText()).did_you_mean).toBe('fixture')
  const engine = page.getByRole('combobox', { name: 'Engine' })
  await engine.selectOption('server')
  await send('remote_status', {})
  await expect(reply).toContainText('"host":true')
  const serverName = JSON.parse(await reply.innerText()).name
  expect(serverName).toBeTruthy()
  expect(pageResult.songs[0].on).toEqual([serverName])
  await engine.selectOption('player')
  await send('set_output', {device_id:'null'})
  await expect(reply).toHaveText('null')
  await engine.selectOption('playlists')
  await send('create', {name:'Test mix', folder:path})
  await expect(reply).toContainText('"id":')
  const {id} = JSON.parse(await reply.innerText())
  await send('add', {id, song_ids:[song]})
  await expect(page.getByRole('listitem').filter({hasText:'playlists.changed'})).toHaveCount(2)
  await send('get', {id})
  await expect(reply).toContainText('"name":"Test mix"')
  expect(JSON.parse(await reply.innerText()).song_ids).toEqual([song])
  await send('play', {id})
  await expect(reply).toHaveText(JSON.stringify({song_ids:[song]}))
  await engine.selectOption('core')
  await send('log.tail', {limit:25})
  await expect(reply).toContainText('"set_queue"')
  expect(JSON.parse(await reply.innerText())).toContainEqual(expect.objectContaining({
    engine:'player', method:'set_queue', origin:'engine', outcome:'ok'
  }))
  await engine.selectOption('library')
  await send('remove_folder', {path})
  await expect(reply).toHaveText('null')
})
