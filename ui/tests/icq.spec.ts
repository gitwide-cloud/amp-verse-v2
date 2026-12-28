import { test, expect, type Page } from '@playwright/test'

async function fixture(page: Page, child = false) {
  const calls: Record<string, unknown>[] = []
  const me = { id: 'a', name: 'Alex', admin: !child, child }
  const profiles = [{ id: 'b', name: 'Jade', child: false }, { id: 'c', name: 'Sam', child: true, mine: !child }]
  const messages = [{ id: 1, sender: 'b', name: 'Jade', body: 'Coffee tomorrow?', created: 1793400974, bytes: null, accepted: null }]
  let enabled = child
  let integrations = { immich: false, origin: '', google: false, allow_share: false }
  let albums: object[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(msg => {
      const r = JSON.parse(String(msg))
      if (r.kind !== 'request') return
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'core' && r.method === 'manifest') return reply([{ id: 'server' }, { id: 'remote' }])
      if (r.engine === 'core' && r.method === 'modules') return reply([
        { id: 'remote', name: 'Remote', title: 'Remote', state: 'running', edition: 'full', kind: 'built_in', menu: { group: 'main' } }
      ])
      if (r.engine === 'library' && r.method === 'songs_by_ids') return reply({ songs: [{id:'a', title:'Song'}] })
      if (r.engine === 'playlists' && r.method === 'copy') {
        calls.push({op:'copy', input:r.params})
        return reply({id:'new'})
      }
      if (r.engine !== 'server' || r.method !== 'icq') return reply([])
      calls.push(r.params)
      const { op, input } = r.params
      if (op === 'enable') enabled = input.enabled
      if (op === 'directory' || op === 'enable') return reply({ enabled, host: !child, me, profiles })
      if (op === 'm3u') return reply({m3u:'#EXTM3U\namp://song/a\n', total:1, count:1, revision:'1'})
      if (op === 'page') return reply({ lists: [{ id: 'host:mix', name: 'Night drive', kind: 'playlist' }], books: [] })
      if (op === 'contacts') return reply({ contacts: r.params.child
        ? [{ id: 7, sender: 'c', recipient: 'b', accepted: false, sender_approved: false }]
        : [{ id: 4, sender: 'a', recipient: 'b', accepted: true, sender_approved: true }] })
      if (op === 'history') return reply({ messages: input.board ? [] : messages.filter(m => m.id > input.after) })
      if (op === 'send') messages.push({ ...messages[0], id: 2, sender: 'a', name: 'Alex', body: input.text })
      if (op === 'integrations') {
        if ('google' in input) integrations = input
        return reply(integrations)
      }
      if (op === 'album_add') albums.push({ id: albums.length + 1, ...input, provider: input.url.includes('goo.gl') ? 'google' : 'immich', owner: 'a' })
      if (op === 'album_remove') albums = []
      if (op === 'albums') return reply({ albums })
      return reply({ ok: true })
    })
  })
  await page.goto('http://127.0.0.1:18790/#/icq')
  await expect(page.locator('#amp-boot')).toBeHidden()
  return calls
}

test('ICQ desktop cards, authorization, chat and album links', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const calls = await fixture(page)
  await page.getByRole('button', { name: 'Enable ICQ' }).click()
  await expect(page.getByText('Coffee tomorrow?')).toBeVisible()
  const region = (name: string) => page.getByRole('region', { name, exact: true })
  const toolbar = page.getByRole('navigation', { name: 'ICQ panels' })
  await expect(region('Boards')).toBeVisible()
  await expect(page.locator('.icq header svg').first().locator('path')).toHaveCount(2)
  await page.getByRole('button', { name: 'View profile for Jade' }).click()
  await page.getByRole('dialog').getByText('Night drive').click()
  await page.getByRole('button', { name: 'Copy playlist' }).click()
  await expect(page.getByText('Copied to Library')).toBeVisible()
  expect(calls.find(c => c.op === 'copy')).toMatchObject({ input: { id: 'host:mix', from_profile: 'b' } })
  expect(calls.find(c => c.op === 'page')).toMatchObject({ input: { owner: 'b' } })
  await page.keyboard.press('Escape')
  const width = (await region('Contacts').boundingBox())!.width
  await page.getByRole('button', { name: 'Resize Contacts and Chats' }).press('ArrowRight')
  await expect.poll(async () => (await region('Contacts').boundingBox())!.width).toBeGreaterThan(width)
  await page.getByRole('button', { name: 'Approve contact' }).click()
  await expect.poll(() => calls.find(c => c.op === 'approve')).toMatchObject({ peer: 'b', child: 'c', input: { id: 7 } })
  await page.getByRole('textbox', { name: 'Private message' }).fill('See you at ten.')
  await page.getByRole('button', { name: 'Send message' }).click()
  await expect(page.getByText('See you at ten.')).toBeVisible()
  await toolbar.getByText('Server Admin').click()
  await page.getByRole('checkbox', { name: 'Immich' }).check()
  await page.getByLabel('Immich server').fill('https://photos.example.org')
  await page.getByRole('checkbox', { name: 'Google Photos' }).check()
  await page.getByText('Save integrations').click()
  await expect(page.getByText('Integrations saved.')).toBeVisible()
  await toolbar.getByText('PhotoBooks').click()
  for (const [title, url] of [['Sunset', 'https://photos.example.org/share/test'], ['Snow', 'https://photos.app.goo.gl/test']]) {
    await page.getByLabel('Album title').fill(title)
    await page.getByLabel('Share link').fill(url)
    await page.getByRole('button', { name: 'Share album' }).click()
    await expect(page.getByRole('link', { name: new RegExp(title) })).toHaveAttribute('href', url)
  }
})

test('ICQ phone keeps playback above five tabs and restricts child access', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  const calls = await fixture(page, true)
  const toolbar = page.getByRole('navigation', { name: 'ICQ panels' })
  await expect(toolbar.getByRole('button')).toHaveCount(5)
  await page.getByRole('button', { name: 'View profile for Jade' }).click()
  await page.getByRole('dialog').getByText('Night drive').click()
  await page.getByRole('button', { name: 'Copy playlist' }).click()
  await expect(page.getByText('Copied to Library')).toBeVisible()
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Chat with Jade' }).click()
  await expect(page.getByText('Coffee tomorrow?')).toBeVisible()
  const player = (await page.locator('[data-part=player-bar]').boundingBox())!
  const tabs = (await toolbar.boundingBox())!
  expect(player.y + player.height).toBeLessThanOrEqual(tabs.y + 1)
  expect(tabs.y + tabs.height).toBeLessThanOrEqual(845)
  await toolbar.getByText('Boards').click()
  await expect(page.getByText(/Boards are for adults/)).toBeVisible()
  await page.getByRole('button', { name: 'More', exact: true }).click()
  await expect(page.getByText('Settings', { exact: true }).last()).toBeVisible()
  await expect(page.getByText('Server Admin')).toHaveCount(0)
  await expect(page.getByText('PhotoBooks')).toHaveCount(0)
  expect(calls.some(c => (c.input as { board?: boolean }).board)).toBe(false)
})
