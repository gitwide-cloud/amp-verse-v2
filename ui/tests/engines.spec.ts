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

test('remote guest session starts and stops', async ({page}) => {
  await page.goto('http://127.0.0.1:18790/dev/engines')
  await page.getByRole('combobox', {name:'Engine'}).selectOption('remote')
  for (const [method, expected] of [['session_start','/qr.svg'],['guests','"pending"'],['session_stop','null']]) {
    await page.getByRole('combobox', {name:'Method'}).selectOption(method)
    await page.getByLabel('JSON params').fill('{}')
    await page.getByRole('button', {name:'Send'}).click()
    await expect(page.getByTestId('reply')).toContainText(expected)
  }
})
