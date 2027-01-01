import { test, expect } from '@playwright/test'

for (const kind of ['playlist', 'smart', 'crate']) {
  test('phone saves offline and waits for buffering before opening Player for ' + kind, async ({ page }) => {
    await page.setViewportSize({ width: 390, height: 844 })
    const playlist = { id: 'edm', name: 'Edm', kind, smart: kind === 'smart', folder: '' }
    let saved = ''
    const song = 'server:' + 'a'.repeat(64) + ':s1'
    let finish: (() => void) | undefined
    await page.routeWebSocket(/\/api$/, ws => {
      const server = ws.connectToServer()
      ws.onMessage(m => {
        const r = JSON.parse(String(m))
        const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
        if (r.engine === 'core' && r.method === 'manifest') return reply([{ id: 'library', state: 'running', methods: [{ name: 'download_playlist' }] }])
        if (r.engine === 'library' && r.method === 'download_playlist') {
          saved = r.params.playlist_id
          return reply({})
        }
        if (r.engine === 'playlists') {
          if (r.method === 'list') return reply([playlist])
          if (r.method === 'get') return reply({ playlist, song_ids: [song], songs: [{ id: song, title: 'Song', artist: 'Test' }] })
          if (r.method === 'play' && r.params.id === 'edm') {
            finish = () => reply({ song_ids: ['s1'] })
            return
          }
        }
        server.send(m)
      })
      server.onMessage(m => ws.send(m))
    })
    await page.goto('http://127.0.0.1:18790/#/library/' + (kind === 'crate' ? 'crates' : 'playlists'))
    await page.getByRole('button', { name: 'More options for Edm' }).click()
    await expect(page.getByRole('menuitem', { name: /Save offline/ })).toBeVisible()
    if (kind !== 'playlist') await page.getByRole('menuitem', { name: kind === 'crate' ? 'Manage crate' : 'Manage station' }).click()
    await expect(page.getByRole('menuitem', { name: 'Sources…', exact: true })).toHaveCount(kind === 'playlist' ? 0 : 1)
    await expect(page.getByRole('menuitem', { name: 'Reset plays' })).toHaveCount(kind === 'crate' ? 1 : 0)
    await expect(page.getByRole('menuitem', { name: 'Edit rules…' })).toHaveCount(kind === 'smart' ? 1 : 0)
    if (kind !== 'playlist') {
      const menu = page.getByRole('menu')
      await expect(menu).toBeInViewport({ ratio: 1 })
      await page.keyboard.press('ArrowLeft')
      await expect(page.getByRole('menuitem', { name: kind === 'crate' ? 'Manage crate' : 'Manage station' })).toBeFocused()
    }
    await page.getByRole('menuitem', { name: /Save offline/ }).click()
    await expect.poll(() => saved).toBe('edm')
    await page.getByRole('button', { name: 'Play Edm', exact: true }).click()
    await expect(page.getByText('Loading playlist and buffering audio…')).toBeVisible()
    await expect.poll(() => !!finish).toBe(true)
    finish!()
    await expect(page).toHaveURL(/#\/music$/)
    await expect(page.getByText('Loading playlist and buffering audio…')).toHaveCount(0)
  })

  test('DJ source and explicit offline analysis for ' + kind, async ({ page }) => {
    const playlist = { id: 'mix', name: 'Morning', smart: kind === 'smart', kind, folder: '' }
    const source = { playlist_id: playlist.id, source_type: kind }
    const writes: unknown[] = []
    let start: unknown
    let scope = 'profile-1'
    let pinned = false
    const rejected: unknown[] = []
    await page.routeWebSocket(/\/api$/, ws => {
      const server = ws.connectToServer()
      ws.onMessage(m => {
        const r = JSON.parse(String(m))
        const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
        if (r.kind !== 'request') return server.send(m)
        if (r.engine === 'playlists' && r.method === 'list') return reply([playlist])
        if (r.engine === 'playlists' && r.method === 'get')
          return reply({ playlist, song_ids: ['s1'], songs: [{ id: 's1', title: 'Song', artist: 'Test' }], filters: [] })
        if (r.engine === 'dj.ai') {
          if (r.method === 'offline_status') return reply({ offline: pinned, scope })
          if (r.method === 'set_offline') {
            if (r.params.expected_scope !== scope) {
              rejected.push(r.params)
              return ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'denied', message: 'The active profile changed.' } }))
            }
            writes.push(r.params)
            pinned = r.params.offline
            return reply({ offline: pinned })
          }
          if (r.method === 'start') { start = r.params; return reply({ running: true, manual: false }) }
        }
        server.send(m)
      })
      // Use the real host manifest so missing exports cannot pass unnoticed.
      server.onMessage(m => ws.send(m))
    })
    await page.goto('http://127.0.0.1:18790/#/library/' + (kind === 'crate' ? 'crates' : 'playlists'))
    const options = page.getByRole('button', { name: 'More options for Morning' })
    await options.click()
    const keep = page.getByText('Keep DJ analysis offline', { exact: true })
    await expect(keep).toBeVisible()
    scope = 'profile-2'
    await keep.click()
    await expect(page.getByText('The active profile changed.')).toBeVisible()
    expect(rejected).toEqual([{ ...source, offline: true, expected_scope: 'profile-1' }])
    expect(writes).toEqual([])
    await options.click()
    await keep.click()
    await expect.poll(() => writes.length).toBe(1)
    await page.reload()
    await options.click()
    await page.getByText('Stop keeping DJ analysis offline', { exact: true }).click()
    await expect.poll(() => writes.length).toBe(2)
    await options.click()
    await page.getByRole('menuitem', { name: 'Send to', exact: true }).click()
    await page.getByRole('menuitem', { name: 'Send to DJ AI', exact: true }).click()
    await expect(page).toHaveURL(/#\/dj$/)
    await expect.poll(() => start).toMatchObject(source)
    expect(start).not.toHaveProperty('prepare_only')
    expect(writes).toEqual([true, false].map(offline => ({ ...source, offline, expected_scope: 'profile-2' })))
  })
}

