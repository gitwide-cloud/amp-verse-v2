import { test, expect } from '@playwright/test'

test('Updates keeps the action in place through slow, interrupted and resumed transfers', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 760 })
  const available = { tag: 'v2.1.0', name: 'AMP Verse 2.1.0', size: 1000, notes: '' }
  let progress: Record<string, unknown> | null = null
  let installs = 0
  let emit: (data: Record<string, unknown>) => void
  await page.routeWebSocket(/\/api$/, ws => {
    let seq = 0
    emit = data => {
      progress = { tag: available.tag, ...data }
      ws.send(JSON.stringify({ kind: 'announcement', topic: 'updater.progress', engine: 'updater', data: progress, seq: ++seq }))
    }
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request') return
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.method === 'manifest') return reply([{ id: 'addons' }, { id: 'updater' }])
      if (r.engine !== 'addons') return reply([])
      if (r.method === 'list') return reply([])
      if (r.method === 'app_status') return reply({ installed: '2.0.1', channel: 'alpha', edition: 'full', available, progress })
      if (r.method === 'app_install') {
        installs++
        reply({ started: true })
        emit({ stage: 'download', received: 0, total: 1000 })
        return
      }
      reply([])
    })
  })
  await page.goto('http://127.0.0.1:18790/#/addons/updates')
  const region = page.getByRole('region', { name: 'AMP Verse updates' })
  const action = region.getByRole('button', { name: 'Download and install' })
  const meter = region.getByRole('progressbar')
  await expect(action).toBeVisible()
  // Browser scroll restoration and auto-centering can change viewport coordinates.
  // Compare the exact document position and dimensions of the replacement.
  const bounds = (element: Element) => {
    const { x, y, width, height } = element.getBoundingClientRect()
    return { x: x + window.scrollX, y: y + window.scrollY, width, height }
  }
  await action.scrollIntoViewIfNeeded()
  await page.evaluate(async () => { await document.fonts.ready })
  const box = await action.evaluate(bounds)
  await action.dblclick()
  await expect(meter).toHaveAttribute('aria-valuenow', '0')
  expect(await meter.evaluate(bounds)).toEqual(box)
  expect(installs).toBe(1)
  await expect(region.getByRole('button', { name: 'Check again' })).toBeDisabled()
  emit!({ stage: 'download', received: 372, total: 1000 })
  await expect(meter).toHaveAttribute('aria-valuenow', '37')
  await expect(meter).toContainText('372/1000 B')
  await page.reload()
  await expect(meter).toHaveAttribute('aria-valuenow', '37')
  emit!({ stage: 'failed', error: 'Connection lost. Retry.' })
  await expect(region.getByRole('alert')).toContainText('Connection lost')
  await region.getByRole('button', { name: 'Retry' }).click()
  await expect(meter).toHaveAttribute('aria-valuenow', '0')
  emit!({ stage: 'download', received: 512, total: null })
  await expect(meter).toContainText('512 B')
  await expect(meter).not.toHaveAttribute('aria-valuenow')
  emit!({ stage: 'verify' })
  await expect(meter).toHaveAccessibleName('Verifying')
  emit!({ stage: 'failed', error: 'Digest mismatch. Retry.' })
  await expect(region.getByRole('alert')).toContainText('Digest mismatch')
  await region.getByRole('button', { name: 'Retry' }).click()
  await expect(meter).toHaveAttribute('aria-valuenow', '0')
  emit!({ stage: 'install' })
  await expect(meter).toHaveAccessibleName('Installing')
  emit!({ stage: 'handoff' })
  await expect(region.getByRole('status')).toHaveText('Restart required')
  expect(installs).toBe(3)
})

test('phone can scroll Add-ons in both directions', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 420 })
  await page.goto('http://127.0.0.1:18790/#/addons')
  await expect(page.getByRole('tab', { name: /^Add-ons/ })).toBeVisible()
  await page.mouse.move(180, 200)
  await page.mouse.wheel(0, 600)
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(0)
  await page.mouse.wheel(0, -600)
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBe(0)
})

