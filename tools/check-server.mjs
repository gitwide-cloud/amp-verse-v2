// Node 22.15+ on Windows or Linux: node check-server.mjs ./amp-server
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { access, mkdtemp, rm } from 'node:fs/promises'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

assert(process.argv[2], 'Pass the server executable path')
const base = 'http://127.0.0.1:18790'
const probe = createServer()
probe.listen(18790, '127.0.0.1')
await once(probe, 'listening')
await new Promise(done => probe.close(done))
const profile = await mkdtemp(join(tmpdir(), 'amp-server-test-'))
const server = spawn(resolve(process.argv[2]), [], {
  env: { ...process.env, AMP_TEST_PROFILE: profile, AMP_CLOUDFLARED: undefined },
  windowsHide: true, stdio: 'ignore'
})
const closed = new Promise(done => server.once('close', done))
let socket
try {
  await once(server, 'spawn')
  const signal = AbortSignal.timeout(30000)
  let page
  while (!page) {
    assert.equal(server.exitCode, null, 'Server exited during startup')
    try {
      page = await fetch(base + '/dev/engines', { signal, redirect: 'error' })
    } catch (err) {
      if (err.cause?.code !== 'ECONNREFUSED') throw err
      await delay(200, undefined, { signal })
    }
  }
  assert.equal(page.status, 200)
  assert.match(await page.text(), /<html/i)
  socket = new WebSocket('ws://127.0.0.1:18790/api')
  await once(socket, 'open', { signal })
  async function request(id, engine, method, params = {}) {
    const reply = once(socket, 'message', { signal })
    socket.send(JSON.stringify({ kind: 'request', id, engine, method, params }))
    const frame = JSON.parse((await reply)[0].data)
    assert.equal(frame.kind, 'reply')
    assert.equal(frame.id, id)
    assert(!frame.error, method + ' failed')
    return frame.ok
  }
  assert.equal(await request(1, 'core', 'ping'), 'pong')
  const engines = await request(2, 'core', 'manifest')
  const expected = 'core demo library player playlists stems skins addons ui quick deep genius cast discord remote dj dj.ai server circles icq updater'.split(' ')
  assert.deepEqual(engines.map(e => e.id).sort(), expected.sort())
  for (const engine of engines) assert.equal(engine.state, 'running', engine.id)
  assert.deepEqual(await request(3, 'demo', 'echo', { hello: 'v2' }), { hello: 'v2' })
  await request(4, 'dj', 'state')
  assert.equal((await request(5, 'dj.ai', 'plan')).running, false)
  assert.deepEqual(await request(9, 'circles', 'list'), [])
  await access(join(profile, 'logs', 'core.log'))
  await access(join(profile, 'logs', 'server.log'))
  const status = await request(6, 'server', 'launcher_status')
  assert.equal((await request(8, 'addons', 'app_status')).edition, 'server')
  assert.equal(status.trusted_vpn, '')
  assert.equal(status.state, 'running')
  assert.equal(status.port, 18790)
  assert.equal(status.lan_enabled, false)
  assert.equal(status.addresses[0].url, base + '/')
  const probePort = createServer()
  probePort.listen(0, '127.0.0.1')
  await once(probePort, 'listening')
  const port = probePort.address().port
  await new Promise(done => probePort.close(done))
  const switched = await request(7, 'server', 'set_launcher', { port })
  assert.equal(switched.port, port)
  const moved = await fetch(switched.addresses[0].url + 'api/health', { signal })
  assert.equal((await moved.json()).app, 'amp-verse-v2-server')
  console.log('Server passed: embedded console, ping, engine manifest, echo, DJ state, DJ AI plan and isolated log')
} finally {
  socket?.close()
  server.kill()
  await closed
  await rm(profile, { recursive: true, force: true, maxRetries: 3 })
}
