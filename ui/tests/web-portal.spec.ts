import { test, expect, chromium } from '@playwright/test'
import { X509Certificate, createHash } from 'node:crypto'
import { get } from 'node:https'

// Use the isolated GitHub test host only. Never change the LAN switch on a developer's instance.
test('standalone HTTPS portal pairs and revokes a browser', async ({page}) => {
  test.skip(process.env.GITHUB_ACTIONS !== 'true' || process.platform !== 'linux')
  await page.goto('http://127.0.0.1:18790/dev/engines')
  const call = (method: string, params = {}) => page.evaluate(({method, params}) => new Promise<any>((resolve, reject) => {
    const ws = new WebSocket('/api')
    ws.onopen = () => ws.send(JSON.stringify({kind:'request',id:1,engine:'server',method,params}))
    ws.onmessage = e => {
      const r = JSON.parse(e.data)
      if (r.kind !== 'reply') return
      ws.close()
      if (r.error) reject(new Error(r.error.message))
      else resolve(r.ok)
    }
    ws.onerror = () => reject(new Error('Local server API unavailable'))
  }), {method,params})
  await call('set_lan', {on:true})
  try {
    const web = await call('web_status')
    const der = await (await page.request.get(web.setup + 'ca.crt')).body()
    expect(createHash('sha256').update(der).digest('hex')).toBe(web.fingerprint)
    const ca = new X509Certificate(der).toString()
    const pin = await new Promise<string>((resolve,reject) => {
      get(web.url,{ca},res => {
        const leaf = new X509Certificate((res.socket as import('node:tls').TLSSocket).getPeerCertificate().raw)
        resolve(createHash('sha256').update(leaf.publicKey.export({type:'spki',format:'der'})).digest('base64'))
        res.resume()
      }).on('error',reject)
    })
    const browser = await chromium.launch({args:['--ignore-certificate-errors-spki-list='+pin]})
    try {
      const device = await browser.newPage()
      await device.goto(web.setup)
      await device.getByRole('link',{name:'Open AMP Verse'}).click()
      await device.getByLabel('Device name').fill('Test browser')
      await device.getByRole('button',{name:'Pair this device'}).click()
      await expect.poll(() => new URL(device.url()).pathname).toBe('/')
      await expect.poll(() => device.evaluate(async () => !!(await navigator.serviceWorker.getRegistration())?.active)).toBe(true)
      const entry = (await call('devices')).find((d:any) => d.name === 'Test browser')
      expect(entry.kind).toBe('browser')
      await call('revoke',{device:entry.id})
      expect(await device.evaluate(async () => (await fetch('/media/test')).status)).toBe(403)
    } finally { await browser.close() }
  } finally { await call('set_lan', {on:false}) }
})