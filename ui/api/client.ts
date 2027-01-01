import { browserPlayer } from './web-player'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { ExportWav, WavChunk } from './lab'
import type { Envelope, Announcement, Reply, Request } from './types'

// In-app server views run at a per-session loopback origin and use the pinned proxy.
const nativeTransport = () => isTauri() && !(typeof location !== 'undefined' && location.protocol === 'http:' && location.hostname === '127.0.0.1')

type Send = (message: Envelope) => Promise<void>
type Listener = (message: Announcement) => void
const subscriptions = new Map<Listener, string[]>()
const pending = new Map<number, { resolve: (reply: Reply) => void, reject: (error: Error) => void }>()
let nextId = 1
let connection: Promise<Send> | undefined
const connectionListeners = new Set<(up: boolean) => void>()
/** Told false when the link to the server drops and true when it's back (web UI only; the app is always linked). */
export function onConnection(cb: (up: boolean) => void): () => void {
  connectionListeners.add(cb)
  return () => connectionListeners.delete(cb)
}
const tell = (up: boolean) => { for (const cb of connectionListeners) cb(up) }

function receive(message: Envelope) {
  if (message.kind === 'reply') {
    pending.get(message.id)?.resolve(message)
    pending.delete(message.id)
  } else if (message.kind === 'announcement') {
    for (const [listener, topics] of subscriptions) {
      if (topics.some(topic => topic === message.topic ||
        (topic.endsWith('.*') && message.topic.startsWith(topic.slice(0, -1))))) listener(message)
    }
  }
}

// Android forwards a private link only after the native pairing dialog is confirmed.
async function manualPair(data: unknown) {
  if (!data || typeof data !== 'object') return
  if ('error' in data && typeof data.error === 'string') { window.alert(data.error); return }
  if (!('link' in data) || typeof data.link !== 'string') return
  try {
    const result = await request('server', 'connect', data)
    if ('error' in result) { window.alert(result.error.message); return }
    location.reload()
  } catch {
    window.alert('Could not reach this server. Check your Wi-Fi or VPN and try a new link.')
  }
}

async function connect(): Promise<Send> {
  if (nativeTransport()) {
    await listen<Envelope>('api', event => {
      const msg = event.payload
      if (msg.kind === 'announcement' && msg.topic === 'host.pair_link') void manualPair(msg.data)
      else receive(msg)
    })
    if (typeof navigator !== 'undefined' && /Android/i.test(navigator.userAgent)) {
      void invoke('take_pair_link').then(manualPair).catch(() => {})
    }
    return envelope => invoke<void>('api_send', { envelope })
  }
  return new Promise((resolve, reject) => {
    const socket = new WebSocket('/api')
    socket.onmessage = event => receive(JSON.parse(event.data))
    socket.onopen = () => { tell(true); resolve(async envelope => {
      if (socket.readyState !== WebSocket.OPEN) throw new Error('Disconnected')
      socket.send(JSON.stringify(envelope))
    }) }
    socket.onclose = () => {
      tell(false)
      connection = undefined
      const error = new Error('Disconnected. The next request will reconnect.')
      reject(error)
      for (const call of pending.values()) call.reject(error)
      pending.clear()
    }
  })
}

async function send(message: Envelope) {
  if (!connection && !nativeTransport()) {
    if (message.kind === 'unsubscribe') return
    // Each socket starts with an empty topic set. Restore listeners before new commands.
    const topics = [...activeTopics()]
    connection = connect().then(async transmit => {
      if (topics.length) await transmit({ kind: 'subscribe', topics })
      return transmit
    })
    if (message.kind === 'subscribe') {
      await connection
      return
    }
  }
  const transmit = await (connection ??= connect())
  await transmit(message)
}

