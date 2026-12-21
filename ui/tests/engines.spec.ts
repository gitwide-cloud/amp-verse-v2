import { test, expect } from '@playwright/test'

test('echo, clock and method console', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await expect(page.getByRole('cell', { name: 'demo' })).toBeVisible()
  await page.getByRole('button', { name: 'Echo' }).click()
  const reply = page.getByTestId('reply')
  await expect(reply).toHaveText('{"hello":"v2"}')
  const clock = page.getByTestId('clock')
  await expect(clock).toHaveText(/^\d+$/, { timeout: 2000 })
  await expect(clock).not.toHaveText(await clock.innerText(), { timeout: 2000 })
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('core')
  await page.getByRole('combobox', { name: 'Method' }).selectOption('ping')
  await page.getByRole('button', { name: 'Send' }).click()
  await expect(reply).toHaveText('"pong"')
})

for (const engine of ['playlists', 'podcasts']) {
  test(`${engine} start empty on a fresh profile`, async ({ page }) => {
    await page.goto('http://127.0.0.1:18790/dev/engines')
    await page.getByRole('combobox', { name: 'Engine' }).selectOption(engine)
    await page.getByRole('combobox', { name: 'Method' }).selectOption('list')
    for (const params of [{}, { query: 'levles' }]) {
      await page.getByLabel('JSON params').fill(JSON.stringify(params))
      await page.getByRole('button', { name: 'Send' }).click()
      await expect(page.getByTestId('reply')).toHaveText('[]')
    }
  })
}

test('UI engine chooses TV and remembers screen state per client', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('ui')
  const reply = page.getByTestId('reply')
  async function send(method: string, params: object, expected: object | string | null) {
    await page.getByRole('combobox', { name: 'Method' }).selectOption(method)
    await page.getByLabel('JSON params').fill(JSON.stringify(params))
    await page.getByRole('button', { name: 'Send' }).click()
    await expect(reply).toHaveText(JSON.stringify(expected))
  }
  await send('layout', {client:{id:'tv',width:1280,height:720,input:'remote'}}, 'tv')
  await send('set_screen_state', {client:'tv',key:'tab',value:'podcasts'}, null)
  await send('screen_state', {client:'tv'}, {tab:'podcasts'})
  await send('screen_state', {client:'phone'}, {})
})

test('Genius manages both private analysis engines', async ({page}) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  for (const [engine,method] of [['genius','queue'],['quick','scan'],['deep','analyze']]) {
    await page.getByRole('combobox', {name:'Engine'}).selectOption(engine)
    await page.getByRole('combobox', {name:'Method'}).selectOption(method)
    await page.getByLabel('JSON params').fill('{}')
    await page.getByRole('button', {name:'Send'}).click()
    await expect(page.getByTestId('reply')).toHaveText(engine === 'genius' ? '[]' : /denied|allowed|permission/i)
  }
})

test('Stems waits for explicit requests', async ({page}) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', {name:'Engine'}).selectOption('stems')
  await page.getByRole('combobox', {name:'Method'}).selectOption('status')
  await page.getByLabel('JSON params').fill('{}')
  await page.getByRole('button', {name:'Send'}).click()
  await expect(page.getByTestId('reply')).toHaveText(/"running":false/)
})

test('DJ decks and automatic DJ expose separate state', async ({page}) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  for (const [engine, method, field] of [['dj','state','crossfader'],['dj.ai','plan','next']]) {
    await page.getByRole('combobox', {name:'Engine'}).selectOption(engine)
    await page.getByRole('combobox', {name:'Method'}).selectOption(method)
    await page.getByLabel('JSON params').fill('{}')
    await page.getByRole('button', {name:'Send'}).click()
    await expect(page.getByTestId('reply')).toContainText('"' + field + '"')
  }
})

test('Server starts without paired devices', async ({page}) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', {name:'Engine'}).selectOption('server')
  await page.getByRole('combobox', {name:'Method'}).selectOption('devices')
  await page.getByLabel('JSON params').fill('{}')
  await page.getByRole('button', {name:'Send'}).click()
  await expect(page.getByTestId('reply')).toHaveText('[]')
})

for (const [engine, method, text] of [
  ['cast', 'outputs', '"obs"'],
  ['discord', 'status', '"paired":false'],
  ['lab', 'recordings', '[]'],
  ['downloader', 'providers', '[]'],
]) {
  test(engine + ' is available through Core', async ({ page }) => {
    await page.goto('http://127.0.0.1:18790/dev/engines')
    await page.getByRole('combobox', { name: 'Engine' }).selectOption(engine)
    await page.getByRole('combobox', { name: 'Method' }).selectOption(method)
    await page.getByLabel('JSON params').fill('{}')
    await page.getByRole('button', { name: 'Send' }).click()
    await expect(page.getByTestId('reply')).toContainText(text)
  })
}

