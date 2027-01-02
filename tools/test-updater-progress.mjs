// Run after building ui/app. For a USB lab phone: adb reverse tcp:4380 tcp:4380
// Open http://127.0.0.1:4380/ or /?unknown or /?interrupt. No installer is ever executed.
import { createServer } from 'node:http'
import { createHash } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { setTimeout as sleep } from 'node:timers/promises'

const dist = new URL('../ui/app/dist/', import.meta.url)
const html = await readFile(new URL('index.html', dist), 'utf8')
const file = Buffer.alloc(8 * 1024 * 1024, 0x76)
const hash = createHash('sha256').update(file).digest('hex')

// Substitute only the isolated page's transport. Manager and its progress control are the built UI.
function fixture(expected, size) {
  location.hash = '#/addons/updates'
  const query = new URLSearchParams(location.search)
  const available = { tag: 'v2.0.0-alpha.76', name: 'Synthetic transfer', size: query.has('unknown') ? 0 : size,
    notes: 'Test fixture only. The file is deliberately corrupted to demonstrate verification failure and Retry. No software will be installed.' }
  let progress = null
  let seq = 0
  window.WebSocket = class {
    static OPEN = 1
    readyState = 1
    constructor() { queueMicrotask(() => this.onopen()) }
    emit(data) { this.onmessage({ data: JSON.stringify(data) }) }
    send(message) {
      const { kind, engine, method, id } = JSON.parse(message)
      if (kind !== 'request') return
      const ok = value => this.emit({ kind: 'reply', id, ok: value })
      if (engine === 'core' && method === 'manifest') return ok([{ id: 'addons' }, { id: 'updater' }])
      if (engine === 'core' && method === 'modules') return ok([])
      if (engine === 'addons') {
        if (method === 'list' || method === 'library_actions') return ok([])
        if (method === 'app_status') return ok({ installed: '2.0.0-alpha.75', channel: 'alpha', edition: 'full', available, progress })
        if (method === 'app_check') return ok(available)
        if (method === 'app_install' && (!progress || progress.stage === 'failed')) {
          ok({ started: true })
          return this.transfer()
        }
      }
      this.emit({ kind: 'reply', id, error: { code: 'not_installed', message: 'Unavailable in this isolated test.' } })
    }
    async transfer() {
      let received = 0
      let total = null
      const report = (stage, error) => {
        progress = { tag: available.tag, stage, received, total, error }
        this.emit({ kind: 'announcement', engine: 'updater', topic: 'updater.progress', seq: ++seq, data: progress })
      }
      report('download')
      try {
        const response = await fetch('/fixture.bin' + location.search)
        total = Number(response.headers.get('Content-Length')) || null
        const body = new Uint8Array(size)
        const reader = response.body.getReader()
        for (;;) {
          const { value, done } = await reader.read()
          if (done) break
          body.set(value, received)
          received += value.length
          report('download')
        }
        if (received !== size) throw new Error('Incomplete transfer')
        report('verify')
        const digest = await crypto.subtle.digest('SHA-256', body)
        const actual = Array.from(new Uint8Array(digest), b => b.toString(16).padStart(2, '0')).join('')
        report('failed', actual === expected ? 'Unexpected test digest. Stop the fixture.' : 'Digest mismatch as expected. Retry to repeat.')
      } catch { report('failed', 'Transfer interrupted. Retry to repeat.') }
    }
  }
}

const types = { js: 'text/javascript', css: 'text/css', png: 'image/png', gif: 'image/gif', webp: 'image/webp', woff2: 'font/woff2', svg: 'image/svg+xml' }
createServer(async (request, response) => {
  const { pathname, searchParams } = new URL(request.url, 'http://127.0.0.1')
  response.setHeader('Cache-Control', 'no-store')
  if (pathname === '/') {
    const script = `<script>(${fixture})(${JSON.stringify(hash)},${file.length})</script>`
    return response.writeHead(200, { 'Content-Type': 'text/html' }).end(html.replace('</head>', () => script + '</head>'))
  }
  if (pathname === '/fixture.bin') {
    if (!searchParams.has('unknown')) response.setHeader('Content-Length', file.length)
    const data = Buffer.from(file)
    data[0] ^= 1
    for (let i = 0; i < data.length && !response.destroyed; i += 65536) {
      if (searchParams.has('interrupt') && i >= data.length / 2) return response.destroy()
      response.write(data.subarray(i, i + 65536))
      await sleep(180)
    }
    return response.end()
  }
  if (/^\/(assets\/)?[\w.-]+$/.test(pathname)) {
    const bytes = await readFile(new URL(pathname.slice(1), dist)).catch(() => null)
    if (bytes) return response.writeHead(200, { 'Content-Type': types[pathname.split('.').pop()] || 'application/octet-stream' }).end(bytes)
  }
  response.writeHead(404).end()
}).listen(4380, '127.0.0.1', () => console.log('Updater fixture ready at http://127.0.0.1:4380/'))