// The native host already has a durable catalog mirror. This bounded hot cache
// avoids rebuilding local playlist responses when switching between Library and DJ.
type PlaylistRead = { method: string, listId?: string, dynamic: boolean, until: number, reply: Promise<Reply> }
const playlistReads = new Map<string, PlaylistRead>()
let playlistWatch: Promise<unknown> | undefined
function invalidatePlaylistReads(id?: string) {
  for (const [key, item] of playlistReads) {
    if (!id || item.method === 'list' || item.dynamic || item.listId === id) playlistReads.delete(key)
  }
}
function watchPlaylists() {
  return playlistWatch ??= subscribe(
    ['playlists.changed', 'library.changed', 'library.catalog', 'core.engines', 'icq.profiles', 'server.identity_changed', 'playlists.update_available', 'playlists.suggestions_available'],
    a => invalidatePlaylistReads(a.topic === 'playlists.changed' ? (a.data as { id?: string } | null)?.id : undefined),
  ).catch(e => { playlistWatch = undefined; invalidatePlaylistReads(); throw e })
}
function cachedPlaylistRead(method: string, params: Request['params']): Promise<Reply> | undefined {
  if (!nativeTransport() || (method !== 'list' && method !== 'get') || !params || typeof params !== 'object' || Array.isArray(params)) return
  const p = params as Record<string, unknown>
  const allowed = method === 'list' ? ['query'] : ['id', 'offset', 'limit', 'with_songs']
  if (Object.keys(p).some(k => !allowed.includes(k))) return // never cache other profiles or scoped DJ requests
  if (method === 'get' && (typeof p.id !== 'string' || p.id.startsWith('circle:'))) return
  const key = JSON.stringify([method, Object.entries(p).sort(([a], [b]) => a.localeCompare(b))])
  const hit = playlistReads.get(key)
  if (hit && hit.until > Date.now()) return hit.reply.then(r => structuredClone(r))
  const entry: PlaylistRead = {
    method, listId: typeof p.id === 'string' ? p.id : undefined, dynamic: method === 'get',
    // Safety revalidation for edits made directly on a NAS or by an older host which lacks events.
    until: Date.now() + 60000,
    reply: Promise.resolve({ id: 0, error: { code: 'failed', message: 'Not loaded' } }),
  }
  entry.reply = watchPlaylists().catch(() => {}).then(() => rawRequest('playlists', method, params)).then(reply => {
    if ('error' in reply || !playlistWatch) {
      if (playlistReads.get(key) === entry) playlistReads.delete(key)
    } else if (method === 'get') {
      const result = reply.ok as { playlist?: { kind?: string, smart?: boolean } }
      entry.dynamic = result.playlist?.kind !== 'playlist' || !!result.playlist?.smart
    }
    return reply
  }, error => {
    if (playlistReads.get(key) === entry) playlistReads.delete(key)
    throw error
  })
  playlistReads.delete(key)
  playlistReads.set(key, entry)
  if (playlistReads.size > 64) playlistReads.delete(playlistReads.keys().next().value!)
  return entry.reply.then(r => structuredClone(r))
}

export function request(engine: string, method: string, params: Request['params']): Promise<Reply> {
  if (engine === 'playlists') {
    const cached = cachedPlaylistRead(method, params)
    if (cached) return cached
    if (method !== 'list' && method !== 'get' && method !== 'suggest' && method !== 'preview_source' && method !== 'smart_preview') {
      const id = (params as { id?: string } | null)?.id
      invalidatePlaylistReads(typeof id === 'string' ? id : undefined)
      return rawRequest(engine, method, params).finally(() => invalidatePlaylistReads(typeof id === 'string' ? id : undefined))
    }
  }
  // A pairing/profile/permission change can replace the catalog scope; never retain an old one.
  if (engine === 'icq' && /^(profile_(?!visibility_overview|capabilities)|share_(?!items|grants)|device_rename)/.test(method)
      || engine === 'server' && /connect|disconnect|pair|unlink|select|switch/.test(method)) {
    invalidatePlaylistReads()
    return rawRequest(engine, method, params).finally(() => invalidatePlaylistReads())
  }
  return rawRequest(engine, method, params)
}