test('guest polling follows the live policy and stops with the session', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', {name:'Engine'}).selectOption('remote')
  const reply = page.getByTestId('reply')
  async function send(method: string, params = {}) {
    await page.getByRole('combobox', {name:'Method'}).selectOption(method)
    await page.getByLabel('JSON params').fill(JSON.stringify(params))
    await page.getByRole('button', {name:'Send'}).click()
  }
  await send('session_start')
  await expect(reply).toContainText('/qr.svg')
  const {url, qr} = JSON.parse(await reply.innerText())
  expect(new URL(url).hostname).toBe('127.0.0.1')
  const poll = () => fetch(url, {signal: AbortSignal.timeout(3000), redirect: 'error'})
  const search = (guest = 'fixture-browser-01') => fetch(url + '/command', {
    method: 'POST', headers: {'Content-Type': 'application/json'},
    body: JSON.stringify({guest, command:'search', item:'levles'}),
    signal: AbortSignal.timeout(5000), redirect: 'error'
  })
  try {
    const first = await poll()
    expect(first.headers.get('cache-control')).toBe('no-store')
    expect(await first.json()).toMatchObject({request:true, skip:false})
    expect(qr === url + '/qr.svg').toBe(true)
    expect((await fetch(qr, {redirect:'error'})).headers.get('content-type')).toContain('image/svg+xml')
    const results = await search()
    expect(results.status).toBe(200)
    expect(results.headers.get('cache-control')).toBe('no-store')
    expect((await results.json()).songs).toEqual([])
    await send('session_set', {switches:{request:false}})
    await expect(reply).toHaveText('null')
    expect((await (await poll()).json()).request).toBe(false)
    const denied = await search()
    expect(denied.status).toBe(403)
    expect(denied.headers.get('cache-control')).toBe('no-store')
    await send('guests')
    await expect(reply).toContainText('"pending"')
    const {guests} = JSON.parse(await reply.innerText())
    expect(guests).toHaveLength(1)
    expect(guests[0]).not.toBe('fixture-browser-01')
    await send('block', {guest:guests[0]})
    await expect(reply).toHaveText('null')
    await send('guests')
    await expect(reply).toContainText('"blocked"')
    expect(JSON.parse(await reply.innerText()).blocked).toEqual(guests)
    await send('session_set', {switches:{request:true}})
    await expect(reply).toHaveText('null')
    expect((await (await poll()).json()).request).toBe(true)
    expect((await search()).status).toBe(403)
    expect((await search('fixture-browser-02')).status).toBe(200)
  } finally {
    await send('session_stop')
    await expect(reply).toHaveText('null')
  }
  await expect.poll(async () => {
    try { return (await poll()).status }
    catch (error) {
      if (error instanceof TypeError && (error.cause as NodeJS.ErrnoException)?.code === 'ECONNREFUSED') return 403
      throw error
    }
  }).toBe(403)
})

test('Lab can find and reopen a saved project through Core', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', { name: 'Engine' }).selectOption('lab')
  const reply = page.getByTestId('reply')
  async function send(method: string, params = {}) {
    await page.getByRole('combobox', { name: 'Method' }).selectOption(method)
    await page.getByLabel('JSON params').fill(JSON.stringify(params))
    await page.getByRole('button', { name: 'Send' }).click()
  }
  await send('project_create')
  await expect(reply).toContainText('"clips"')
  const created = JSON.parse(await reply.innerText())
  await send('projects')
  await expect(reply).toHaveText(/^\[/)
  expect(JSON.parse(await reply.innerText())).toContain(created.project)
  await send('project_get', { project: created.project })
  await expect(reply).toContainText('"clips"')
  expect(JSON.parse(await reply.innerText())).toEqual(created)
  await send('record_start')
  await expect(reply).toContainText('"recording"')
  const samples = [12000, -6000, 8000, -4000]
  await send('push_pcm', { samples })
  await expect(reply).toHaveText('null')
  await send('record_stop')
  await expect(reply).toContainText('"recording"')
  const source = JSON.parse(await reply.innerText())
  const clip = { ...source, track: 0, start: 0, offset: 0, frames: 2, gain: 1, fade_in: 0, fade_out: 0 }
  await send('project_save', { project: created.project, clips: [clip] })
  await expect(reply).toContainText('"fade_out"')
  await send('project_render', { project: created.project, fx: { eq_db: [-6.0206, -6.0206, -6.0206] } })
  await expect(reply).toContainText('"recording"')
  await expect(reply).not.toContainText('"clips"')
  const mix = JSON.parse(await reply.innerText())
  expect(mix.recording).not.toBe(source.recording)
  await send('read_audio', mix)
  await expect(reply).toContainText('"samples"')
  expect(JSON.parse(await reply.innerText()).samples).toEqual(samples.map(x => x / 2))

  await send('project_render', {
    project: created.project,
    robot: { hz: 2000, mix: 1 },
    lofi: { bits: 8, hold_frames: 1 },
    echo: { delay_ms: 1, decay: 0.5, repeats: 1 },
  })
  await expect(reply).toContainText('"recording"')
  await send('read_audio', JSON.parse(await reply.innerText()))
  await expect(reply).toContainText('"samples"')
  const dry = [12032, -5888, 7680, -3840]
  // The delayed copy starts at frame 48, after two stereo frames and 46 silent ones.
  expect(JSON.parse(await reply.innerText()).samples).toEqual([
    ...dry, ...Array(46 * 2).fill(0), ...dry.map(x => x / 2),
  ])
  await send('export_wav', mix)
  await expect(reply).toContainText('"total_bytes"')
  const chunk = JSON.parse(await reply.innerText())
  const wav = Buffer.from(chunk.bytes)
  expect(wav.length).toBe(chunk.total_bytes)
  expect(wav.toString('ascii', 0, 4)).toBe('RIFF')
  expect(wav.toString('ascii', 8, 12)).toBe('WAVE')
  expect(wav.readInt16LE(wav.length - 2)).toBe(-2000)
  await send('project_render', { project: created.project, reverb: { decay_ms: 100, mix: 0.5 } })
  await expect(reply).toContainText('"recording"')
  await send('read_audio', JSON.parse(await reply.innerText()))
  await expect(reply).toContainText('"samples"')
  const room = JSON.parse(await reply.innerText())
  expect(room.total).toBe(4802)
  expect(room.samples.slice(0, 4)).toEqual(samples.map(x => x / 2))
  expect(room.samples.slice(4).some((x: number) => x !== 0)).toBe(true)
})
