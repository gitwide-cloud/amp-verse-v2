import { expect, test, vi } from 'vitest'
import { request, subscribe } from './client'
import { invoke } from '@tauri-apps/api/core'
import type { Envelope } from './types'

let deliver: (event: { payload: Envelope }) => void
vi.mock('@tauri-apps/api/core', () => ({ isTauri: () => true, invoke: vi.fn() }))
vi.mock('@tauri-apps/api/event', () => ({
  listen: (_: string, cb: typeof deliver) => { deliver = cb },
}))

test('out of order replies reach the corresponding request', async () => {
  const first = request('core', 'ping', {})
  const second = request('demo', 'echo', {})
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(2))
  deliver({ payload: { kind: 'reply', id: 2, ok: {} } })
  deliver({ payload: { kind: 'reply', id: 1, ok: 'pong' } })
  expect(await first).toMatchObject({ ok: 'pong' })
  expect(await second).toMatchObject({ ok: {} })
})

test('unsubscribe keeps overlapping topic listeners', async () => {
  const cb = vi.fn()
  const stop = await subscribe(['demo.*'], cb)
  const stopOther = await subscribe(['demo.*'], vi.fn())
  await stopOther()
  expect(invoke).toHaveBeenLastCalledWith('api_send', { envelope: { kind: 'subscribe', topics: ['demo.*'] } })
  deliver({ payload: { kind: 'announcement', engine: 'demo', topic: 'demo.clock', seq: 1, data: {} } })
  expect(cb).toHaveBeenCalledOnce()
  await stop()
  expect(invoke).toHaveBeenLastCalledWith('api_send', { envelope: { kind: 'unsubscribe', topics: ['demo.*'] } })
})