let webPlayer: ReturnType<typeof browserPlayer> | undefined
function rawRequest(engine: string, method: string, params: Request['params']): Promise<Reply> {
  const id = nextId++
  if (typeof location !== 'undefined' && location.protocol === 'https:' && location.port === '18793' && !nativeTransport()) {
    if (engine === 'player') {
      webPlayer ??= browserPlayer(new Audio(), data => receive({ kind: 'announcement', ...data }))
      return webPlayer(id, method, params)
    }
    if (engine === 'library' && method === 'artwork' && params && typeof params === 'object' && 'id' in params && typeof params.id === 'string') {
      return Promise.resolve({ id, ok: '/media/' + encodeURIComponent(params.id) + '/art' })
    }
  }
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject })
    send({ kind: 'request', id, engine, method, params }).catch(error => {
      pending.delete(id)
      reject(error)
    })
  })
}

function activeTopics() {
  return new Set([...subscriptions.values()].flat())
}

export async function subscribe(topics: string[], cb: Listener) {
  const listener: Listener = message => cb(message)
  const active = activeTopics()
  subscriptions.set(listener, topics)
  try {
    const added = topics.filter(topic => !active.has(topic))
    if (added.length || (!connection && topics.length)) await send({ kind: 'subscribe', topics: added })
  } catch (error) {
    subscriptions.delete(listener)
    throw error
  }
  return async () => {
    if (!subscriptions.delete(listener)) return
    const remaining = activeTopics()
    const removed = topics.filter(topic => !remaining.has(topic))
    if (removed.length) await send({ kind: 'unsubscribe', topics: removed })
  }
}

/** Pull one WAV chunk at a time. Break the loop to stop, or resume at the next unwritten byte. */
export async function* exportWav({ byte_offset = 0, ...selection }: ExportWav) {
  let total: number | undefined
  do {
    const reply = await request('lab', 'export_wav', { ...selection, byte_offset })
    if ('error' in reply) throw new Error(reply.error.message)
    const chunk = reply.ok as WavChunk
    // Older Lab versions ignore unknown fields and would export the entire recording.
    if (selection.start_frame !== chunk?.start_frame || selection.frames !== chunk?.frames) {
      throw new Error('Lab did not confirm the clip range. Update Lab and try again.')
    }
    if (!chunk || chunk.byte_offset !== byte_offset ||
        !Number.isSafeInteger(chunk.total_bytes) || chunk.total_bytes > 0xffffffff ||
        (total !== undefined && total !== chunk.total_bytes) ||
        !Array.isArray(chunk.bytes) || !chunk.bytes.length || chunk.bytes.length > 65536 ||
        byte_offset + chunk.bytes.length > chunk.total_bytes ||
        !chunk.bytes.every(x => Number.isInteger(x) && x >= 0 && x <= 255)) {
      throw new Error('Invalid WAV chunk')
    }
    total = chunk.total_bytes
    yield { byte_offset, total_bytes: total, bytes: Uint8Array.from(chunk.bytes) }
    byte_offset += chunk.bytes.length
  } while (byte_offset < total)
}

/** True inside the desktop app (Tauri), false in a browser. */
export const inApp = () => nativeTransport()
/** Calls a desktop-host command (e.g. set_taskbar_icon). Rejects in a browser or if the host doesn't have it. */
export function hostCommand<T = unknown>(name: string, args: Record<string, unknown>): Promise<T> {
  const launcher = (window as Window & { __AMP_LAUNCHER__?: (command: string, params: Record<string, unknown>) => void }).__AMP_LAUNCHER__
  if (launcher) {
    launcher(name, args)
    return Promise.resolve(undefined as T)
  }
  if (!nativeTransport()) return Promise.reject(new Error('Not in the desktop app'))
  return invoke<T>(name, args)
}

/** Listens for an event the desktop host sends (e.g. `amp-thumb` from taskbar buttons and media keys). No-op in a browser. */
export async function hostEvent<T = unknown>(name: string, handler: (payload: T) => void): Promise<() => void> {
  if (!nativeTransport()) return () => {}
  return listen<T>(name, e => handler(e.payload))
}
