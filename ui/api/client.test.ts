import { expect, test, vi } from 'vitest'
import { exportWav, request, subscribe } from './client'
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

test.each([{}, { start_frame: 64, frames: 4096 }])('WAV export resumes by byte offset and keeps the selected range %j', async range => {
  const calls = vi.mocked(invoke)
  calls.mockClear()
  const chunks = exportWav({ recording: 'fixture', ...range, byte_offset: 10 })
  for (const [offset, bytes] of [[10, [0, 255]], [12, [128]]] as const) {
    const next = chunks.next()
    await vi.waitFor(() => expect(calls).toHaveBeenCalledOnce())
    const { envelope } = calls.mock.lastCall![1] as { envelope: { id: number } }
    expect(envelope).toMatchObject({
      engine: 'lab', method: 'export_wav', params: { recording: 'fixture', ...range, byte_offset: offset },
    })
    calls.mockClear()
    deliver({ payload: { kind: 'reply', id: envelope.id, ok: { ...range, byte_offset: offset, bytes, total_bytes: 13 } } })
    expect((await next).value).toEqual({ bytes: Uint8Array.from(bytes), byte_offset: offset, total_bytes: 13 })
    expect(calls).not.toHaveBeenCalled()
  }
  expect((await chunks.next()).done).toBe(true)
  expect(calls).not.toHaveBeenCalled()
})

test.each([
  { byte_offset: 0, total_bytes: 2, bytes: [] },
  { byte_offset: 1, total_bytes: 2, bytes: [5] },
  { byte_offset: 0, total_bytes: 1, bytes: [5, 6] },
  { byte_offset: 0, total_bytes: 1, bytes: [256] },
])('WAV export rejects invalid data before yielding it', async chunk => {
  const calls = vi.mocked(invoke)
  calls.mockClear()
  const next = exportWav({ recording: 'fixture' }).next()
  await vi.waitFor(() => expect(calls).toHaveBeenCalledOnce())
  const { envelope } = calls.mock.lastCall![1] as { envelope: { id: number } }
  deliver({ payload: { kind: 'reply', id: envelope.id, ok: chunk } })
  await expect(next).rejects.toThrow('Invalid WAV chunk')
})

test('a clip export never yields a whole recording from an older Lab', async () => {
  const calls = vi.mocked(invoke)
  calls.mockClear()
  const next = exportWav({ recording: 'fixture', start_frame: 10, frames: 5 }).next()
  await vi.waitFor(() => expect(calls).toHaveBeenCalledOnce())
  const { envelope } = calls.mock.lastCall![1] as { envelope: { id: number } }
  deliver({ payload: { kind: 'reply', id: envelope.id, ok: { byte_offset: 0, bytes: [0, 1], total_bytes: 2 } } })
  await expect(next).rejects.toThrow('Lab did not confirm the clip range')
})

test('native playlist reads share in-flight and settled replies, invalidate only affected lists', async () => {
  const calls = vi.mocked(invoke)
  calls.mockClear()
  const requests = () => calls.mock.calls.flatMap(([, args]) => {
    const message = (args as { envelope?: Envelope })?.envelope
    return message?.kind === 'request' ? [message] : []
  })
  const get = (id: string) => request('playlists', 'get', { id })
  const finish = async (count: number, ok: unknown = { playlist: { kind: 'playlist' }, song_ids: ['test'] }) => {
    await vi.waitFor(() => expect(requests()).toHaveLength(count))
    deliver({ payload: { kind: 'reply', id: requests()[count - 1].id, ok } })
  }
  const a = get('regular-a')
  const duplicate = get('regular-a')
  await finish(1)
  expect(await a).toMatchObject({ ok: { song_ids: ['test'] } })
  expect(await duplicate).toMatchObject({ ok: { song_ids: ['test'] } })
  await get('regular-a')
  expect(requests()).toHaveLength(1)

  const b = get('regular-b')
  await finish(2)
  await b
  deliver({ payload: { kind: 'announcement', engine: 'playlists', topic: 'playlists.changed', seq: 2, data: { id: 'regular-a' } } })
  await get('regular-b')
  expect(requests()).toHaveLength(2)
  const changed = get('regular-a')
  await finish(3)
  await changed

  // A different profile or the scoped DJ path must never use the local hot cache.
  const scoped = request('playlists', 'get', { id: 'regular-a', dj_scope: true })
  await finish(4)
  await scoped
  const again = request('playlists', 'get', { id: 'regular-a', dj_scope: true })
  await finish(5)
  await again

  // A changed catalog can affect song labels and smart playlist membership.
  deliver({ payload: { kind: 'announcement', engine: 'library', topic: 'library.changed', seq: 3, data: {} } })
  const updated = get('regular-b')
  await finish(6)
  await updated

  // Failed requests are retryable, never permanently cached.
  const failed = get('retry')
  await vi.waitFor(() => expect(requests()).toHaveLength(7))
  deliver({ payload: { kind: 'reply', id: requests()[6].id, error: { code: 'timeout', message: 'fixture' } } })
  expect(await failed).toHaveProperty('error')
  const retry = get('retry')
  await finish(8)
  await retry
})