// The add-on manager screen against a fresh profile. Changes nothing on disk.
test('Manage add-ons: installed list with details, Browse, Updates, and a file is checked before installing', async ({ page }) => {
  await page.goto('http://127.0.0.1:18790/#/addons')
  await expect(page.getByRole('heading', { name: 'Manager', level: 1 })).toBeVisible()
  await expect(page.getByRole('tab', { name: /^Add-ons/ })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByText('Add-ons aren\'t sandboxed', { exact: false }).first()).toBeVisible()

  await page.getByRole('tab', { name: 'Browse' }).click()
  await expect(page.getByLabel('Search add-ons')).toBeVisible()
  await expect(page.getByText(/add-on list|No add-ons|Get$|Getting the list|Couldn't get|isn't available/).first()).toBeVisible()

  await page.getByRole('tab', { name: /^Updates/ }).click()
  await expect(page.getByRole('region', { name: 'Add-on updates' })).toBeVisible()
  await expect(page.getByText(/up to date|updates with its own installer|is out|Couldn't read/).first()).toBeVisible()

  await page.getByRole('tab', { name: /^Add-ons/ }).click()
  await page.getByRole('button', { name: 'Import add-on (.ampaddon)…' }).click()
  const check = page.getByRole('button', { name: 'Check package' })
  await expect(check).toBeDisabled()
  await page.getByLabel('Path to the add-on package').fill('/no/such/folder/missing.ampaddon')
  await check.click()
  await expect(page.locator('p.note[role="status"]')).toBeVisible()
  await page.getByRole('button', { name: 'Cancel' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

// A faked community add-on with an update, and a faked app update, so the panel and Updates tab show.
test('An installed add-on shows its panel; Updates lists the app and add-on updates', async ({ page }) => {
  const lyrics = { warnings: [], id: 'lyrics', name: 'Lyrics', version: '0.6.1', publisher: { name: '@kaylee-dev', url: null }, description: 'Shows timed lyrics on Now Playing and the TV.',
    official: false, enabled: true, state: 'update_ready', size_bytes: 420000, runs_on: 'desktop', uses: {}, needs: [], skin_tokens: [], skin_parts: [], provides: [], trust: '',
    permissions: [{ name: 'library.read', why: 'Song names to find lyrics', label: 'Read your library', granted: true, new: false }, { name: 'net', why: 'Fetch lyrics', label: 'Reach the internet', granted: false, new: false }] }
  const lab = { ...lyrics, id: 'labx', name: 'Lab', official: true, state: 'running', publisher: { name: 'AMP Verse', url: null }, description: 'Mashups and stems.' }
  const fake: Record<string, unknown> = {
    'addons.list': [lab, lyrics], 'addons.log': [],
    'addons.app_status': { installed: '2.0.1', channel: 'stable', edition: 'full', available: { tag: 'v2.1.0', name: 'AMP Verse 2.1.0', size: 52000000, notes: 'Faster scans' } },
  }
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m)); const key = `${r.engine}.${r.method}`
      if (r.kind === 'request' && key in fake) ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: fake[key] }))
      else server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/addons')
  await page.getByRole('button', { name: 'Lyrics: show details' }).click()
  const panel = page.getByRole('region', { name: 'Lyrics details' })
  await expect(panel.getByText('by @kaylee-dev · version 0.6.1', { exact: false })).toBeVisible()
  await expect(panel.getByText('Update ready')).toBeVisible()
  await expect(panel.getByRole('switch', { name: 'Allow: Reach the internet' }).or(panel.getByRole('checkbox', { name: 'Allow: Reach the internet' }))).toBeVisible()
  await expect(panel.getByRole('button', { name: 'Hold to remove' })).toBeVisible()
  await page.getByRole('tab', { name: 'Updates · 1' }).click()
  await expect(page.getByRole('heading', { name: 'AMP Verse v2.1.0 is out' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Download and install' })).toBeVisible()
  await expect(page.getByRole('region', { name: 'Add-on updates' }).getByText('Lyrics 0.6.1')).toBeVisible()
})

test('Browse checks the selected add-on in chunks before offering to install it', async ({ page }) => {
  const offsets: number[] = []
  const actions: string[] = []
  await page.routeWebSocket(/\/api$/, ws => {
    const server = ws.connectToServer()
    ws.onMessage(m => {
      const r = JSON.parse(String(m))
      if (r.kind !== 'request' || r.engine !== 'addons') return server.send(m)
      const reply = (ok: unknown) => ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
      if (r.method === 'list' || r.method === 'library_actions') return reply([])
      actions.push(r.method)
      if (r.method === 'upload_package') {
        offsets.push(r.params.offset)
        return reply(r.params.upload === 'part' ? { upload: 'part', path: 'checked.ampaddon' } : { upload: 'part' })
      }
      if (r.method === 'inspect' && r.params.path === 'checked.ampaddon') return reply({
        id: 'community.test.example', name: 'Sample', version: '1.0.0', publisher: { name: 'Tester' },
        size_bytes: 262145, warnings: [], needs: [], permissions: [], provides: ['engine'], runs_on: 'desktop',
      })
      server.send(m)
    })
    server.onMessage(m => ws.send(m))
  })
  await page.goto('http://127.0.0.1:18790/#/addons')
  await page.getByRole('button', { name: 'Import add-on (.ampaddon)…' }).click()
  await page.getByLabel('Browse for package…').setInputFiles({
    name: 'example.ampaddon', mimeType: 'application/zip', buffer: Buffer.alloc(262145),
  })
  await page.getByRole('button', { name: 'Check package' }).click()
  await expect(page.getByRole('dialog', { name: 'Install Sample?' })).toBeVisible()
  expect(offsets).toEqual([0, 262144])
  expect(actions).toEqual(['upload_package', 'upload_package', 'inspect'])
})

test('Manager and saved links open the correct add-on', async ({ page }) => {
  await page.routeWebSocket(/\/api$/, ws => ws.onMessage(message => {
    const r = JSON.parse(String(message))
    if (r.kind !== 'request') return
    const modules = ['custom', 'podcasts'].map(id => ({
      id, name: id, title: id, edition: 'lite', kind: 'addon', state: 'running',
      engines: [id], menu: { group: 'addons', order: 100 },
    }))
    const ok = r.method === 'manifest' ? [{ id: 'addons' }] : r.method === 'modules' ? modules : []
    ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok }))
  }))
  await page.goto('http://127.0.0.1:18790/#/addons')
  await page.getByRole('button', { name: /custom: show details/i }).click()
  await page.getByRole('link', { name: /Open custom/i }).click()
  await expect(page.getByText(/custom is installed and running/)).toBeVisible()
  await page.goto('http://127.0.0.1:18790/#/addon/podcasts')
  await expect(page.getByRole('heading', { name: 'Podcasts' })).toBeVisible()
  await page.goto('http://127.0.0.1:18790/#/addon/%')
  await expect(page.getByText(/isn't installed/)).toBeVisible()
})
