import { createHash, createPrivateKey, createPublicKey, randomBytes, sign, X509Certificate } from 'node:crypto'
import { lstat, open } from 'node:fs/promises'
import { isAbsolute } from 'node:path'
import { checkServerIdentity } from 'node:tls'
import WebSocket from 'ws'

export async function readKey(path) {
  if (!isAbsolute(path) || (await lstat(path)).isSymbolicLink()) throw Error('Invalid key path')
  const file = await open(path, 'r')
  try {
    const stat = await file.stat()
    if (!stat.isFile() || stat.size > 8192 ||
        (process.platform !== 'win32' && (stat.uid !== process.getuid() || (stat.mode & 0o077)))) {
      throw Error('Key file must be private')
    }
    const bytes = await file.readFile()
    try {
      const key = createPrivateKey({ key: bytes, format: 'pem' })
      if (key.asymmetricKeyType !== 'ed25519') throw Error('Expected Ed25519')
      return key
    } finally {
      bytes.fill(0)
    }
  } finally {
    await file.close()
  }
}

export function identity(key) {
  const publicKey = createPublicKey(key).export({ format: 'jwk' })
  const raw = Buffer.from(publicKey.x, 'base64url')
  return { device: createHash('sha256').update(raw).digest('hex'), device_key: raw.toString('base64') }
}

// All objects below have ASCII keys from the fixed Companion action schemas.
// Rust sorts nested object fields before signing the AMP-DEVICE-2 array.
function sorted(_key, value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return value
  return Object.fromEntries(Object.keys(value).sort().map(k => [k, value[k]]))
}

export function packet(key, request) {
  const { device } = identity(key)
  const time = Math.floor(Date.now() / 1000)
  const nonce = randomBytes(24).toString('base64')
  const params = { kind: 'request', id: randomBytes(6).readUIntBE(0, 6), ...request }
  const method = 'companion'
  const bytes = JSON.stringify(['AMP-DEVICE-2', device, time, nonce, method, params], sorted)
  const signature = sign(null, Buffer.from(bytes), key).toString('base64')
  return { device, time, nonce, method, params, signature }
}

export function connection({ endpoint, certificate }) {
  const url = new URL(endpoint)
  if (url.protocol !== 'wss:' || url.pathname !== '/api' || url.search || url.hash ||
      url.username || url.password) throw Error('Invalid AMP Verse WebSocket endpoint')
  const der = Buffer.from(certificate, 'base64')
  if (der.toString('base64') !== certificate) throw Error('Invalid certificate')
  const cert = new X509Certificate(der)
  if (!cert.raw.equals(der)) throw Error('Invalid DER')
  const name = 'ampverse.local'
  return {
    url: url.href,
    options: {
      servername: name, ca: cert.toString(), minVersion: 'TLSv1.3',
      checkServerIdentity: (_, peer) => {
        if (!peer.raw?.equals(der)) return Error('Unexpected AMP Verse certificate')
        return checkServerIdentity(name, peer)
      },
      rejectUnauthorized: true, followRedirects: false, perMessageDeflate: false,
      handshakeTimeout: 8000, maxPayload: 1024 * 1024,
    },
  }
}

// One request per socket. Never retry a command after a lost reply.
export function send(conn, key, request, signal, Socket = WebSocket) {
  return new Promise((resolve, reject) => {
    signal.throwIfAborted()
    const ws = new Socket(conn.url, conn.options)
    const fail = () => finish(false)
    const timeout = setTimeout(fail, 30000)
    let done = false
    function finish(success) {
      if (done) return
      done = true
      clearTimeout(timeout)
      signal.removeEventListener('abort', fail)
      ws.terminate()
      if (success) resolve()
      else reject(Error('AMP Verse command failed'))
    }
    signal.addEventListener('abort', fail, { once: true })
    ws.on('error', fail)
    ws.once('close', fail)
    ws.once('open', () => {
      try {
        ws.send(JSON.stringify(packet(key, request)), err => { if (err) fail() })
      } catch { fail() }
    })
    ws.once('message', (data, binary) => {
      try {
        const reply = JSON.parse(data.toString())
        finish(!binary && Object.hasOwn(reply, 'ok') && !Object.hasOwn(reply, 'error'))
      } catch { fail() }
    })
  })
}
