import { chromium } from '/home/claude/amp-verse-v2/ui/node_modules/.pnpm/playwright@1.66.1/node_modules/playwright/index.mjs'
const b = await chromium.launch({ executablePath: '/opt/pw-browsers/chromium-1243/chrome-linux64/chrome' })
const base = 'http://127.0.0.1:18790/'
async function api(page, engine, method, params = {}) {
  return page.evaluate(([engine, method, params]) => new Promise(res => {
    const ws = new WebSocket(location.origin.replace('http', 'ws') + '/api')
    ws.onopen = () => ws.send(JSON.stringify({ kind: 'request', id: 1, engine, method, params }))
    ws.onmessage = m => { const d = JSON.parse(m.data); if (d.kind === 'reply') { res(d); ws.close() } }
  }), [engine, method, params])
}
const page = await b.newPage({ viewport: { width: 1400, height: 1000 } })
const errs = []; page.on('pageerror', e => errs.push(e.message)); page.on('console', m => m.type() === 'error' && errs.push(m.text()))
await page.goto(base); await page.waitForTimeout(1500)
console.log(JSON.stringify(await api(page, 'library', 'add_folder', { path: '/tmp/djm' })).slice(0, 150))
console.log(JSON.stringify(await api(page, 'library', 'rescan', { folder: '/tmp/djm' })).slice(0, 150))
const songs = await api(page, 'library', 'songs', { offset: 0, limit: 10 })
const ids = songs.ok.songs.map(s => s.id); console.log(ids.length)
console.log(JSON.stringify(await api(page, 'playlists', 'create', { name: 'Party' })).slice(0, 200))
console.log(JSON.stringify(await api(page, 'dj', 'set_output', { device_id: 'null' })).slice(0, 150))
await page.goto(base + '#/dj'); await page.waitForTimeout(1500)
await page.screenshot({ path: '/tmp/dj-empty.png' })
// Load via the picker UI
await page.getByRole('button', { name: 'Load', exact: true }).first().click(); await page.waitForTimeout(600)
await page.screenshot({ path: '/tmp/dj-picker.png' })
await page.getByRole('button', { name: /Load .* onto deck A/ }).first().click(); await page.waitForTimeout(1200)
console.log(JSON.stringify(await api(page, 'dj', 'load', { deck: 'b', song: ids[1] })).slice(0, 150))
await page.waitForTimeout(800)
await page.getByRole('button', { name: 'Play deck A' }).first().click(); await page.waitForTimeout(1500)
const fader = page.getByRole('slider', { name: 'Crossfader' }); await fader.focus(); for (let i = 0; i < 20; i++) await page.keyboard.press('ArrowLeft')
await page.waitForTimeout(800)
const st = await api(page, 'dj', 'state'); console.log('state', st.ok?.a.playing, st.ok?.a.seconds?.toFixed(1), st.ok?.crossfader, st.error?.message)
await page.screenshot({ path: '/tmp/dj-live.png', fullPage: true })
const ph = await b.newPage({ viewport: { width: 390, height: 844 }, deviceScaleFactor: 2 })
await ph.goto(base + '#/dj'); await ph.waitForTimeout(1500); await ph.screenshot({ path: '/tmp/dj-phone.png', fullPage: true })
await ph.getByRole('tab', { name: 'Mixer' }).click(); await ph.waitForTimeout(800); await ph.screenshot({ path: '/tmp/dj-phone-mixer.png' })
console.log('errors', errs)
await b.close()
