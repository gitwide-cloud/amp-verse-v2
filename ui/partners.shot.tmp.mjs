import { chromium } from '/home/claude/amp-verse-v2/ui/node_modules/.pnpm/node_modules/playwright/index.mjs'
const b = await chromium.launch({ executablePath: '/opt/pw-browsers/chromium-1243/chrome-linux64/chrome' })
const page = await b.newPage({ viewport: { width: 1300, height: 1000 } })
const errs = []; page.on('pageerror', e => errs.push(e.message))
const day = 86400000, now = Date.now()
const sync = (mode, playlists = []) => ({ mode, playlists, folders: [], every_days: 7, window: { start: '01:00', end: '06:00' }, max_mbps: 50, disk_limit_gb: 800 })
const fake = {
  'server.partners': [
    { id: 'p1', name: 'Office', address: '10.0.0.5', mode: 'direct', online: true, last_seen: now, sync: sync('playlists', ['pl1', 'pl3']), sharing: 'on', stats: { songs_copied: 1240, bytes_copied: 9.8e9, last_run: now - 2 * day, next_run: now + 5 * day } },
    { id: 'p2', name: 'Cabin', address: '100.64.1.9', mode: 'tailscale', online: false, last_seen: now - 3 * day, sync: sync('off'), sharing: 'paused', stats: { songs_copied: 0, bytes_copied: 0, last_run: null, next_run: null } },
  ],
  'server.partner_playlists': [{ id: 'pl1', name: 'Oppnight walk-ups' }, { id: 'pl2', name: 'Pre-show' }, { id: 'pl3', name: 'Recognition' }],
  'server.access_requests': [{ request: 'r1', partner: 'p1', partner_name: 'Office', songs: [{ id: 's1', title: 'Shout', artist: 'Isley Brothers' }], at: now - 3600e3 }],
  'server.copy_estimate': { songs: 312, bytes: 2.6e9, free_bytes: 1.2e12, fits: true },
  'library.partner_diff': [{ partner: 'p1', partner_name: 'Office', fields: { cues: { mine: [1, 2, 3], theirs: [1, 2, 3, 4, 5, 6, 7, 8] }, energy: { mine: 6, theirs: 8 } } }],
  'library.set_visibility': null, 'server.partner_set': null,
}
await page.routeWebSocket(/\/api$/, ws => {
  const server = ws.connectToServer()
  ws.onMessage(m => {
    const r = JSON.parse(m)
    const key = `${r.engine}.${r.method}`
    if (r.kind === 'request' && key in fake) { ws.send(JSON.stringify({ kind: 'reply', id: r.id, ok: fake[key] })); return }
    server.send(m)
  })
  server.onMessage(m => ws.send(m))
})
await page.goto('http://127.0.0.1:18790/#/settings'); await page.waitForTimeout(1500)
await page.getByRole('heading', { name: 'Partner servers' }).scrollIntoViewIfNeeded()
await page.getByRole('button', { name: 'Settings' }).first().click(); await page.waitForTimeout(600)
await page.locator('[data-partner="p1"]').screenshot({ path: '/tmp/pt-card.png' })
await page.screenshot({ path: '/tmp/pt-settings.png', fullPage: true })
await page.getByRole('button', { name: 'Copy now' }).click(); await page.waitForTimeout(700)
await page.screenshot({ path: '/tmp/pt-estimate.png' })
await page.keyboard.press('Escape'); await page.waitForTimeout(300)
// Library with a song
await page.evaluate(() => new Promise(res => { const s = new WebSocket('/api'); s.onopen = () => s.send(JSON.stringify({ kind: 'request', id: 1, engine: 'library', method: 'add_folder', params: { path: '/tmp/djm' } })); s.onmessage = () => { s.send(JSON.stringify({ kind: 'request', id: 2, engine: 'library', method: 'rescan', params: { folder: '/tmp/djm' } })); s.onmessage = () => res() } }))
await page.goto('http://127.0.0.1:18790/#/library/songs'); await page.waitForTimeout(2000)
await page.screenshot({ path: '/tmp/pt-library.png' })
await page.getByRole('button', { name: 'Compare' }).first().click(); await page.waitForTimeout(600)
await page.screenshot({ path: '/tmp/pt-compare.png' })
console.log('errors', errs)
await b.close()
