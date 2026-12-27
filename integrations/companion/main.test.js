import test from 'node:test'
import assert from 'node:assert/strict'
import { generateKeyPairSync, verify, X509Certificate } from 'node:crypto'
import { EventEmitter } from 'node:events'
import { rootCertificates } from 'node:tls'
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { InstanceBase } from '@companion-module/base'
import { validateManifest } from '@companion-module/base/manifest'
import manifest from './companion/manifest.json' with { type: 'json' }
import pkg from './package.json' with { type: 'json' }
import AmpVerse, { definitions } from './main.js'
import { connection, identity, packet, readKey, send } from './client.js'

test('Bitfocus manifest, module API and registered actions agree', () => {
  validateManifest(manifest, false)
  assert.equal(manifest.runtime.apiVersion, pkg.dependencies['@companion-module/base'])
  assert.equal(manifest.version, pkg.version)
  assert.ok(AmpVerse.prototype instanceof InstanceBase)
  assert.deepEqual(AmpVerse.prototype.getConfigFields().map(f => f.id), ['endpoint', 'certificate', 'keyPath'])
})

test('every button maps to exactly one request, optionally forwarded to a device', async () => {
  const calls = []
  const defs = definitions(request => { calls.push(request) })
  const switches = { request: true, see_playlists: false, switch_playlist: false,
    play_next: false, play_now: false, skip: false, approve_first: true }
  const cases = {
    play_song: ['player', 'play', { song: 'track' }],
    play_playlist: ['playlists', 'play', { id: 'mix', shuffle: true }],
    seek: ['player', 'seek', { seconds: 10.123 }],
    pause: ['player', 'pause', {}],
    next: ['player', 'next', {}],
    load_deck: ['dj', 'load', { deck: 'b', song: 'track' }],
    cue: ['dj', 'cue', { deck: 'b', index: 2 }],
    play_deck: ['dj', 'play', { deck: 'b' }],
    session_start: ['remote', 'session_start', { switches }],
    session_stop: ['remote', 'session_stop', {}],
  }
  assert.deepEqual(Object.keys(defs).sort(), Object.keys(cases).sort())
  for (const [action, [engine, method, params]] of Object.entries(cases)) {
    const options = { song: 'track', id: 'mix', shuffle: true, deck: 'b', index: 2, seconds: 10.1232, approve_first: true }
    await defs[action].callback({ options })
    assert.deepEqual(calls.shift(), { engine, method, params })
    const device = 'd'.repeat(64)
    await defs[action].callback({ options: { ...options, device } })
    assert.deepEqual(calls.shift(), { engine: 'server', method: 'command', params: { device, engine, method, params } })
  }
  for (const [name, options] of [['cue', { index: 0.5 }], ['load_deck', { song: 's', deck: 'z' }],
    ['seek', { seconds: -1 }], ['next', { device: 'bad' }], ['play_song', { song: '' }]]) {
    await assert.rejects(defs[name].callback({ options }))
  }
  assert.deepEqual(calls, [])
})

test('only Ed25519 public identity is exported and signatures match the server field order', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'amp-companion-'))
  t.after(() => rm(dir, { recursive: true, force: true }))
  const path = join(dir, 'fixture.pem')
  const { privateKey, publicKey } = generateKeyPairSync('ed25519')
  await writeFile(path, privateKey.export({ format: 'pem', type: 'pkcs8' }), { mode: 0o600 })
  const key = await readKey(path)
  const { device, device_key } = identity(key)
  const module = Object.create(AmpVerse.prototype)
  let pairing
  module.setVariableValues = values => { pairing = values }
  module.updateStatus = () => {}
  await module.configUpdated({ endpoint: 'wss://127.0.0.1:18791/api',
    certificate: new X509Certificate(rootCertificates[0]).raw.toString('base64'), keyPath: path })
  assert.deepEqual(pairing, { amp_pairing_key: device_key })
  await module.destroy()
  assert.deepEqual(pairing, { amp_pairing_key: '' })
  assert.equal(Buffer.from(device_key, 'base64').length, 32)
  assert.match(device, /^[a-f0-9]{64}$/)
  const request = { engine: 'server', method: 'command',
    params: { engine: 'player', params: { seconds: 42 }, method: 'seek', device } }
  const signed = packet(key, request)
  const { nonce, time, signature, params } = signed
  assert.equal(Buffer.from(nonce, 'base64').length, 24)
  assert.notEqual(packet(key, request).nonce, nonce)
  assert.equal(signed.method, 'companion')
  assert.equal(signed.device, device)
  const canonical = seconds => Buffer.from(JSON.stringify(['AMP-DEVICE-2', device, time, nonce, 'companion',
    { engine: 'server', id: params.id, kind: 'request', method: 'command',
      params: { device, engine: 'player', method: 'seek', params: { seconds } } }]))
  assert.ok(verify(null, canonical(42), publicKey, Buffer.from(signature, 'base64')))
  assert.ok(!verify(null, canonical(43), publicKey, Buffer.from(signature, 'base64')))
  await assert.rejects(readKey('relative.pem'))
})

test('WSS only, pinned DER, TLS 1.3, no redirect or fallback', () => {
  const certificate = new X509Certificate(rootCertificates[0]).raw.toString('base64')
  const { options } = connection({ endpoint: 'wss://127.0.0.1:18790/api', certificate })
  assert.equal(options.servername, 'ampverse.local')
  assert.equal(options.minVersion, 'TLSv1.3')
  assert.equal(options.rejectUnauthorized, true)
  assert.equal(options.followRedirects, false)
  assert.deepEqual(new X509Certificate(options.ca).raw, Buffer.from(certificate, 'base64'))
  assert.ok(options.checkServerIdentity('', { raw: Buffer.alloc(0) }) instanceof Error)
  for (const endpoint of ['ws://localhost/api', 'wss://localhost/other', 'wss://localhost/api?x=y']) {
    assert.throws(() => connection({ endpoint, certificate }))
  }
})

test('socket accepts null success, rejects errors and never retries or leaks remote text', async () => {
  const { privateKey } = generateKeyPairSync('ed25519')
  const request = { engine: 'player', method: 'next', params: {} }
  let count = 0
  let response = { ok: null }
  class Mock extends EventEmitter {
    constructor() { super(); queueMicrotask(() => this.emit('open')) }
    send(frame) {
      count++
      assert.equal(JSON.parse(frame).params.method, 'next')
      this.emit('message', Buffer.from(JSON.stringify(response)), false)
    }
    terminate() { this.emit('close') }
  }
  const controller = new AbortController()
  const run = () => send({}, privateKey, request, controller.signal, Mock)
  await run()
  response = { error: { message: 'untrusted' } }
  await assert.rejects(run(), { message: 'AMP Verse command failed' })
  controller.abort()
  await assert.rejects(run())
  assert.equal(count, 2)
})
