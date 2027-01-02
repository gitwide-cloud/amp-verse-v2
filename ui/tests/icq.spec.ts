import { test, expect, type Page } from '@playwright/test'

async function fixture(page: Page, child = false, history = 1, unavailable = false) {
  const calls: Record<string, unknown>[] = []
  const me = { id: 'a', name: 'Alex', admin: !child, child }
  const profiles = [{ id: 'b', name: 'Jade', child: false }, { id: 'c', name: 'Sam', child: true, mine: !child }]
  const messages = [{ id: 1, sender: 'b', name: 'Jade', body: 'Coffee tomorrow?', created: 1793400974, bytes: null, accepted: null }]
  const posts = [{ id: 1, name: 'Jade', body: 'Any requests?', created: 1793400974 }]
  for (let id=2; id<=history; id++) {
    messages.push({...messages[0],id})
    posts.push({...posts[0],id})
  }
  let enabled = child
  let integrations = { immich: false, origin: '', google: false, allow_share: false }
  let albums: object[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(msg => {
      const r = JSON.parse(String(msg))
      if (r.kind !== 'request') return
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'core' && r.method === 'manifest') return reply([{ id: 'server' }, { id: 'icq' }, { id: 'remote' }])
      if (r.engine === 'core' && r.method === 'modules') return reply([
        { id: 'remote', name: 'Remote', title: 'Remote', state: 'running', edition: 'full', kind: 'built_in', menu: { group: 'main' } }
      ])
      if (r.engine === 'library' && r.method === 'songs_by_ids') return reply({ songs: [{id:'a', title:'Song'}] })
      if (r.engine === 'playlists' && r.method === 'copy') {
        calls.push({op:'copy', input:r.params})
        return reply(unavailable ? {id:'new',available:0,missing:2} : {id:'new'})
      }
      if (r.engine !== 'server' || r.method !== 'icq') return reply([])
      calls.push(r.params)
      const { op, input } = r.params
      if (op === 'enable') enabled = input.enabled
      if (op === 'directory' || op === 'enable') return reply({ enabled, host: !child, me, profiles })
      if (op === 'm3u' && unavailable) return reply({m3u:'#EXTM3U\n', total:0, count:0, revision:'1'})
      if (op === 'm3u') return reply({m3u:'#EXTM3U\namp://song/a\n', total:1, count:1, revision:'1'})
      if (op === 'page') return reply({ lists: [{ id: 'host:mix', name: 'Night drive', kind: 'playlist' }], books: [] })
      if (op === 'contacts') return reply({ contacts: r.params.child
        ? [{ id: 7, sender: 'c', recipient: 'b', accepted: false, sender_approved: false }]
        : [{ id: 4, sender: 'a', recipient: 'b', accepted: true, sender_approved: true }] })
      if (op === 'forum') {
        const topics = [{ id: 1, name: 'Music', members: null }]
        if (input.action === 'index') return reply({ topics, more: false, threads: [{
          id: 1, topic: 1, title: 'Party playlist', author: 'Jade', last: 'Jade', posts: posts.length, created: 1793400974
        }] })
        if (input.action === 'manage') return reply({ topics })
        if (input.action === 'posts') return reply({ posts: posts.filter(p => p.id > input.after), more: false })
        if (input.action === 'reply') posts.push({ id: posts.length + 1, name: me.name, body: input.text, created: 1793400999 })
      }
      if (op === 'history') return reply({ messages: input.board ? [] : messages.filter(m => m.id > input.after) })
      if (op === 'send') messages.push({ ...messages[0], id: messages.length + 1, sender: 'a', name: 'Alex', body: input.text })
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

test('ICQ desktop cards, authorization and chat', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const calls = await fixture(page)
  await page.getByRole('button', { name: 'Enable ICQ' }).click()
  await expect(page.getByText('Coffee tomorrow?')).toBeVisible()
  const region = (name: string) => page.getByRole('region', { name, exact: true })
  const toolbar = page.getByRole('navigation', { name: 'ICQ panels' })
  const board = region('Boards')
  const thread = board.getByRole('button', { name: /Party playlist/ })
  const topic = board.getByRole('button', { name: 'Music', exact: true })
  await page.mouse.move(0, 0)
  await expect(thread).toHaveCSS('background-image', /linear-gradient/)
  await expect(thread).toHaveCSS('border-top-style', 'solid')
  await expect(thread).not.toHaveCSS('box-shadow', 'none')
  await expect(topic).toHaveCSS('background-color', 'rgba(0, 0, 0, 0)')
  await region('Boards').getByText('Manage topics').click()
  const manager = page.getByRole('dialog')
  await manager.getByText('Edit', { exact:true }).click()
  await manager.getByText('Selected profiles only').click()
  await manager.getByLabel('Jade').check()
  await manager.getByText('Save changes').click()
  await expect.poll(() => calls.some(c => c.op === 'forum' && (c.input as {action:string}).action === 'save_topic')).toBe(true)
  await page.keyboard.press('Escape')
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
})

test('ICQ desktop album links', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  await fixture(page)
  await page.getByRole('button', { name: 'Enable ICQ' }).click()
  const toolbar = page.getByRole('navigation', { name: 'ICQ panels' })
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

test('ICQ keeps Copy available when a shared list has no playable songs', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 })
  const calls = await fixture(page, false, 1, true)
  await page.getByRole('button', { name: 'Enable ICQ' }).click()
  await page.getByRole('button', { name: 'View profile for Jade' }).click()
  const dialog = page.getByRole('dialog')
  await dialog.getByText('Night drive').click()
  await expect(dialog.getByRole('button', { name: 'Play list' })).toHaveCount(0)
  await dialog.getByRole('button', { name: 'Copy playlist' }).click()
  await expect(dialog.getByText('Copied to Library · 0 available · 2 missing')).toBeVisible()
  expect(calls.find(c => c.op === 'copy')).toMatchObject({ input: { id: 'host:mix', from_profile: 'b' } })
})

