import { expect, test, vi } from 'vitest'
import type { Envelope } from './types'

vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => false }))

test('a new socket restores active listeners without retrying interrupted commands', async () => {
  const sockets: Socket[] = []
  class Socket {
    static OPEN = 1
    readyState = Socket.OPEN
    sent: Envelope[] = []
    onopen!: () => void
    onclose!: () => void
    onmessage!: (event: { data: string }) => void
    constructor() {
      sockets.push(this)
      queueMicrotask(() => this.onopen())
    }
    send(data: string) { this.sent.push(JSON.parse(data)) }
    reply(payload: Envelope) { this.onmessage({ data: JSON.stringify(payload) }) }
  }
  vi.stubGlobal('WebSocket', Socket)
  try {
    const { subscribe, request } = await import('./client')
    const tick = vi.fn()
    const stop = await subscribe(['demo.*'], tick)
    const remove = await subscribe(['core.engines'], vi.fn())
    await remove()
    const interrupted = request('player', 'next', {})
    await vi.waitFor(() => expect(sockets[0].sent).toHaveLength(4))
    sockets[0].onclose()
    await expect(interrupted).rejects.toThrow('Disconnected')
    const ping = request('core', 'ping', {})
    await vi.waitFor(() => expect(sockets[1].sent.length).toBeGreaterThan(0))
    expect(sockets[1].sent).toEqual([
      { kind: 'subscribe', topics: ['demo.*'] },
      { kind: 'request', id: 2, engine: 'core', method: 'ping', params: {} },
    ])
    sockets[1].reply({ kind: 'reply', id: 2, ok: 'pong' })
    expect(await ping).toMatchObject({ ok: 'pong' })
    sockets[1].reply({ kind: 'announcement', engine: 'demo', topic: 'demo.clock', seq: 1, data: {} })
    expect(tick).toHaveBeenCalledOnce()
    sockets[1].onclose()
    const duplicate = await subscribe(['demo.*'], vi.fn())
    expect(sockets[2].sent).toEqual([{ kind: 'subscribe', topics: ['demo.*'] }])
    await duplicate()
    await stop()
    expect(sockets[2].sent.at(-1)).toEqual({ kind: 'unsubscribe', topics: ['demo.*'] })
  } finally {
    vi.unstubAllGlobals()
  }
})