test('Send a profile backup to DJ without a local playlist or Player queue change', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 840 })
  const starts: unknown[] = []
  const writes: string[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.engine === 'remote' && r.method === 'profiles') return reply([{ id: 'dad', name: 'Dad', this_device: true }])
      if (r.engine === 'remote' && r.method === 'share_items') return reply(r.params?.from_profile === 'dad'
        ? [{ id: 'rog:mix', name: 'Family mix', kind: 'playlist', count: 3, can_copy: true }] : [])
      if (r.engine === 'dj.ai' && r.method === 'start') { starts.push(r.params); return reply({ running: true, manual: false }) }
      if (['playlists.copy', 'playlists.play', 'player.set_queue'].includes(r.engine + '.' + r.method)) {
        writes.push(r.method)
        return reply({})
      }
      if (r.engine === 'core' && r.method === 'modules') return reply([{ id: 'dj', name: 'DJ', title: 'DJ', menu: { group: 'main', order: 2 }, engines: ['dj', 'dj.ai'], kind: 'built_in', state: 'running', edition: 'full' }])
      if (r.engine === 'core' && r.method === 'manifest') return reply([
        { id: 'dj', state: 'running', methods: [{ name: 'load' }] },
        { id: 'dj.ai', state: 'running', methods: [{ name: 'start' }] },
      ])
      return reply([])
    })
  })
  await page.goto('http://127.0.0.1:18790/#/library/playlists')
  await expect(page.getByRole('button', { name: 'Play Family mix', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'More options for Family mix' }).click()
  await page.getByRole('menuitem', { name: 'Send to', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Send to DJ AI', exact: true }).click()
  await expect(page).toHaveURL(/#\/dj$/)
  await expect.poll(() => starts).toEqual([expect.objectContaining({ playlist_id: 'rog:mix', as_profile: 'dad', source_type: 'playlist' })])
  expect(writes).toEqual([])
})

test('phone DJ AI reloads local stations, playlists and crates after the first lookup fails', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  let skipped: unknown
  let synced = false
  let start: unknown
  const lists = [
    { id: 'demo', name: 'Demo', smart: true },
    { id: 'edm', name: 'Edm', smart: false },
    { id: 'likes', name: 'Likes', smart: false },
    { id: 'set', name: 'My set', smart: false, kind: 'crate' },
  ]
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.kind === 'request' && r.engine === 'server' && r.method === 'dj_sources') return reply([])
      if (r.engine === 'playlists' && r.method === 'list') {
        if (!synced) return ws.send(JSON.stringify({ kind: 'reply', id: r.id, error: { code: 'failed', message: 'Waiting for Library' } }))
        return reply(lists)
      }
      if (r.engine === 'dj.ai' && r.method === 'start') {
        const retrying = !!start
        start = r.params
        if (!retrying) return ws.send(JSON.stringify({kind:'reply',id:r.id,error:{code:'failed',message:'Song unavailable'}}))
        return reply({running:true,manual:false,current:'one',next:Array.from({length:10},(_,i)=>({
          song:'track-'+i, deck:i%2?'a':'b', at_seconds:85, cue_seconds:7, duration:4, safe_mode:false
        }))})
      }
      if (r.engine === 'dj.ai' && r.method === 'skip_next') {
        skipped = r.params
        return reply({})
      }
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/dj')
  const open = page.getByRole('radio', { name: 'DJ⚡Ai mixes' })
  await open.click()
  const picker = page.getByRole('dialog', { name: 'DJ⚡Ai mixing' })
  await expect(picker.getByRole('alert')).toHaveText('Waiting for Library')
  await expect(picker.getByRole('button', { name: 'Start DJ⚡Ai' })).toBeDisabled()
  await picker.getByRole('button', { name: 'Done' }).click()
  synced = true
  await open.click()
  const source = picker.getByRole('combobox', { name: 'Station, playlist or crate' })
  await expect(source.locator('option')).toHaveText(['Demo · Station', 'Edm · Playlist', 'Likes · Playlist', 'My set · Crate'])
  await source.selectOption('edm')
  await picker.getByRole('button', { name: 'Start DJ⚡Ai' }).click()
  await expect.poll(() => start).toMatchObject({ playlist_id: 'edm', source_type: 'playlist' })
  await expect(picker.getByRole('alert')).toHaveText('Song unavailable')
  await expect(source).toHaveValue('edm')
  await picker.getByRole('button',{name:'Start DJ⚡Ai'}).click()
  await expect(picker).toBeHidden()
  await expect(open).toHaveAttribute('aria-checked','true')
  const set = page.locator('details').filter({hasText:'Upcoming mix · 10'})
  await expect(set.getByText('Out 1:25 → In 0:07')).toHaveCount(10)
  await set.getByRole('button', {name:/Skip .* in upcoming mix/}).nth(8).click()
  await expect.poll(()=>skipped).toEqual({index:8,song:'track-8',dislike:false})
})