test('ICQ phone allows children to reply in public topics without admin controls', async ({ page }) => {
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
  await page.getByRole('button', { name:'Show player', exact:true }).click()
  const player = (await page.locator('[data-part=player-bar]').boundingBox())!
  const tabs = (await toolbar.boundingBox())!
  expect(player.y + player.height).toBeLessThanOrEqual(tabs.y + 1)
  expect(tabs.y + tabs.height).toBeLessThanOrEqual(845)
  const handle = page.getByRole('button', { name:'Hide player', exact:true })
  const dock = (await handle.boundingBox())!
  expect(Math.abs(dock.y + dock.height - player.y)).toBeLessThan(2)
  await page.mouse.move(dock.x + 22, dock.y + 22)
  await page.mouse.down()
  await page.mouse.move(95, 220, { steps: 5 })
  await page.mouse.up()
  await expect(handle).toBeVisible()
  expect((await handle.boundingBox())!.x).toBeCloseTo(73, 0)
  await handle.click()
  await toolbar.getByText('Boards').click()
  await page.getByText('Party playlist').click()
  await expect(page.getByText('Any requests?')).toBeVisible()
  await expect(page.getByText('Pin thread')).toHaveCount(0)
  await page.getByLabel('Reply').fill('Play some jazz')
  await page.getByRole('button', { name:'Post', exact:true }).click()
  await expect(page.getByText('Play some jazz')).toBeVisible()
  await page.getByRole('button', { name: 'More', exact: true }).click()
  await expect(page.getByText('Settings', { exact: true }).last()).toBeVisible()
  await expect(page.getByText('Server Admin')).toHaveCount(0)
  await expect(page.getByText('PhotoBooks')).toHaveCount(0)
  expect(calls.some(c => (c.input as { board?: boolean }).board)).toBe(false)
})

test('ICQ editors and send controls stay above the Android keyboard', async ({page}) => {
  const width = 575
  await page.setViewportSize({ width, height:1280 })
  await fixture(page, true, 30)
  const tabs = page.getByRole('navigation',{name:'ICQ panels'})
  await tabs.getByText('Chats').click()
  for (const name of ['Private message','Reply']) {
    if (name === 'Reply') {
      await tabs.getByText('Boards').click()
      await page.getByText('Party playlist').click()
    }
    const field = page.getByLabel(name, {exact:true})
    const send = page.getByRole('button', {name:name === 'Reply' ? 'Post' : 'Send message', exact:true})
    const before = (await field.boundingBox())!
    expect(before.y + before.height).toBeLessThanOrEqual((await tabs.boundingBox())!.y)
    await field.click()
    await field.fill('Testing the keyboard')
    // Native keyboard overlay, no viewport event.
    await page.evaluate(() => document.documentElement.style.setProperty('--amp-host-keyboard','557px'))
    await expect(tabs).toBeHidden()
    for (const el of [field, send]) {
      const box = (await el.boundingBox())!
      expect(box.y).toBeGreaterThanOrEqual(0)
      expect(box.y + box.height).toBeLessThanOrEqual(723)
    }
    await page.evaluate(() => document.documentElement.style.removeProperty('--amp-host-keyboard'))
    await expect(tabs).toBeVisible()
    await page.evaluate(() => {
      Object.defineProperty(window.visualViewport, 'height', { configurable:true, value:720 })
      window.visualViewport!.dispatchEvent(new Event('resize'))
    })
    await expect(tabs).toBeHidden()
    for (const el of [field, send]) {
      const box = (await el.boundingBox())!
      expect(box.y).toBeGreaterThanOrEqual(0)
      expect(box.y + box.height).toBeLessThanOrEqual(720)
    }
    await send.click()
    await expect(field).toHaveValue('')
    await page.evaluate(() => {
      Reflect.deleteProperty(window.visualViewport!, 'height')
      window.visualViewport!.dispatchEvent(new Event('resize'))
    })
    await expect(tabs).toBeVisible()
    // WebViews can also resize the layout viewport along with the keyboard.
    await field.focus()
    await page.setViewportSize({ width, height:720 })
    await expect(tabs).toBeHidden()
    const box = (await field.boundingBox())!
    expect(box.y + box.height).toBeLessThanOrEqual(720)
    await page.setViewportSize({ width, height:1280 })
    await field.blur()
    await expect(tabs).toBeVisible()
  }
})
