import { expect, it, vi } from 'vitest'
import { call } from './engine'
import { player } from './player.svelte'
import { songInfos, forget } from './songs'

vi.mock('./engine', () => ({ call: vi.fn(), EngineError: Error }))

it('keeps playlist labels through lookup failure and accepts late state titles only for the current song', async () => {
  const id = 'server:test:one'
  await songInfos([id], [{ id, title: 'First', artist: 'Artist' }])
  let state = { state: 'playing', song: id, queue_index: 0, title: '' }
  vi.mocked(call).mockImplementation(async (engine, action) => {
    if (engine === 'library') throw new Error('offline')
    return action === 'state' ? state : { ids: [], volume: 1, seconds: 0, duration: 30 }
  })
  await player.refresh()
  expect(player.now).toMatchObject({ title: 'First', artist: 'Artist' })
  state = { ...state, song: 'server:test:two', queue_index: 1 }
  await player.refresh()
  await songInfos([id], [{ id, title: 'First updated', artist: null }])
  expect(player.now?.title).not.toBe('First updated')
  state.title = 'Second'
  await player.refresh()
  expect(player.now?.title).toBe('Second')
  forget(id)
  forget(state.song)
})
it('uses the first stream label without looking up the song again', async () => {
  vi.mocked(call).mockClear().mockImplementation(async (_, action) =>
    action === 'state' ? { song: 'server:test:three', state: 'playing', queue_index: 2, title: 'Third', artist: 'Band' }
      : { ids: [], seconds: 0, duration: 180, volume: 1 })
  await player.refresh()
  expect(player.now).toMatchObject({ title: 'Third', artist: 'Band' })
  expect(vi.mocked(call).mock.calls.some(([engine]) => engine === 'library')).toBe(false)
})
